mod host_key;
mod mount;
mod question;
mod reach;
mod settle;
mod shares;
mod spec;

use std::thread;

use futures::{FutureExt as _, Stream, StreamExt as _, stream};
use nova_files_network_api::{Ask, Connected, NetworkFailure, NetworkService, Server, Share};
use zbus::fdo::DBusProxy;
use zbus::message::Type;
use zbus::names::BusName;
use zbus::proxy::CacheProperties;
use zbus::{MatchRule, MessageStream, Proxy};

pub use host_key::SshTools;

use crate::{Bus, connect_within_timeout};
use spec::{Mount, connected};

pub const GVFS: &str = "org.gtk.vfs.Daemon";
pub const TRACKER_PATH: &str = "/org/gtk/vfs/mounttracker";
const TRACKER: &str = "org.gtk.vfs.MountTracker";
const LIST: &str = "ListMounts2";
const ONLY_SHOWN: bool = true;
const ALL: bool = false;
const CHANGES: [&str; 2] = ["Mounted", "Unmounted"];
const THREAD: &str = "nova-files-dbus-gvfs";

type Seen = dyn Fn(Vec<Connected>) + Send + Sync;

pub struct Gvfs {
    bus: Bus,
    ssh: SshTools,
}

impl Gvfs {
    pub fn new(bus: Bus) -> Self {
        Self::with_ssh(bus, SshTools::default())
    }

    pub const fn with_ssh(bus: Bus, ssh: SshTools) -> Self {
        Self { bus, ssh }
    }
}

impl NetworkService for Gvfs {
    fn follow(&self, seen: Box<Seen>) {
        let bus = self.bus.clone();
        let spawned = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || match connect_within_timeout(bus, Ok) {
                Ok(connection) => zbus::block_on(watch(connection.inner(), &seen)),
                Err(error) => log::warn!("network folders won't show: {error}"),
            });
        if let Err(error) = spawned {
            log::warn!("network folders won't show: {error}");
        }
    }

    fn connect(&self, share: &Share, ask: Ask) -> Result<Connected, NetworkFailure> {
        mount::connect(self, share, ask)
    }

    fn shares(&self, server: &Server, ask: Ask) -> Result<Vec<String>, NetworkFailure> {
        shares::list(self, server, ask)
    }

    fn disconnect(&self, share: &Share) -> Result<(), NetworkFailure> {
        mount::disconnect(&self.bus, share)
    }
}

async fn watch(connection: &zbus::Connection, seen: &Seen) {
    let (tracker, bus, mut heard) = match listen(connection).await {
        Ok(listening) => listening,
        Err(error) => {
            log::warn!("network folders won't show: {error}");
            return;
        }
    };
    loop {
        if let Some(connected) = read(&tracker, &bus).await {
            seen(connected);
        }
        if heard.next().await.is_none() {
            seen(Vec::new());
            return;
        }
        while heard.next().now_or_never() == Some(Some(())) {}
    }
}

async fn listen(
    connection: &zbus::Connection,
) -> zbus::Result<(
    Proxy<'static>,
    DBusProxy<'static>,
    impl Stream<Item = ()> + Unpin,
)> {
    let tracker = zbus::proxy::Builder::new(connection)
        .destination(GVFS)?
        .path(TRACKER_PATH)?
        .interface(TRACKER)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let bus = DBusProxy::new(connection).await?;
    let mut changes = Vec::new();
    for change in CHANGES {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(TRACKER)?
            .member(change)?
            .path(TRACKER_PATH)?
            .build();
        changes.push(
            MessageStream::for_match_rule(rule, connection, None)
                .await?
                .map(drop),
        );
    }
    let owners = bus
        .receive_name_owner_changed_with_args(&[(0, GVFS)])
        .await?
        .map(drop);
    Ok((
        tracker,
        bus,
        stream::select(stream::select_all(changes), owners),
    ))
}

async fn read(tracker: &Proxy<'_>, bus: &DBusProxy<'_>) -> Option<Vec<Connected>> {
    let name = BusName::try_from(GVFS).ok()?;
    if !bus.name_has_owner(name).await.ok()? {
        return Some(Vec::new());
    }
    match tracker.call::<_, _, Vec<Mount>>(LIST, &(ONLY_SHOWN,)).await {
        Ok(mounts) => Some(mounts.iter().filter_map(connected).collect()),
        Err(error) => {
            log::warn!("can't list the network folders: {error}");
            None
        }
    }
}
