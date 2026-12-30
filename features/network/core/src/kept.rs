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
    shares: Vec<Share>,
    saver: Saver,
}

impl Kept {
    pub fn open(state_home: Option<&Path>) -> Self {
        let path = state_home.map(|home| home.join(FILE));
        let read = path.as_deref().map(read);
        let saved_to = path.filter(|_| read.as_ref().is_none_or(Option::is_some));
        Self {
            shares: read.flatten().unwrap_or_default(),
            saver: Saver::new(saved_to, WHAT, SAVE_THREAD),
        }
    }

    pub fn shares(&self) -> &[Share] {
        &self.shares
    }

    pub fn keep(&mut self, share: Share) -> bool {
        let known = self.shares.iter().any(|kept| kept.same_folder(&share));
        if known || self.shares.len() >= MAX_KEPT || share.address().len() > MAX_ADDRESS {
            return false;
        }
        self.shares.push(share);
        self.save();
        true
    }

    pub fn drop(&mut self, share: &Share) -> bool {
        let before = self.shares.len();
        self.shares.retain(|kept| !kept.same_folder(share));
        let changed = self.shares.len() != before;
        if changed {
            self.save();
        }
        changed
    }

    fn save(&self) {
        self.saver.save(to_text(&self.shares).into_bytes().into());
    }
}

fn to_text(shares: &[Share]) -> String {
    let mut text = HEADER.to_owned();
    for share in shares {
        text.push_str(&share.address());
        text.push(END);
    }
    text
}

fn parse(bytes: &[u8]) -> Option<Vec<Share>> {
    let body = std::str::from_utf8(bytes).ok()?.strip_prefix(HEADER)?;
    if body.is_empty() {
        return Some(Vec::new());
    }
    let shares: Vec<Share> = body
        .strip_suffix(END)?
        .split(END)
        .map(|line| {
            let read = address::read(line).ok()?;
            match read.to {
                Target::Share(share) if read.inside.as_os_str().is_empty() => Some(share),
                Target::Share(_) | Target::Server(_) => None,
            }
        })
        .collect::<Option<_>>()?;
    (shares.len() <= MAX_KEPT).then_some(shares)
}

fn read(path: &Path) -> Option<Vec<Share>> {
    match private_file::read(path, MAX_BYTES) {
        Read::Missing => Some(Vec::new()),
        Read::Bytes(bytes) => {
            let shares = parse(&bytes);
            if shares.is_none() {
                log::warn!(
                    "{} can't be read as {WHAT}; it isn't saved over",
                    path.display()
                );
            }
            shares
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
    use super::*;

    fn share(name: &str) -> Share {
        Share::new("nas", None, name, None)
    }

    #[test]
    fn what_is_saved_reads_back() {
        let shares = vec![
            share("media"),
            Share::new("pi", Some(445), "a b", Some("me")),
        ];
        assert_eq!(parse(to_text(&shares).as_bytes()), Some(shares));
        assert_eq!(parse(to_text(&[]).as_bytes()), Some(Vec::new()));
    }

    #[test]
    fn a_file_with_anything_else_in_it_is_refused_whole() {
        for body in [
            "smb://nas/media",
            "smb://nas/media\nextra\n",
            "smb://nas/media/Films\n",
            "smb://nas\n",
            "\n",
        ] {
            let text = format!("{HEADER}{body}");
            assert_eq!(parse(text.as_bytes()), None, "{body:?}");
        }
        assert_eq!(parse(b"smb://nas/media\n"), None);
        assert_eq!(parse(b"\xff"), None);
        let many = vec![share("media"); MAX_KEPT + 1];
        assert_eq!(parse(to_text(&many).as_bytes()), None);
    }

    #[test]
    fn a_share_is_kept_once_whoever_connects_to_it() {
        let mut kept = Kept::open(None);
        assert!(kept.keep(share("media")));
        assert!(!kept.keep(Share::new("nas", None, "media", Some("me"))));
        assert_eq!(kept.shares(), [share("media")]);
        assert!(!kept.drop(&share("photos")));
        assert!(kept.drop(&share("media")));
        assert_eq!(kept.shares(), []);
    }

    #[test]
    fn no_more_than_the_limit_are_kept() {
        let mut kept = Kept::open(None);
        for number in 0..MAX_KEPT {
            assert!(kept.keep(share(&number.to_string())));
        }
        assert!(!kept.keep(share("one more")));
    }
}
