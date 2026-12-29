use std::collections::{BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead as _, BufReader, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use jiff::civil::DateTime;
use jiff::tz::Offset;

use crate::compress::file_bytes;
use crate::ending::Ending;
use crate::list::{FILE_MODE, FOLDER_MODE};
use crate::progress::{Share, Told, Unheard};
use crate::wire::{self, Clock, Entry, Kind};

const LOCALE: &str = "LC_ALL";
const UTF8: &str = "C.UTF-8";
const SWITCHES: [&str; 7] = ["-snl", "-spd", "-bb1", "-bso1", "-bse1", "-bsp1", "-y"];
const LISTING: [&str; 7] = ["l", "-slt", "-ba", "-spd", "-bso1", "-bse1", "-bsp0"];
const PATH: &[u8] = b"Path = ";
const SIZE: &[u8] = b"Size = ";
const MODIFIED: &[u8] = b"Modified = ";
const ATTRIBUTES: &[u8] = b"Attributes = ";
const ENCRYPTED: &[u8] = b"Encrypted = +";
const UNPACKED: &[u8] = b"- ";
const PACKED: &[u8] = b"+ ";
const PART: u8 = b'/';
const BACKSPACE: u8 = 0x08;
const PERCENT: u8 = b'%';
const TIME: &str = "%Y-%m-%d %H:%M:%S";
const TIME_LEN: usize = 19;
const PERMISSIONS: [(u32, u32); 9] = [
    (0o400, 0),
    (0o200, 0),
    (0o100, 0o4000),
    (0o40, 0),
    (0o20, 0),
    (0o10, 0o2000),
    (0o4, 0),
    (0o2, 0),
    (0o1, 0o1000),
];
const PERMISSION_LETTERS: usize = 10;
const WARNING: i32 = 1;

pub type Level = u32;

#[derive(Debug, Clone, Copy)]
pub struct Seven<'a> {
    pub program: Option<&'a Path>,
    pub archive: &'a Path,
    pub password: Option<&'a [u8]>,
}

impl Seven<'_> {
    pub fn list(self, out: &mut impl Write) -> Ending {
        self.program.map_or(Ending::Unsupported, |program| {
            list(program, self.archive, self.password, out)
        })
    }

    pub fn extract(self, folder: &Path, picked: &[OsString], out: &mut impl Write) -> Ending {
        self.program.map_or(Ending::Unsupported, |program| {
            extract(program, self, folder, picked, out)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Said {
    WrongPassword,
    NoSpace,
    ReadOnly,
    Denied,
    NotArchive,
    AskedPassword,
}

const SAYINGS: [(&[u8], Said); 7] = [
    (b"Wrong password", Said::WrongPassword),
    (b"No space left", Said::NoSpace),
    (b"not enough space", Said::NoSpace),
    (b"Read-only file system", Said::ReadOnly),
    (b"Permission denied", Said::Denied),
    (b"Cannot open the file as archive", Said::NotArchive),
    (b"Enter password", Said::AskedPassword),
];

#[derive(Debug, Default)]
struct Heard(BTreeSet<Said>);

impl Heard {
    fn hear(&mut self, line: &[u8]) {
        for (text, said) in SAYINGS {
            if line.windows(text.len()).any(|window| window == text) {
                self.0.insert(said);
            }
        }
    }

    fn ending(&self, code: Option<i32>, password: bool, writing: bool) -> Ending {
        match (code, self.0.first()) {
            (Some(0), _) => Ending::Done,
            (_, Some(Said::WrongPassword)) if password => Ending::WrongPassword,
            (_, Some(Said::WrongPassword)) => Ending::NeedsPassword,
            (_, Some(Said::NoSpace)) => Ending::NoSpace,
            (_, Some(Said::ReadOnly)) => Ending::ReadOnly,
            (_, Some(Said::Denied)) => Ending::Denied,
            (_, Some(Said::NotArchive)) => Ending::Unsupported,
            (_, Some(Said::AskedPassword)) if !password => Ending::NeedsPassword,
            (Some(WARNING), _) if !writing => Ending::Done,
            _ if writing => Ending::NotWritten,
            _ => Ending::Broken,
        }
    }
}

fn list(program: &Path, archive: &Path, password: Option<&[u8]>, out: &mut impl Write) -> Ending {
    listing(program, archive, password, |entry| {
        wire::write(out, &entry.as_entry())
    })
}

fn extract(
    program: &Path,
    seven: Seven<'_>,
    folder: &Path,
    picked: &[OsString],
    out: &mut impl Write,
) -> Ending {
    let (archive, password) = (seven.archive, seven.password);
    let mut total = 0_u64;
    let listed = listing(program, archive, password, |entry| {
        if entry.kind().0 == Kind::File && wanted(picked, &entry.path) {
            total = total.saturating_add(entry.size);
        }
        Ok(())
    });
    if listed != Ending::Done {
        return listed;
    }
    let into = [b"-o".as_slice(), folder.as_os_str().as_bytes()].concat();
    let mut args: Vec<&OsStr> = vec!["x".as_ref(), archive.as_os_str(), OsStr::from_bytes(&into)];
    args.extend(SWITCHES.iter().map(OsStr::new));
    args.push("--".as_ref());
    args.extend(picked.iter().map(OsString::as_os_str));
    let mut share = Share::of(total, Told::new(out));
    let ending = follow(program, &args, password, false, |shown| match shown {
        Shown::Percent(percent) => share.percent(percent),
        Shown::Name(_) => share.item(),
    });
    finished(ending, &mut share)
}

fn wanted(picked: &[OsString], path: &[u8]) -> bool {
    let path = Path::new(OsStr::from_bytes(path));
    picked.is_empty() || picked.iter().any(|picked| path.starts_with(picked))
}

fn finished(ending: Ending, share: &mut Share<'_, impl Write>) -> Ending {
    if ending == Ending::Done && share.whole().is_err() {
        return Ending::Usage;
    }
    ending
}

pub fn compress(
    program: &Path,
    archive: &Path,
    password: Option<&[u8]>,
    (sources, level): (&[&Path], Level),
    out: &mut impl Write,
) -> Ending {
    let total = match file_bytes(sources) {
        Ok(total) => total,
        Err(ending) => return ending,
    };
    let level = format!("-mx={level}");
    let mut args: Vec<&OsStr> = vec!["a".as_ref(), "-t7z".as_ref(), level.as_ref()];
    if password.is_some() {
        args.extend(["-mhe=on", "-p"].map(OsStr::new));
    }
    args.extend(SWITCHES.iter().map(OsStr::new));
    args.extend([archive.as_os_str(), "--".as_ref()]);
    args.extend(sources.iter().map(|source| source.as_os_str()));
    let mut share = Share::of(total, Told::new(out));
    let mut folders = HashSet::new();
    let ending = follow(program, &args, password, true, |shown| {
        let name = match shown {
            Shown::Percent(percent) => return share.percent(percent),
            Shown::Name(name) => name,
        };
        for (at, _) in name.iter().enumerate().filter(|&(_, &byte)| byte == PART) {
            if folders.insert(name[..at].to_vec()) {
                share.item()?;
            }
        }
        share.item()
    });
    finished(ending, &mut share)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Found {
    path: Vec<u8>,
    size: u64,
    modified: i64,
    attributes: Vec<u8>,
    locked: bool,
}

impl Found {
    fn take(&mut self, line: &[u8]) {
        if let Some(size) = line.strip_prefix(SIZE) {
            self.size = decimal(size).unwrap_or_default();
        } else if let Some(time) = line.strip_prefix(MODIFIED) {
            self.modified = wall_time(time).unwrap_or_default();
        } else if let Some(attributes) = line.strip_prefix(ATTRIBUTES) {
            self.attributes = attributes.to_vec();
        } else {
            self.locked |= line == ENCRYPTED;
        }
    }

    fn kind(&self) -> (Kind, u32) {
        let mut words = self.attributes.split(|&byte| byte == b' ');
        let flags = words.next().unwrap_or_default();
        let unix = words.find(|word| word.len() == PERMISSION_LETTERS);
        match unix.and_then(<[u8]>::split_first) {
            Some((b'd', letters)) => (Kind::Folder, mode(letters)),
            Some((b'l', letters)) => (Kind::Link, mode(letters)),
            Some((_, letters)) => (Kind::File, mode(letters)),
            None if flags.contains(&b'D') => (Kind::Folder, FOLDER_MODE),
            None => (Kind::File, FILE_MODE),
        }
    }

    fn as_entry(&self) -> Entry<'_> {
        let (kind, mode) = self.kind();
        Entry {
            kind,
            locked: self.locked,
            size: self.size,
            modified: self.modified,
            clock: Clock::Local,
            mode,
            path: &self.path,
            link: b"",
        }
    }
}

fn listing(
    program: &Path,
    archive: &Path,
    password: Option<&[u8]>,
    mut each: impl FnMut(&Found) -> io::Result<()>,
) -> Ending {
    let mut args: Vec<&OsStr> = LISTING.iter().map(OsStr::new).collect();
    args.push(archive.as_os_str());
    let Ok((mut child, output)) = start(program, &args, password) else {
        return Ending::Usage;
    };
    let mut heard = Heard::default();
    let mut found: Option<Found> = None;
    for line in BufReader::new(output).split(b'\n') {
        let Ok(line) = line else {
            break;
        };
        if let Some(path) = line.strip_prefix(PATH) {
            let done = found.replace(Found {
                path: path.to_vec(),
                ..Found::default()
            });
            if let Some(done) = done
                && each(&done).is_err()
            {
                child.kill().ok();
                child.wait().ok();
                return Ending::Usage;
            }
        } else if let Some(entry) = found.as_mut() {
            entry.take(&line);
        }
        heard.hear(&line);
    }
    let code = child.wait().ok().and_then(|status| status.code());
    let ending = heard.ending(code, password.is_some(), false);
    match (ending, &found) {
        (Ending::Done, Some(last)) if each(last).is_err() => Ending::Usage,
        _ => ending,
    }
}

fn follow(
    program: &Path,
    args: &[&OsStr],
    password: Option<&[u8]>,
    writing: bool,
    mut each: impl FnMut(Shown<'_>) -> Result<(), Unheard>,
) -> Ending {
    let done = if writing { PACKED } else { UNPACKED };
    let Ok((mut child, output)) = start(program, args, password) else {
        return Ending::Usage;
    };
    let mut heard = Heard::default();
    let shown = screen(BufReader::new(output), |text| match text {
        Text::Percent(percent) => each(Shown::Percent(percent)),
        Text::Line(line) => {
            heard.hear(line);
            line.strip_prefix(done)
                .map_or(Ok(()), |name| each(Shown::Name(name)))
        }
    });
    if shown.is_err() {
        child.kill().ok();
        child.wait().ok();
        return Ending::Usage;
    }
    let code = child.wait().ok().and_then(|status| status.code());
    heard.ending(code, password.is_some(), writing)
}

#[derive(Debug, PartialEq, Eq)]
enum Shown<'a> {
    Percent(u64),
    Name(&'a [u8]),
}

#[derive(Debug, PartialEq, Eq)]
enum Text<'a> {
    Percent(u64),
    Line(&'a [u8]),
}

fn screen(
    output: impl io::BufRead,
    mut each: impl FnMut(Text<'_>) -> Result<(), Unheard>,
) -> Result<(), Unheard> {
    let mut line = Vec::new();
    for byte in output.bytes() {
        let Ok(byte) = byte else {
            break;
        };
        match byte {
            b'\n' | BACKSPACE => {
                each(Text::Line(&line))?;
                line.clear();
                continue;
            }
            PERCENT => {
                if let Some(percent) = decimal(line.trim_ascii_start()) {
                    each(Text::Percent(percent))?;
                }
            }
            _ => {}
        }
        line.push(byte);
    }
    each(Text::Line(&line))
}

fn start(
    program: &Path,
    args: &[&OsStr],
    password: Option<&[u8]>,
) -> io::Result<(Child, ChildStdout)> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env(LOCALE, UTF8)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    if let (Some(mut input), Some(password)) = (child.stdin.take(), password) {
        input.write_all(&[password, b"\n"].concat()).ok();
    }
    let output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no output"))?;
    Ok((child, output))
}

fn decimal(text: &[u8]) -> Option<u64> {
    std::str::from_utf8(text).ok()?.parse().ok()
}

fn wall_time(text: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(text.get(..TIME_LEN)?).ok()?;
    let time = DateTime::strptime(TIME, text).ok()?;
    Some(Offset::UTC.to_timestamp(time).ok()?.as_second())
}

fn mode(letters: &[u8]) -> u32 {
    letters
        .iter()
        .zip(PERMISSIONS)
        .map(|(&letter, (bit, special))| match letter {
            b'-' => 0,
            b's' | b't' => bit + special,
            b'S' | b'T' => special,
            _ => bit,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(attributes: &[u8]) -> Found {
        Found {
            attributes: attributes.to_vec(),
            ..Found::default()
        }
    }

    #[test]
    fn reads_permission_letters() {
        assert_eq!(mode(b"rwxr-xr-x"), 0o755);
        assert_eq!(mode(b"rw-r-----"), 0o640);
        assert_eq!(mode(b"rwsr-Sr-T"), 0o6744 + 0o1000);
        assert_eq!(mode(b"--x--x--t"), 0o1111);
        assert_eq!(mode(b"---------"), 0);
    }

    #[test]
    fn tells_kinds_by_attributes() {
        assert_eq!(found(b"D drwxr-x---").kind(), (Kind::Folder, 0o750));
        assert_eq!(found(b"A lrwxrwxrwx").kind(), (Kind::Link, 0o777));
        assert_eq!(found(b"A -rw-------").kind(), (Kind::File, 0o600));
        assert_eq!(found(b"D").kind(), (Kind::Folder, FOLDER_MODE));
        assert_eq!(found(b"RA").kind(), (Kind::File, FILE_MODE));
        assert_eq!(found(b"").kind(), (Kind::File, FILE_MODE));
    }

    #[test]
    fn takes_fields_of_an_entry() {
        let mut entry = Found::default();
        for line in [
            &b"Size = 12"[..],
            b"Packed Size = 3",
            b"Modified = 2026-11-18 08:56:32.2102780",
            b"Attributes = A -rw-r--r--",
            b"Encrypted = +",
        ] {
            entry.take(line);
        }
        assert_eq!(entry.size, 12);
        assert_eq!(entry.modified, 1_794_992_192);
        assert_eq!(entry.attributes, b"A -rw-r--r--");
        assert!(entry.locked);
        entry.take(b"Encrypted = -");
        assert!(entry.locked);
        let mut plain = Found::default();
        plain.take(b"Encrypted = -");
        plain.take(b"Modified = ");
        plain.take(b"Size = ");
        assert_eq!(plain, Found::default());
    }

    #[test]
    fn what_7zip_said_gives_the_ending() {
        let heard = |line: &[u8]| {
            let mut heard = Heard::default();
            heard.hear(line);
            heard
        };
        let wrong = heard(b"ERROR: a.7z : Cannot open encrypted archive. Wrong password?");
        assert_eq!(wrong.ending(Some(2), true, false), Ending::WrongPassword);
        assert_eq!(wrong.ending(Some(2), false, false), Ending::NeedsPassword);
        assert_eq!(wrong.ending(Some(0), true, false), Ending::Done);
        let asked = heard(b"Enter password:");
        assert_eq!(asked.ending(Some(255), false, false), Ending::NeedsPassword);
        assert_eq!(asked.ending(Some(2), true, false), Ending::Broken);
        assert_eq!(
            heard(b"ERROR: No space left on device").ending(Some(2), false, true),
            Ending::NoSpace
        );
        assert_eq!(
            heard(b"There is not enough space on the disk").ending(Some(2), false, true),
            Ending::NoSpace
        );
        assert_eq!(
            heard(b"ERROR: Read-only file system").ending(Some(2), false, true),
            Ending::ReadOnly
        );
        assert_eq!(
            heard(b"WARNING: Permission denied : a").ending(Some(1), false, true),
            Ending::Denied
        );
        assert_eq!(
            heard(b"ERROR: x : Cannot open the file as archive").ending(Some(2), false, false),
            Ending::Unsupported
        );
        let quiet = Heard::default();
        assert_eq!(quiet.ending(Some(WARNING), false, false), Ending::Done);
        assert_eq!(quiet.ending(Some(WARNING), false, true), Ending::NotWritten);
        assert_eq!(quiet.ending(Some(2), false, false), Ending::Broken);
        assert_eq!(quiet.ending(None, false, true), Ending::NotWritten);
    }
    #[test]
    fn names_and_percentages_are_told_apart_on_one_stream() {
        let output =
            b"Add new data\n\n  0%\x08\x08\x08\x08    \x08\x08\x08\x08+ a/50% off.txt\n  7%\
            \x08\x08\x08\x08    \x08\x08\x08\x08 66% 4\x08\x08+ b\nEnter password";
        let (mut percents, mut lines) = (Vec::new(), Vec::new());
        screen(&output[..], |text| {
            match text {
                Text::Percent(percent) => percents.push(percent),
                Text::Line(line) if line.trim_ascii().is_empty() => {}
                Text::Line(line) => lines.push(String::from_utf8(line.to_vec()).unwrap()),
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(percents, [0, 7, 66]);
        assert_eq!(
            lines,
            [
                "Add new data",
                "  0%",
                "+ a/50% off.txt",
                "  7%",
                " 66% 4",
                "+ b",
                "Enter password"
            ]
        );
    }

    #[test]
    fn a_percentage_is_told_before_anything_follows_it() {
        let mut told = Vec::new();
        screen(&b" 12%"[..], |text| {
            told.push(matches!(text, Text::Percent(12)));
            Ok(())
        })
        .unwrap();
        assert_eq!(told, [true, false]);
    }

    #[test]
    fn picked_entries_are_wanted_with_all_inside_them() {
        let picked = [OsString::from("docs/in")];
        assert!(wanted(&picked, b"docs/in/a.txt"));
        assert!(!wanted(&picked, b"docs/inner"));
        assert!(wanted(&[], b"docs/inner"));
    }
}
