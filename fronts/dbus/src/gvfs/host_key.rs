// GVfs can't read OpenSSH 10's "fingerprint is:" and asks about "???". Remove this once it can.
// https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gvfsbackendsftp.c

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use std::{env, process, thread};

use nova_files_network_api::{Scheme, Server};

use super::question::fingerprint;

const SSH: &str = "ssh";
const KEYGEN: &str = "ssh-keygen";
const TIMEOUT: Duration = Duration::from_secs(20);
const THREAD: &str = "nova-files-dbus-ssh";
const PRIVATE_FOLDER: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;
const FOLDER: &str = "nova-files-key";
const FILE: &str = "known";
const USERS: &str = "userknownhostsfile";
const EVERYONES: &str = "globalknownhostsfile";
const ALIAS: &str = "hostkeyalias";
const HOST: &str = "hostname";
const PORT: &str = "port";
const NO_FILE: &str = "none";
const BEFORE_ADDRESS: &str = " (";
const COMMENT: char = '#';
const MARKED: char = '@';
const MOST_OUTPUT: u64 = 64 * 1024;
const LINE_END: u8 = b'\n';

const JUST_THE_KEY: [&str; 7] = [
    "-oBatchMode=yes",
    "-oStrictHostKeyChecking=accept-new",
    "-oGlobalKnownHostsFile=/dev/null",
    "-oPreferredAuthentications=none",
    "-oControlPath=none",
    "-oPermitLocalCommand=no",
    "-oClearAllForwardings=yes",
];

#[derive(Debug, PartialEq, Eq)]
pub struct NewKey {
    pub fingerprint: String,
    lines: Vec<u8>,
    known_hosts: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SshTools {
    pub ssh: PathBuf,
    pub keygen: PathBuf,
}

impl Default for SshTools {
    fn default() -> Self {
        Self {
            ssh: SSH.into(),
            keygen: KEYGEN.into(),
        }
    }
}

pub enum About<'a> {
    Question(&'a str),
    Key(&'a NewKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    Never,
    ByAnotherKey,
    AsksAboutAnotherHost,
    CantTell,
}

impl SshTools {
    pub fn known(&self, server: &Server, about: &About<'_>) -> Known {
        self.look_up(server, about).unwrap_or(Known::CantTell)
    }

    pub fn read(&self, server: &Server) -> Option<NewKey> {
        let folder = Folder::new().ok()?;
        let file = folder.0.join(FILE);
        let mut to_file = Command::new(&self.ssh);
        to_file
            .args(JUST_THE_KEY)
            .arg(format!("-oUserKnownHostsFile={}", file.display()));
        output(at(&mut to_file, server).args(["-s", "--", &server.name, "sftp"]));
        let lines = fs::read(&file).ok()?;
        let shown = output(
            Command::new(&self.keygen)
                .args(["-l", "-E", "sha256", "-f"])
                .arg(&file),
        )?;
        let known_hosts = Settings::of(&self.ssh, server)?
            .files(USERS)
            .next()
            .filter(|path| path.is_absolute())?;
        Some(NewKey {
            fingerprint: fingerprint(&shown)?,
            lines,
            known_hosts,
        })
    }

    fn look_up(&self, server: &Server, about: &About<'_>) -> Option<Known> {
        let settings = Settings::of(&self.ssh, server)?;
        settings.value(HOST)?;
        let name = settings.name_in_known_hosts(server);
        if let About::Question(question) = about
            && !is_about(question, &name)
        {
            return Some(Known::AsksAboutAnotherHost);
        }
        for file in settings.files(USERS).chain(settings.files(EVERYONES)) {
            if file == Path::new(NO_FILE) {
                continue;
            }
            if !file.is_absolute() {
                return None;
            }
            if !file.is_file() {
                continue;
            }
            let found = output(
                Command::new(&self.keygen)
                    .args(["-F", &name, "-f"])
                    .arg(&file),
            )?;
            let mut keys = found
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with([COMMENT, MARKED]))
                .filter_map(|line| line.split_once(' '))
                .map(|(_, key)| key)
                .peekable();
            if keys.peek().is_none() {
                continue;
            }
            let by_this_one = matches!(about, About::Key(new) if keys.any(|key| new.is(key)));
            return Some(if by_this_one {
                Known::AsksAboutAnotherHost
            } else {
                Known::ByAnotherKey
            });
        }
        Some(Known::Never)
    }
}

fn is_about(question: &str, name: &str) -> bool {
    let question = question.to_lowercase();
    let part_of_a_name = |letter: char| letter.is_alphanumeric() || "-._[:".contains(letter);
    question
        .match_indices(&format!("{name}{BEFORE_ADDRESS}"))
        .any(|(at, _)| !question[..at].ends_with(part_of_a_name))
}

struct Settings(String);

impl Settings {
    fn of(ssh: &Path, server: &Server) -> Option<Self> {
        output(at(&mut Command::new(ssh), server).args(["-G", "--", &server.name])).map(Self)
    }

    fn value(&self, wanted: &str) -> Option<&str> {
        self.0.lines().find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            (key == wanted).then_some(value)
        })
    }

    fn files(&self, wanted: &str) -> impl Iterator<Item = PathBuf> + '_ {
        let files = self.value(wanted).unwrap_or_default();
        files.split_whitespace().map(PathBuf::from)
    }

    fn name_in_known_hosts(&self, server: &Server) -> String {
        if let Some(alias) = self.value(ALIAS) {
            return alias.to_lowercase();
        }
        let host = self.value(HOST).unwrap_or(&server.name).to_lowercase();
        let usual = Scheme::Sftp.port().to_string();
        match self.value(PORT) {
            Some(port) if port != usual => format!("[{host}]:{port}"),
            _ => host,
        }
    }
}

fn at<'a>(command: &'a mut Command, server: &Server) -> &'a mut Command {
    if let Some(port) = server.port {
        command.args(["-p", &port.to_string()]);
    }
    if let Some(user) = &server.user {
        command.args(["-l", user]);
    }
    command
}

fn output(command: &mut Command) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|error| log::warn!("can't ask ssh for a server's key: {error}"))
        .ok()?;
    let mut stdout = child.stdout.take()?.take(MOST_OUTPUT);
    let (sender, read) = mpsc::channel();
    let reader = thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || {
            let mut text = String::new();
            let all = stdout.read_to_string(&mut text);
            sender.send(all.map(|_| text)).ok();
        });
    let text = reader.ok().and_then(|_| read.recv_timeout(TIMEOUT).ok());
    child.kill().ok();
    child.wait().ok();
    text?.ok()
}

impl NewKey {
    fn is(&self, key: &str) -> bool {
        let lines = String::from_utf8_lossy(&self.lines);
        lines
            .lines()
            .filter_map(|line| line.split_once(' '))
            .any(|(_, own)| own == key)
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.known_hosts.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(PRIVATE_FOLDER)
                .create(folder)?;
        }
        let before = fs::read(&self.known_hosts).or_else(|error| match error.kind() {
            io::ErrorKind::NotFound => Ok(Vec::new()),
            _ => Err(error),
        })?;
        let mut added = Vec::new();
        if before.last().is_some_and(|last| *last != LINE_END) {
            added.push(LINE_END);
        }
        added.extend_from_slice(&self.lines);
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(PRIVATE_FILE)
            .open(&self.known_hosts)?
            .write_all(&added)
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("{FOLDER}-{}-{next}", process::id()));
        DirBuilder::new().mode(PRIVATE_FOLDER).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use nova_files_test_folder::TestFolder;

    use super::*;

    const LINE: &str = "[10.0.0.7]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILdKlbPnKxY8\n";
    const SHOWN: &str = "256 SHA256:di5erUhyoX2zcnpTTwqKdhxvZX1aiEAYfQYNt53a6YY pi (ED25519)";

    fn script(folder: &TestFolder, name: &str, body: &str) -> PathBuf {
        let path = folder.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(PRIVATE_FOLDER)).unwrap();
        path
    }

    #[test]
    fn the_key_ssh_meets_is_shown_and_saved_where_ssh_looks() {
        let folder = TestFolder::new("host-key");
        let known = folder.join("home/.ssh/known_hosts");
        let ssh = script(
            &folder,
            "ssh",
            &format!(
                "echo \"$@\" >> '{log}'\n\
                 for word in \"$@\"; do case $word in\n\
                 -oUserKnownHostsFile=*) printf '%s' '{LINE}' > \"${{word#*=}}\"; exit 255;;\n\
                 -G) echo 'port 2222'; echo 'userknownhostsfile {known} /other';;\n\
                 esac; done",
                log = folder.join("log").display(),
                known = known.display(),
            ),
        );
        let keygen = script(&folder, "ssh-keygen", &format!("echo '{SHOWN}'"));
        let pi = Server::new(Scheme::Sftp, "pi", Some(2222), Some("me"));
        let key = SshTools { ssh, keygen }.read(&pi).unwrap();
        assert_eq!(Some(key.fingerprint.clone()), fingerprint(SHOWN));
        let log = fs::read_to_string(folder.join("log")).unwrap();
        for line in log.lines() {
            assert!(
                line.contains("-p 2222 -l me") && line.contains("-- pi"),
                "{line}"
            );
        }

        key.save().unwrap();
        assert_eq!(fs::read_to_string(&known).unwrap(), LINE);
        let mode = fs::metadata(&known).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, PRIVATE_FILE);
        fs::write(&known, "github.com ssh-rsa AAAA").unwrap();
        key.save().unwrap();
        let both = format!("github.com ssh-rsa AAAA\n{LINE}");
        assert_eq!(fs::read_to_string(&known).unwrap(), both);
    }

    #[test]
    fn a_server_that_shows_no_key_has_none() {
        let folder = TestFolder::new("host-key-none");
        let nothing = script(&folder, "ssh", "exit 255");
        let pi = Server::new(Scheme::Sftp, "pi", None, None);
        for ssh in [nothing.clone(), folder.join("no")] {
            let keygen = nothing.clone();
            assert_eq!(SshTools { ssh, keygen }.read(&pi), None);
        }
    }

    #[test]
    fn a_server_known_by_any_key_is_known_but_one_a_rule_covers_is_not() {
        let folder = TestFolder::new("host-key-known");
        let known = folder.join("known");
        fs::write(&known, "").unwrap();
        let ssh = |settings: &str| {
            let body = format!(
                "printf '{settings}userknownhostsfile {}\\n'",
                known.display()
            );
            script(&folder, "ssh", &body)
        };
        let keygen = |found: &str| {
            let body = format!("[ \"$2\" = '[10.0.0.7]:2222' ] && printf '{found}'");
            script(&folder, "ssh-keygen", &body)
        };
        let pi = Server::new(Scheme::Sftp, "pi", None, None);
        let at_port = "hostname 10.0.0.7\\nport 2222\\n";
        let line = "# Host found: line 1\\n[10.0.0.7]:2222 ssh-rsa AAAA\\n";
        let asked = "Verifying the identity of “[10.0.0.7]:2222 ([10.0.0.7]:2222)” failed";
        let known = |settings: &str, found: &str, asked: &str| {
            let tools = SshTools {
                ssh: ssh(settings),
                keygen: keygen(found),
            };
            tools.look_up(&pi, &About::Question(asked))
        };
        assert_eq!(known(at_port, line, asked), Some(Known::ByAnotherKey));
        let rule = "# Host found: line 1 CA\\n@cert-authority * ssh-rsa AAAA\\n";
        assert_eq!(known(at_port, rule, asked), Some(Known::Never));
        assert_eq!(known(at_port, "", asked), Some(Known::Never));
        let alias = "hostname 10.0.0.7\\nport 2222\\nhostkeyalias pi\\n";
        let by_alias = "identity of “pi (10.0.0.7)” failed";
        assert_eq!(known(alias, line, by_alias), Some(Known::Never));
        for jump in [
            "identity of “bastion (10.0.0.1)” failed",
            "“old-pi (10.0.0.1)”",
        ] {
            let about = known(alias, line, jump);
            assert_eq!(about, Some(Known::AsksAboutAnotherHost), "{jump}");
        }
        let met = |key: &str| {
            let new = NewKey {
                fingerprint: String::new(),
                lines: format!("[10.0.0.7]:2222 {key}\n").into_bytes(),
                known_hosts: PathBuf::new(),
            };
            let tools = SshTools {
                ssh: ssh(at_port),
                keygen: keygen(line),
            };
            tools.look_up(&pi, &About::Key(&new))
        };
        assert_eq!(met("ssh-ed25519 BBBB"), Some(Known::ByAnotherKey));
        assert_eq!(met("ssh-rsa AAAA"), Some(Known::AsksAboutAnotherHost));
        assert_eq!(known("", line, asked), None, "no settings");
        let spaced = "hostname 10.0.0.7\\nport 2222\\nglobalknownhostsfile /a b/known\\n";
        assert_eq!(known(spaced, "", asked), None, "a path cut at its space");
    }
}
