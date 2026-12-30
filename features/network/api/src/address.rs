//! The address of a server or a folder it shares as a person types it,
//! such as `smb://nas` or `smb://nas/media/Films`.
//!
//! An address is a URI, so `%` followed by two hex digits is the byte they
//! name; any other character stands for itself, spaces included, because
//! people type them.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

const SCHEME: &str = "smb";
const AFTER_SCHEME: &str = "://";
const SEPARATOR: char = '/';
const AFTER_USER: char = '@';
const BEFORE_PORT: char = ':';
const BEFORE_LITERAL: char = '[';
const AFTER_LITERAL: char = ']';
const ESCAPE: u8 = b'%';
const HEX_RADIX: u32 = 16;
const HIGH_NIBBLE: u32 = 4;
const DOT_FOLDERS: [&[u8]; 2] = [b".", b".."];
/// Characters that would end the part of an address they are in.
const ENDS_A_PART: [char; 4] = [SEPARATOR, AFTER_USER, BEFORE_PORT, '%'];

/// The most bytes an address may take, so a stored one stays a short line.
pub const MAX_ADDRESS: usize = 4096;

/// A folder a server shares over SMB, by name.
///
/// Servers and shares have no upper or lower case, so both are kept in
/// lower case and two that name the same share are equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Share {
    pub server: String,
    /// The port, when it isn't SMB's own.
    pub port: Option<u16>,
    pub name: String,
    /// Who to connect as, never with a password; `None` leaves it to whoever is asked. A user in
    /// a domain is `domain;user`.
    pub user: Option<String>,
}

/// A server that shares folders over SMB.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Server {
    pub name: String,
    /// The port, when it isn't SMB's own.
    pub port: Option<u16>,
    /// As [`Share::user`].
    pub user: Option<String>,
}

/// What can be connected.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Share(Share),
    /// A server, for the list of what it shares.
    Server(Server),
}

/// What an address names, and the folder inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub to: Target,
    /// Relative to the share; empty for the share itself and for a server.
    /// Never holds `..`.
    pub inside: PathBuf,
}

/// Why typed text isn't the address of a server or a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAnAddress {
    /// It isn't an `smb://` address at all.
    OtherText,
    /// It is an `smb://` address that can't be read.
    Unreadable,
}

impl Share {
    pub fn new(server: &str, port: Option<u16>, name: &str, user: Option<&str>) -> Self {
        Self {
            server: server.to_lowercase(),
            port,
            name: name.to_lowercase(),
            user: user.filter(|user| !user.is_empty()).map(str::to_owned),
        }
    }

    /// Whether both are the same shared folder, whoever connects to it.
    pub fn same_folder(&self, other: &Self) -> bool {
        self.same_server(other) && self.name == other.name
    }

    /// Whether both are on the same server.
    pub fn same_server(&self, other: &Self) -> bool {
        self.server == other.server && self.port == other.port
    }

    /// The server it is on, for the same user.
    pub fn on(&self) -> Server {
        Server {
            name: self.server.clone(),
            port: self.port,
            user: self.user.clone(),
        }
    }

    /// The share's address, which [`read`] reads back as it.
    pub fn address(&self) -> String {
        let mut address = self.on().address();
        address.push(SEPARATOR);
        address.push_str(&escaped(&self.name));
        address
    }
}

impl Server {
    /// Whether both are the same server, whoever connects to it.
    pub fn same_server(&self, other: &Self) -> bool {
        self.name == other.name && self.port == other.port
    }

    /// The share it calls `name`, for the same user.
    pub fn share(&self, name: &str) -> Share {
        Share::new(&self.name, self.port, name, self.user.as_deref())
    }

    /// The server's address, which [`read`] reads back as it.
    pub fn address(&self) -> String {
        let mut address = format!("{SCHEME}{AFTER_SCHEME}");
        if let Some(user) = &self.user {
            address.push_str(&escaped(user));
            address.push(AFTER_USER);
        }
        if self.name.contains(BEFORE_PORT) {
            address.push(BEFORE_LITERAL);
            address.push_str(&self.name);
            address.push(AFTER_LITERAL);
        } else {
            address.push_str(&self.name);
        }
        if let Some(port) = self.port {
            address.push(BEFORE_PORT);
            address.push_str(&port.to_string());
        }
        address
    }
}

impl Target {
    /// The server, or the one the share is on.
    pub fn server(&self) -> Server {
        match self {
            Self::Share(share) => share.on(),
            Self::Server(server) => server.clone(),
        }
    }
}

/// Reads typed text as the address of a server, a share or a folder inside
/// one.
///
/// # Errors
/// Why the text isn't one.
pub fn read(text: &str) -> Result<Address, NotAnAddress> {
    let text = text.trim();
    let (scheme, rest) = text
        .split_once(AFTER_SCHEME)
        .ok_or(NotAnAddress::OtherText)?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return Err(NotAnAddress::OtherText);
    }
    if text.len() > MAX_ADDRESS {
        return Err(NotAnAddress::Unreadable);
    }
    let mut parts = rest.split(SEPARATOR);
    let (user, server, port) =
        host(parts.next().unwrap_or_default()).ok_or(NotAnAddress::Unreadable)?;
    let mut folders = Vec::new();
    for part in parts.filter(|part| !part.is_empty()) {
        folders.push(folder(part).ok_or(NotAnAddress::Unreadable)?);
    }
    let mut folders = folders.into_iter();
    let server = Server {
        name: server.to_lowercase(),
        port,
        user: user.filter(|user| !user.is_empty()),
    };
    let to = match folders.next() {
        Some(share) => Target::Share(server.share(share.to_str().ok_or(NotAnAddress::Unreadable)?)),
        None => Target::Server(server),
    };
    let inside = folders.collect();
    Ok(Address { to, inside })
}

type Host = (Option<String>, String, Option<u16>);

fn host(text: &str) -> Option<Host> {
    let (user, host) = match text.rsplit_once(AFTER_USER) {
        Some((user, host)) => {
            let name = user.split_once(BEFORE_PORT).map_or(user, |(name, _)| name);
            (Some(plain(name)?), host)
        }
        None => (None, text),
    };
    let (server, port) = match host.strip_prefix(BEFORE_LITERAL) {
        Some(literal) => {
            let (server, after) = literal.split_once(AFTER_LITERAL)?;
            (server, after.strip_prefix(BEFORE_PORT))
        }
        None => match host.split_once(BEFORE_PORT) {
            Some((server, port)) => (server, Some(port)),
            None => (host, None),
        },
    };
    let port = match port {
        Some(port) => Some(port.parse().ok()?),
        None => None,
    };
    let readable = !server.is_empty() && !server.contains(char::is_whitespace);
    readable.then(|| (user, server.to_owned(), port))
}

fn plain(text: &str) -> Option<String> {
    String::from_utf8(unescaped(text)).ok()
}

fn folder(text: &str) -> Option<OsString> {
    let bytes = unescaped(text);
    let names_a_folder =
        !bytes.contains(&b'/') && !bytes.contains(&0) && !DOT_FOLDERS.contains(&bytes.as_slice());
    names_a_folder.then(|| OsString::from_vec(bytes))
}

fn unescaped(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        match (*first, escaped_byte(after)) {
            (ESCAPE, Some((byte, left))) => {
                bytes.push(byte);
                rest = left;
            }
            (plain, _) => bytes.push(plain),
        }
    }
    bytes
}

fn escaped_byte(after: &[u8]) -> Option<(u8, &[u8])> {
    let [high, low, left @ ..] = after else {
        return None;
    };
    let high = char::from(*high).to_digit(HEX_RADIX)?;
    let low = char::from(*low).to_digit(HEX_RADIX)?;
    let byte = u8::try_from((high << HIGH_NIBBLE) + low).ok()?;
    Some((byte, left))
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for letter in text.chars() {
        if ENDS_A_PART.contains(&letter) || letter.is_control() {
            push_escaped(&mut escaped, letter.to_string().as_bytes());
        } else {
            escaped.push(letter);
        }
    }
    escaped
}

fn push_escaped(to: &mut String, bytes: &[u8]) {
    for byte in bytes {
        write!(to, "%{byte:02X}").ok();
    }
}

#[cfg(test)]
mod tests;
