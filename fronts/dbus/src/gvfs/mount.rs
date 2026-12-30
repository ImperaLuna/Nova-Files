use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use nova_files_network_api::{
    Answer, Ask, Asked, Connected, NetworkFailure, Scheme, Share, Target,
};
use zbus::blocking::{Connection, Proxy, proxy};
use zbus::proxy::CacheProperties;
use zbus::zvariant::ObjectPath;

use super::question::{self, Questions, Stop};
use super::spec::{Mount, connected, is_of, spec_of};
use super::{ALL, GVFS, Gvfs, LIST, TRACKER, TRACKER_PATH, reach, settle};
use crate::errors::{NO_SERVICE, named};
use crate::{Bus, connect_within_timeout};

// GVfs itself waits this long, because a person may be typing a password.
// https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/common/gvfsdaemonprotocol.h
const CONNECT_TIMEOUT: Duration = Duration::from_mins(30);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(30);

const MOUNT_LOCATION: &str = "MountLocation";
pub const MOUNT: &str = "org.gtk.vfs.Mount";
const UNMOUNT: &str = "Unmount";
const NOBODY: &str = "";
const NOWHERE: &str = "/";
const FORCE: u32 = 1;

// GIO's error codes, in the name GDBus gives an error that has none of its own.
// https://docs.gtk.org/gio/error.IOErrorEnum.html
const GIO_ERROR: &str = "org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark.Code";
const NOT_SUPPORTED: &str = "15";
const ALREADY_MOUNTED: &str = "17";
const FAILED_HANDLED: &str = "30";
const TIMED_OUT: &str = "24";
const PERMISSION_DENIED: &str = "14";
const HOST_NOT_FOUND: &str = "28";
const CONNECTION_REFUSED: &str = "39";
const NOTHING_THERE: &str = "No such file or directory";
const OTHER_KEY: &str = "Host key verification failed";

pub fn connect(gvfs: &Gvfs, share: &Share, ask: Ask) -> Result<Connected, NetworkFailure> {
    let connected = mount(gvfs, &Target::Share(share.clone()), ask)?
        .as_ref()
        .and_then(connected)
        .ok_or_else(|| NetworkFailure::Failed("GVfs gave it no folder".to_owned()))?;
    settle::until_readable(&connected.start);
    Ok(connected)
}

pub fn mount(gvfs: &Gvfs, to: &Target, ask: Ask) -> Result<Option<Mount>, NetworkFailure> {
    let stopped = Arc::new(Mutex::new(None));
    let questions = Questions::new(
        (to.server(), gvfs.ssh.clone()),
        Arc::clone(&ask),
        Arc::clone(&stopped),
    );
    let connection = connect_within_timeout(gvfs.bus.clone(), move |builder| {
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
        .and_then(|tracker| tracker.call::<_, _, ()>(MOUNT_LOCATION, &(spec_of(to), source)));
    if let Err(error) = mounted
        && !is_gio(&error, ALREADY_MOUNTED)
    {
        let stopped = stopped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        return match stopped {
            Some(Stop::KeySaved) => mount_with_key_saved(gvfs, to, ask),
            Some(Stop::Failed(failure)) => Err(failure),
            None => Err(failure(&error, to)),
        };
    }
    find(&gvfs.bus, to)
}

pub fn disconnect(bus: &Bus, share: &Share) -> Result<(), NetworkFailure> {
    unmount(bus, &Target::Share(share.clone()))
}

fn mount_with_key_saved(
    gvfs: &Gvfs,
    to: &Target,
    ask: Ask,
) -> Result<Option<Mount>, NetworkFailure> {
    let asked_again = Arc::new(AtomicBool::new(false));
    let again = Arc::clone(&asked_again);
    let only_logins: Ask = Arc::new(move |asked| match asked {
        Asked::Key { .. } => {
            again.store(true, Ordering::SeqCst);
            Answer::GiveUp
        }
        Asked::Login(_) => ask(asked),
    });
    let mounted = mount(gvfs, to, only_logins);
    if asked_again.load(Ordering::SeqCst) {
        return Err(NetworkFailure::Failed("ssh doesn't keep keys".to_owned()));
    }
    mounted
}

pub fn unmount(bus: &Bus, to: &Target) -> Result<(), NetworkFailure> {
    let Some(mount) = find(bus, to)? else {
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
        Err(error) if find(bus, to)?.is_some() => Err(failure(&error, to)),
        Ok(()) | Err(_) => Ok(()),
    }
}

pub fn find(bus: &Bus, to: &Target) -> Result<Option<Mount>, NetworkFailure> {
    let connection =
        connect_within_timeout(bus.clone(), Ok).map_err(|_| NetworkFailure::NoService)?;
    let mounts: Vec<Mount> = tracker(&connection)
        .and_then(|tracker| tracker.call(LIST, &(ALL,)))
        .map_err(|error| failure(&error, to))?;
    Ok(mounts.into_iter().find(|mount| is_of(mount, to)))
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

pub fn failure(error: &zbus::Error, to: &Target) -> NetworkFailure {
    if is_gio(error, FAILED_HANDLED) {
        return NetworkFailure::Cancelled;
    }
    let Some((name, text)) = named(error) else {
        return NetworkFailure::Failed(error.to_string());
    };
    if NO_SERVICE.contains(&name.as_str()) || is_gio(error, NOT_SUPPORTED) {
        NetworkFailure::NoService
    } else if to.server().scheme == Scheme::Sftp {
        ssh_failure(error, text, to)
    } else if !reach::answers(&to.server()) {
        NetworkFailure::Unreachable
    } else if text.contains(NOTHING_THERE) && matches!(to, Target::Share(_)) {
        NetworkFailure::NoShare
    } else {
        NetworkFailure::Failed(text)
    }
}

fn ssh_failure(error: &zbus::Error, text: String, to: &Target) -> NetworkFailure {
    let gone = [TIMED_OUT, HOST_NOT_FOUND, CONNECTION_REFUSED];
    if gone.into_iter().any(|code| is_gio(error, code)) {
        NetworkFailure::Unreachable
    } else if is_gio(error, PERMISSION_DENIED) {
        NetworkFailure::Refused
    } else if text.contains(OTHER_KEY) {
        NetworkFailure::KeyChanged
    } else if !reach::answers(&to.server()) {
        NetworkFailure::Unreachable
    } else {
        NetworkFailure::Failed(text)
    }
}
