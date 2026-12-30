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

use nova_files_network_api::Server;

use super::question::fingerprint;

const SSH: &str = "ssh";
const KEYGEN: &str = "ssh-keygen";
const TIMEOUT: Duration = Duration::from_secs(20);
const THREAD: &str = "nova-files-dbus-ssh";
const PRIVATE_FOLDER: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;
const FOLDER: &str = "nova-files-key";
const FILE: &str = "known";
const KNOWN_HOSTS: &str = "userknownhostsfile ";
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

pub fn read(server: &Server) -> Option<NewKey> {
    read_with((Path::new(SSH), Path::new(KEYGEN)), server)
}

fn read_with((ssh, keygen): (&Path, &Path), server: &Server) -> Option<NewKey> {
    let folder = Folder::new().ok()?;
    let file = folder.0.join(FILE);
    let mut to_file = Command::new(ssh);
    to_file
        .args(JUST_THE_KEY)
        .arg(format!("-oUserKnownHostsFile={}", file.display()));
    output(at(&mut to_file, server).args(["-s", "--", &server.name, "sftp"]));
    let lines = fs::read(&file).ok()?;
    let shown = output(
        Command::new(keygen)
            .args(["-l", "-E", "sha256", "-f"])
            .arg(&file),
    )?;
    let settings = output(at(&mut Command::new(ssh), server).args(["-G", "--", &server.name]))?;
    let known_hosts = settings
        .lines()
        .find_map(|line| line.strip_prefix(KNOWN_HOSTS))?
        .split_whitespace()
        .next()
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())?;
    Some(NewKey {
        fingerprint: fingerprint(&shown)?,
        lines,
        known_hosts,
    })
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
    let mut stdout = child.stdout.take()?;
    let (sender, read) = mpsc::channel();
    let reader = thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || {
            let mut text = String::new();
            let all = stdout.read_to_string(&mut text);
            sender.send(all.map(|_| text)).ok();
        });
    let text = reader.ok().and_then(|_| read.recv_timeout(TIMEOUT).ok());
    if text.is_none() {
        child.kill().ok();
    }
    child.wait().ok();
    text?.ok()
}

impl NewKey {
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

    use nova_files_network_api::Scheme;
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
        let key = read_with((&ssh, &keygen), &pi).unwrap();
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
        assert_eq!(read_with((&nothing, &nothing), &pi), None);
        assert_eq!(read_with((&folder.join("no"), &nothing), &pi), None);
    }
}
