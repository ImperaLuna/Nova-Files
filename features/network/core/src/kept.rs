use std::path::Path;

use nova_files_disk::private_file::{self, Read};
use nova_files_disk::saver::Saver;
use nova_files_network_api::address::{self, MAX_ADDRESS};
use nova_files_network_api::{MAX_KEPT, Share, Target};

const FILE: &str = "nova-files/network-folders";
const HEADER: &str = "nova-files network-folders 1\n";
const END: char = '\n';
const MAX_BYTES: usize = HEADER.len() + MAX_KEPT * (MAX_ADDRESS + 1);
const SAVE_THREAD: &str = "nova-files-network-save";
const WHAT: &str = "network folders";

pub struct Kept {
    targets: Vec<Target>,
    saver: Saver,
}

impl Kept {
    pub fn open(state_home: Option<&Path>) -> Self {
        let path = state_home.map(|home| home.join(FILE));
        let read = path.as_deref().map(read);
        let saved_to = path.filter(|_| read.as_ref().is_none_or(Option::is_some));
        Self {
            targets: read.flatten().unwrap_or_default(),
            saver: Saver::new(saved_to, WHAT, SAVE_THREAD),
        }
    }

    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    pub fn covers(&self, share: &Share) -> bool {
        self.targets.iter().any(|kept| kept.holds(share))
    }

    pub fn keep(&mut self, target: Target) -> bool {
        let known = self.targets.iter().any(|kept| kept.same_place(&target));
        if known || self.targets.len() >= MAX_KEPT || target.address().len() > MAX_ADDRESS {
            return false;
        }
        self.targets.push(target);
        self.save();
        true
    }

    pub fn drop(&mut self, target: &Target) -> bool {
        let before = self.targets.len();
        self.targets.retain(|kept| !kept.same_place(target));
        let changed = self.targets.len() != before;
        if changed {
            self.save();
        }
        changed
    }

    fn save(&self) {
        self.saver.save(to_text(&self.targets).into_bytes().into());
    }
}

fn to_text(targets: &[Target]) -> String {
    let mut text = HEADER.to_owned();
    for target in targets {
        text.push_str(&target.address());
        text.push(END);
    }
    text
}

fn parse(bytes: &[u8]) -> Option<Vec<Target>> {
    let body = std::str::from_utf8(bytes).ok()?.strip_prefix(HEADER)?;
    if body.is_empty() {
        return Some(Vec::new());
    }
    let targets: Vec<Target> = body
        .strip_suffix(END)?
        .split(END)
        .map(|line| {
            let read = address::read(line).ok()?;
            read.inside.as_os_str().is_empty().then_some(read.to)
        })
        .collect::<Option<_>>()?;
    (targets.len() <= MAX_KEPT).then_some(targets)
}

fn read(path: &Path) -> Option<Vec<Target>> {
    match private_file::read(path, MAX_BYTES) {
        Read::Missing => Some(Vec::new()),
        Read::Bytes(bytes) => {
            let targets = parse(&bytes);
            if targets.is_none() {
                log::warn!(
                    "{} can't be read as {WHAT}; it isn't saved over",
                    path.display()
                );
            }
            targets
        }
        Read::TooBig => {
            log::warn!(
                "{} is over {MAX_BYTES} bytes; it isn't read or saved over",
                path.display()
            );
            None
        }
        Read::Failed(error) => {
            log::warn!(
                "can't read {}; it isn't saved over: {error}",
                path.display()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use nova_files_network_api::{Scheme, Server};

    use super::*;

    fn share(name: &str) -> Share {
        Share::new("nas", None, name, None)
    }

    fn kept_share(name: &str) -> Target {
        Target::Share(share(name))
    }

    fn server(user: Option<&str>) -> Target {
        Target::Server(Server::new(Scheme::Smb, "nas", None, user))
    }

    #[test]
    fn what_is_saved_reads_back() {
        let targets = vec![
            kept_share("media"),
            Target::Share(Share::new("pi", Some(445), "a b", Some("me"))),
            server(None),
            Target::Server(Server::new(Scheme::Smb, "pi", Some(4450), Some("me"))),
        ];
        assert_eq!(parse(to_text(&targets).as_bytes()), Some(targets));
        assert_eq!(parse(to_text(&[]).as_bytes()), Some(Vec::new()));
        let before_servers = format!("{HEADER}smb://nas/media\n");
        assert_eq!(
            parse(before_servers.as_bytes()),
            Some(vec![kept_share("media")])
        );
    }

    #[test]
    fn a_file_with_anything_else_in_it_is_refused_whole() {
        for body in [
            "smb://nas/media",
            "smb://nas/media\nextra\n",
            "smb://nas/media/Films\n",
            "sftp://pi/home\n",
            "\n",
        ] {
            let text = format!("{HEADER}{body}");
            assert_eq!(parse(text.as_bytes()), None, "{body:?}");
        }
        assert_eq!(parse(b"smb://nas/media\n"), None);
        assert_eq!(parse(b"\xff"), None);
        let many = vec![kept_share("media"); MAX_KEPT + 1];
        assert_eq!(parse(to_text(&many).as_bytes()), None);
    }

    #[test]
    fn a_share_and_a_server_are_kept_once_whoever_connects_to_them() {
        let mut kept = Kept::open(None);
        assert!(kept.keep(kept_share("media")));
        let as_me = Share::new("nas", None, "media", Some("me"));
        assert!(!kept.keep(Target::Share(as_me)));
        assert!(!kept.covers(&share("photos")));
        assert!(kept.keep(server(None)));
        assert!(!kept.keep(server(Some("me"))));
        assert!(kept.covers(&share("photos")));
        assert_eq!(kept.targets(), [kept_share("media"), server(None)]);
        assert!(!kept.drop(&kept_share("photos")));
        assert!(kept.drop(&kept_share("media")));
        assert!(kept.drop(&server(Some("me"))));
        assert_eq!(kept.targets(), []);
    }

    #[test]
    fn no_more_than_the_limit_are_kept() {
        let mut kept = Kept::open(None);
        for number in 0..MAX_KEPT {
            assert!(kept.keep(kept_share(&number.to_string())));
        }
        assert!(!kept.keep(kept_share("one more")));
    }
}
