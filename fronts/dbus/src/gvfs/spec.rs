use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

use nova_files_network_api::{Connected, Server, Target};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const KIND: &str = "type";
const SMB_SHARE: &str = "smb-share";
const SMB_SERVER: &str = "smb-server";
const SERVER: &str = "server";
const SHARE: &str = "share";
const PORT: &str = "port";
const USER: &str = "user";
const DOMAIN: &str = "domain";
const DOMAIN_END: char = ';';
pub const TOP: &str = "/";
const TEXT_END: u8 = 0;

type Items = HashMap<String, OwnedValue>;
type Spec = (Vec<u8>, Items);

pub type Mount = (
    String,
    OwnedObjectPath,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    Vec<u8>,
    Spec,
    Vec<u8>,
);

pub fn connected((_, _, _, _, _, _, _, _, _, folder, spec, _): &Mount) -> Option<Connected> {
    let Some(Target::Share(share)) = target_of(&spec.1) else {
        return None;
    };
    let folder = text_bytes(folder);
    (!folder.is_empty()).then(|| Connected {
        share,
        folder: PathBuf::from(OsString::from_vec(folder.to_vec())),
    })
}

pub fn is_of((_, _, _, _, _, _, _, _, _, _, spec, _): &Mount, wanted: &Target) -> bool {
    match (target_of(&spec.1), wanted) {
        (Some(Target::Share(found)), Target::Share(share)) => found.same_folder(share),
        (Some(Target::Server(found)), Target::Server(server)) => found == *server,
        _ => false,
    }
}

pub fn text_bytes(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(&[TEXT_END]).unwrap_or(bytes)
}

pub fn ended(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(TEXT_END);
    bytes
}

fn target_of(items: &Items) -> Option<Target> {
    let item = |key: &str| {
        let bytes: Vec<u8> = items.get(key)?.try_clone().ok()?.try_into().ok()?;
        String::from_utf8(text_bytes(&bytes).to_vec()).ok()
    };
    let kind = item(KIND)?;
    let user = match (item(DOMAIN), item(USER)) {
        (Some(domain), Some(user)) => Some(format!("{domain}{DOMAIN_END}{user}")),
        (_, user) => user,
    };
    let server = Server {
        name: item(SERVER)?.to_lowercase(),
        port: item(PORT).and_then(|port| port.parse().ok()),
        user: user.filter(|user| !user.is_empty()),
    };
    match kind.as_str() {
        SMB_SHARE => Some(Target::Share(server.share(&item(SHARE)?))),
        SMB_SERVER => Some(Target::Server(server)),
        _ => None,
    }
}

pub fn spec_of(to: &Target) -> (Vec<u8>, HashMap<&'static str, Value<'static>>) {
    let server = to.server();
    let mut items = HashMap::from([(SERVER, ended(&server.name))]);
    match to {
        Target::Share(share) => {
            items.insert(KIND, ended(SMB_SHARE));
            items.insert(SHARE, ended(&share.name));
        }
        Target::Server(_) => {
            items.insert(KIND, ended(SMB_SERVER));
        }
    }
    if let Some(port) = server.port {
        items.insert(PORT, ended(&port.to_string()));
    }
    if let Some(user) = &server.user {
        let (domain, user) = match user.split_once(DOMAIN_END) {
            Some((domain, user)) => (Some(domain), user),
            None => (None, user.as_str()),
        };
        items.insert(USER, ended(user));
        if let Some(domain) = domain {
            items.insert(DOMAIN, ended(domain));
        }
    }
    let items = items
        .into_iter()
        .map(|(key, bytes)| (key, Value::from(bytes)))
        .collect();
    (ended(TOP), items)
}
