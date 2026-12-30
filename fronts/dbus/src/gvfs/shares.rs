use std::io::ErrorKind;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use nova_files_network_api::{Ask, NetworkFailure, Server, Target};
use zbus::blocking::Proxy;
use zbus::interface;
use zbus::zvariant::{OwnedValue, Value};

use super::mount::{self, MOUNT};
use super::spec::{Mount, TOP, ended, text_bytes};
use super::{Gvfs, reach};
use crate::{Bus, connect_within_timeout};

const PATH: &str = "/io/github/ImperaLuna/NovaFiles/NetworkShares";
const TIMEOUT: Duration = Duration::from_secs(10);
const ENUMERATE: &str = "Enumerate";
const NO_FLAGS: u32 = 0;
const NO_URI: &str = "";

const NAME: &str = "standard::name";
const KIND: &str = "standard::type";
const WANTED: &str = "standard::name,standard::type";
// GVfs lists a share as something to mount, and a workgroup or another server as a shortcut.
// https://docs.gtk.org/gio/enum.FileType.html
const MOUNTABLE: u32 = 6;

type Info = Vec<(String, u32, OwnedValue)>;

enum Heard {
    Names(Vec<String>),
    Done,
}

struct Listener(Sender<Heard>);

#[interface(name = "org.gtk.vfs.Enumerator", spawn = false)]
impl Listener {
    fn got_info(&self, infos: Vec<Info>) {
        let names = infos
            .into_iter()
            .filter_map(|info| share_named(&info))
            .collect();
        self.0.send(Heard::Names(names)).ok();
    }

    fn done(&self) {
        self.0.send(Heard::Done).ok();
    }
}

fn share_named(info: &Info) -> Option<String> {
    let value = |key: &str| {
        info.iter()
            .find(|(name, ..)| name == key)
            .map(|found| &found.2)
    };
    if !matches!(**value(KIND)?, Value::U32(MOUNTABLE)) {
        return None;
    }
    let name: Vec<u8> = value(NAME)?.try_clone().ok()?.try_into().ok()?;
    String::from_utf8(text_bytes(&name).to_vec()).ok()
}

pub fn list(gvfs: &Gvfs, server: &Server, ask: Ask) -> Result<Vec<String>, NetworkFailure> {
    let (bus, to) = (&gvfs.bus, Target::Server(server.clone()));
    if let Some(mounted) = mount::find(bus, &to)? {
        let names = names(bus, &mounted, &to)?;
        if !names.is_empty() {
            return Ok(names);
        }
        // GVfs gives an empty list once it has lost the server, and for a while after it is back.
        // https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gvfsbackendsmbbrowse.c
        if !reach::answers(server) {
            return Err(NetworkFailure::Unreachable);
        }
        mount::unmount(bus, &to)?;
    }
    let mounted = mount::mount(gvfs, &to, ask)?
        .ok_or_else(|| NetworkFailure::Failed("GVfs gave no list".to_owned()))?;
    names(bus, &mounted, &to)
}

fn names(bus: &Bus, (owner, path, ..): &Mount, to: &Target) -> Result<Vec<String>, NetworkFailure> {
    let (sender, heard) = mpsc::channel();
    let connection = connect_within_timeout(bus.clone(), move |builder| {
        builder
            .method_timeout(TIMEOUT)
            .serve_at(PATH, Listener(sender))
    })
    .map_err(|_| NetworkFailure::NoService)?;
    let request = (ended(TOP), PATH, WANTED, NO_FLAGS, NO_URI);
    Proxy::new(&connection, owner.as_str(), path.as_ref(), MOUNT)
        .and_then(|mounted| mounted.call::<_, _, ()>(ENUMERATE, &request))
        .map_err(|error| match error {
            zbus::Error::InputOutput(error) if error.kind() == ErrorKind::TimedOut => {
                NetworkFailure::Unreachable
            }
            error => mount::failure(&error, to),
        })?;
    let mut names = Vec::new();
    loop {
        match heard.recv_timeout(TIMEOUT) {
            Ok(Heard::Names(more)) => names.extend(more),
            Ok(Heard::Done) => return Ok(names),
            Err(_) => return Err(NetworkFailure::Unreachable),
        }
    }
}
