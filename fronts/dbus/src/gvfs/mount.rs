use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nova_files_network_api::{AskLogin, Connected, NetworkFailure, Share};
use zbus::blocking::{Connection, Proxy, proxy};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::question::{self, Questions};
use super::{GVFS, LIST, ONLY_SHOWN, TRACKER, TRACKER_PATH, reach, settle};
use crate::errors::{NO_SERVICE, named};
use crate::{Bus, connect_within_timeout};

// GVfs itself waits this long, because a person may be typing a password.
// https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/common/gvfsdaemonprotocol.h
const CONNECT_TIMEOUT: Duration = Duration::from_mins(30);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(30);

const MOUNT_LOCATION: &str = "MountLocation";
const MOUNT: &str = "org.gtk.vfs.Mount";
const UNMOUNT: &str = "Unmount";
const NOBODY: &str = "";
const NOWHERE: &str = "/";
const FORCE: u32 = 1;

const KIND: &str = "type";
const SMB_SHARE: &str = "smb-share";
const SERVER: &str = "server";
const SHARE: &str = "share";
const PORT: &str = "port";
const USER: &str = "user";
const DOMAIN: &str = "domain";
const DOMAIN_END: char = ';';
const WHOLE_SHARE: &str = "/";
const TEXT_END: u8 = 0;

// GIO's error codes, in the name GDBus gives an error that has none of its own.
// https://docs.gtk.org/gio/error.IOErrorEnum.html
const GIO_ERROR: &str = "org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark.Code";
const NOT_SUPPORTED: &str = "15";
const ALREADY_MOUNTED: &str = "17";
const FAILED_HANDLED: &str = "30";
const NOTHING_THERE: &str = "No such file or directory";

type Spec = (Vec<u8>, HashMap<String, OwnedValue>);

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
    let folder = text_bytes(folder);
    let share = share_of(&spec.1)?;
    (!folder.is_empty()).then(|| Connected {
        share,
        folder: PathBuf::from(OsString::from_vec(folder.to_vec())),
    })
}

fn text_bytes(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(&[TEXT_END]).unwrap_or(bytes)
}

fn share_of(items: &HashMap<String, OwnedValue>) -> Option<Share> {
    let item = |key: &str| {
        let bytes: Vec<u8> = items.get(key)?.try_clone().ok()?.try_into().ok()?;
        String::from_utf8(text_bytes(&bytes).to_vec()).ok()
    };
    if item(KIND)? != SMB_SHARE {
        return None;
    }
    let port = item(PORT).and_then(|port| port.parse().ok());
    let user = match (item(DOMAIN), item(USER)) {
        (Some(domain), Some(user)) => Some(format!("{domain}{DOMAIN_END}{user}")),
        (_, user) => user,
    };
    Some(Share::new(
        &item(SERVER)?,
        port,
        &item(SHARE)?,
        user.as_deref(),
    ))
}

fn spec_of(share: &Share) -> (Vec<u8>, HashMap<&'static str, Value<'static>>) {
    let bytes = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(TEXT_END);
        bytes
    };
    let mut items = HashMap::from([
        (KIND, bytes(SMB_SHARE)),
        (SERVER, bytes(&share.server)),
        (SHARE, bytes(&share.name)),
    ]);
    if let Some(port) = share.port {
        items.insert(PORT, bytes(&port.to_string()));
    }
    if let Some(user) = &share.user {
        let (domain, user) = match user.split_once(DOMAIN_END) {
            Some((domain, user)) => (Some(domain), user),
            None => (None, user.as_str()),
        };
        items.insert(USER, bytes(user));
        if let Some(domain) = domain {
            items.insert(DOMAIN, bytes(domain));
        }
    }
    let items = items
        .into_iter()
        .map(|(key, bytes)| (key, Value::from(bytes)))
        .collect();
    (bytes(WHOLE_SHARE), items)
}

pub fn connect(bus: &Bus, share: &Share, ask: AskLogin) -> Result<PathBuf, NetworkFailure> {
    let unreachable = Arc::new(AtomicBool::new(false));
    let questions = Questions::new(share.clone(), ask, Arc::clone(&unreachable));
    let connection = connect_within_timeout(bus.clone(), move |builder| {
        builder
            .method_timeout(CONNECT_TIMEOUT)
            .serve_at(question::PATH, questions)
    })
    .map_err(|_| NetworkFailure::NoService)?;
    let asker = connection
        .unique_name()
        .map(ToString::to_string)
        .ok_or(NetworkFailure::NoService)?;
    let source = (asker, ObjectPath::from_static_str_unchecked(question::PATH));
    let mounted = tracker(&connection)
        .and_then(|tracker| tracker.call::<_, _, ()>(MOUNT_LOCATION, &(spec_of(share), source)));
    if let Err(error) = mounted
        && !is_gio(&error, ALREADY_MOUNTED)
    {
        return Err(if unreachable.load(Ordering::SeqCst) {
            NetworkFailure::Unreachable
        } else {
            failure(&error, share)
        });
    }
    let folder = find(bus, share)?
        .as_ref()
        .and_then(connected)
        .map(|connected| connected.folder)
        .ok_or_else(|| NetworkFailure::Failed("GVfs gave it no folder".to_owned()))?;
    settle::until_readable(&folder);
    Ok(folder)
}

pub fn disconnect(bus: &Bus, share: &Share) -> Result<(), NetworkFailure> {
    let Some(mount) = find(bus, share)? else {
        return Ok(());
    };
    let connection = connect_within_timeout(bus.clone(), |builder| {
        Ok(builder.method_timeout(DISCONNECT_TIMEOUT))
    })
    .map_err(|_| NetworkFailure::NoService)?;
    let (owner, path, ..) = &mount;
    let nobody = (
        NOBODY,
        ObjectPath::from_static_str_unchecked(NOWHERE),
        FORCE,
    );
    let unmounted = Proxy::new(&connection, owner.as_str(), path.as_ref(), MOUNT)
        .and_then(|mounted| mounted.call::<_, _, ()>(UNMOUNT, &nobody));
    match unmounted {
        Err(error) if find(bus, share)?.is_some() => Err(failure(&error, share)),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn find(bus: &Bus, share: &Share) -> Result<Option<Mount>, NetworkFailure> {
    let connection =
        connect_within_timeout(bus.clone(), Ok).map_err(|_| NetworkFailure::NoService)?;
    let mounts: Vec<Mount> = tracker(&connection)
        .and_then(|tracker| tracker.call(LIST, &(ONLY_SHOWN,)))
        .map_err(|error| failure(&error, share))?;
    Ok(mounts
        .into_iter()
        .find(|mount| connected(mount).is_some_and(|found| found.share.same_folder(share))))
}

fn tracker(connection: &Connection) -> zbus::Result<Proxy<'static>> {
    proxy::Builder::new(connection)
        .destination(GVFS)?
        .path(TRACKER_PATH)?
        .interface(TRACKER)?
        .cache_properties(CacheProperties::No)
        .build()
}

fn is_gio(error: &zbus::Error, code: &str) -> bool {
    named(error).is_some_and(|(name, _)| name.strip_prefix(GIO_ERROR) == Some(code))
}

fn failure(error: &zbus::Error, share: &Share) -> NetworkFailure {
    if is_gio(error, FAILED_HANDLED) {
        return NetworkFailure::Cancelled;
    }
    let Some((name, text)) = named(error) else {
        return NetworkFailure::Failed(error.to_string());
    };
    if NO_SERVICE.contains(&name.as_str()) || is_gio(error, NOT_SUPPORTED) {
        NetworkFailure::NoService
    } else if !reach::answers(share) {
        NetworkFailure::Unreachable
    } else if text.contains(NOTHING_THERE) {
        NetworkFailure::NoShare
    } else {
        NetworkFailure::Failed(text)
    }
}
