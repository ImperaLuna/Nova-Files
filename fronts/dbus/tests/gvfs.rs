#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test setup should fail loudly"
)]
#![expect(
    clippy::used_underscore_binding,
    reason = "zbus reads every argument of a method, used or not"
)]

use std::collections::HashMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use nova_files_api::Password;
use nova_files_dbus::{GVFS, GVFS_PATH, Gvfs};
use nova_files_network_api::{
    AskLogin, Connected, Login, LoginAnswer, LoginAsked, NetworkFailure, NetworkService as _,
    Server, Share,
};
use nova_files_test_folder::TestFolder;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface};

mod support;

use support::{PrivateBus, WAIT};

const MOUNT_PATH: &str = "/org/gtk/vfs/mount/1";
const RIGHT: &str = "right";
const ASKS_ALL: u32 = 31;

type Items = HashMap<String, OwnedValue>;
type Mount = (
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
    (Vec<u8>, Items),
    Vec<u8>,
);
type Source = (String, OwnedObjectPath);
type Reply = (bool, bool, String, String, String, bool, u32);

#[derive(Clone)]
struct Tracker {
    folders: PathBuf,
    mounted: Arc<Mutex<Vec<Mount>>>,
    replies: Arc<Mutex<Vec<Reply>>>,
    shares: Arc<Mutex<Vec<(&'static str, u32)>>>,
    lost_server: Arc<AtomicBool>,
}

struct Mounted(Tracker);

fn text(items: &Items, key: &str) -> String {
    let bytes: Vec<u8> = items[key].try_clone().unwrap().try_into().unwrap();
    String::from_utf8(bytes.strip_suffix(&[0]).unwrap().to_vec()).unwrap()
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark")]
enum Gio {
    #[zbus(error)]
    ZBus(zbus::Error),
    Code0(String),
    Code30(String),
}

#[interface(name = "org.gtk.vfs.MountTracker")]
impl Tracker {
    #[zbus(name = "ListMounts2")]
    fn list_mounts2(&self, only_shown: bool) -> Vec<Mount> {
        let mut mounts = self.mounted.lock().unwrap().clone();
        mounts.retain(|mount| !only_shown || mount.8);
        mounts
    }

    async fn mount_location(
        &self,
        spec: (Vec<u8>, Items),
        source: Source,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Gio> {
        assert_eq!(spec.0, b"/\0", "GVfs crashes on an empty prefix");
        let is_share = spec.1.contains_key("share");
        let share = if is_share {
            text(&spec.1, "share")
        } else {
            String::new()
        };
        if share == "missing" {
            return Err(Gio::Code0(
                "Failed to mount Windows share: No such file or directory".to_owned(),
            ));
        }
        let person =
            zbus::Proxy::new(connection, source.0, source.1, "org.gtk.vfs.MountOperation").await?;
        loop {
            let asked = ("Enter", "me", "WORKGROUP", ASKS_ALL);
            let reply: Reply = person.call("AskPassword", &asked).await?;
            self.replies.lock().unwrap().push(reply.clone());
            let (_, aborted, password, ..) = reply;
            if aborted {
                return Err(Gio::Code30("Password dialog cancelled".to_owned()));
            }
            if password == RIGHT {
                break;
            }
        }
        let folder = self.folders.join(&share);
        fs::create_dir_all(&folder).unwrap();
        let owner = connection.unique_name().unwrap().as_str();
        let mut mount = mount(owner, &folder, spec.1);
        if !is_share {
            self.lost_server.store(false, Ordering::SeqCst);
            (mount.8, mount.9) = (false, bytes(""));
        }
        self.mounted.lock().unwrap().push(mount.clone());
        Self::mounted(&emitter, mount).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn mounted(emitter: &SignalEmitter<'_>, mount: Mount) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn unmounted(emitter: &SignalEmitter<'_>, mount: Mount) -> zbus::Result<()>;
}

type Info = Vec<(String, u32, OwnedValue)>;

fn info(name: &str, kind: u32) -> Info {
    let owned = |value: Value<'_>| value.try_to_owned().unwrap();
    vec![
        ("standard::type".to_owned(), 1, owned(Value::from(kind))),
        (
            "standard::name".to_owned(),
            1,
            owned(Value::from(bytes(name))),
        ),
    ]
}

#[interface(name = "org.gtk.vfs.Mount")]
impl Mounted {
    #[expect(clippy::too_many_arguments, reason = "GVfs's own method")]
    async fn enumerate(
        &self,
        path: Vec<u8>,
        listener: String,
        attributes: String,
        _flags: u32,
        _uri: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> fdo::Result<()> {
        assert_eq!(path, b"/\0");
        assert_eq!(attributes, "standard::name,standard::type");
        let asker = header.sender().unwrap().to_owned();
        let interface = "org.gtk.vfs.Enumerator";
        let listener = zbus::Proxy::new(connection, asker, listener, interface).await?;
        let mut shares = self.0.shares.lock().unwrap().clone();
        if self.0.lost_server.load(Ordering::SeqCst) {
            shares.clear();
        }
        for (name, kind) in shares {
            listener
                .call::<_, _, ()>("GotInfo", &(vec![info(name, kind)],))
                .await?;
        }
        listener.call::<_, _, ()>("Done", &()).await?;
        Ok(())
    }

    async fn unmount(
        &self,
        _owner: String,
        _operation: OwnedObjectPath,
        flags: u32,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> fdo::Result<()> {
        assert_eq!(flags, 1, "a share in use is disconnected all the same");
        let gone = self.0.mounted.lock().unwrap().pop().unwrap();
        let emitter = SignalEmitter::new(connection, GVFS_PATH)?;
        Tracker::unmounted(&emitter, gone).await?;
        Ok(())
    }
}

fn bytes(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

fn mount(owner: &str, folder: &Path, items: Items) -> Mount {
    let icon = || ". GThemedIcon folder-remote folder".to_owned();
    (
        owner.to_owned(),
        ObjectPath::try_from(MOUNT_PATH).unwrap().into(),
        "media on nas".to_owned(),
        "smb-share:server=nas,share=media".to_owned(),
        String::new(),
        icon(),
        icon(),
        String::new(),
        true,
        bytes(folder.to_str().unwrap()),
        (bytes("/"), items),
        bytes("/"),
    )
}

struct StandIn {
    tracker: Tracker,
    _connection: Connection,
    _folders: TestFolder,
}

impl StandIn {
    fn start(bus: &PrivateBus) -> Self {
        let folders = TestFolder::new("gvfs");
        let tracker = Tracker {
            folders: folders.path().to_path_buf(),
            mounted: Arc::default(),
            replies: Arc::default(),
            shares: Arc::default(),
            lost_server: Arc::default(),
        };
        let connection = Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at(GVFS_PATH, tracker.clone())
            .unwrap()
            .serve_at(MOUNT_PATH, Mounted(tracker.clone()))
            .unwrap()
            .name(GVFS)
            .unwrap()
            .build()
            .unwrap();
        Self {
            tracker,
            _connection: connection,
            _folders: folders,
        }
    }

    fn folder(&self, share: &str) -> PathBuf {
        self.tracker.folders.join(share)
    }
}

fn answering(answers: Vec<LoginAnswer>) -> (AskLogin, mpsc::Receiver<LoginAsked>) {
    let (sender, asked) = mpsc::channel();
    let answers = Mutex::new((answers.into_iter(), sender));
    let ask = Arc::new(move |question| {
        let mut answers = answers.lock().unwrap();
        answers.1.send(question).ok();
        answers.0.next().unwrap_or(LoginAnswer::GiveUp)
    });
    (ask, asked)
}

fn login(name: &str, password: &str, remember: bool) -> LoginAnswer {
    LoginAnswer::Login(Login {
        name: name.to_owned(),
        password: Password(password.to_owned()),
        remember,
    })
}

fn share(server: &TcpListener, name: &str) -> Share {
    let port = server.local_addr().unwrap().port();
    Share::new("127.0.0.1", Some(port), name, None)
}

fn server() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).unwrap()
}

#[test]
fn a_share_connects_with_the_login_its_server_takes() {
    let (bus, server) = (PrivateBus::start(), server());
    let gvfs = StandIn::start(&bus);
    let (ask, asked) = answering(vec![
        LoginAnswer::Guest,
        login("me", "wrong", false),
        login("WORK\\me", RIGHT, true),
    ]);
    let media = share(&server, "media");
    assert_eq!(
        Gvfs::new(bus.bus()).connect(&media, ask),
        Ok(gvfs.folder("media"))
    );
    let first = asked.try_recv().unwrap();
    assert_eq!(
        first,
        LoginAsked {
            name: "me".to_owned(),
            picks_name: true,
            can_remember: true,
            guest: true,
        }
    );
    let replies = gvfs.tracker.replies.lock().unwrap().clone();
    let guests: Vec<bool> = replies.iter().map(|reply| reply.5).collect();
    assert_eq!(guests, [true, false, false]);
    let (_, _, _, name, domain, _, save) = replies.last().unwrap().clone();
    assert_eq!((name.as_str(), domain.as_str(), save), ("me", "WORK", 2));
}

#[test]
fn giving_up_is_cancelled_and_a_missing_share_is_told_from_a_missing_server() {
    let (bus, server) = (PrivateBus::start(), server());
    let _gvfs = StandIn::start(&bus);
    let gvfs = Gvfs::new(bus.bus());
    let connect = |share: &Share| gvfs.connect(share, answering(Vec::new()).0);
    assert_eq!(
        connect(&share(&server, "media")),
        Err(NetworkFailure::Cancelled)
    );
    let missing = share(&server, "missing");
    assert_eq!(connect(&missing), Err(NetworkFailure::NoShare));
    drop(server);
    assert_eq!(connect(&missing), Err(NetworkFailure::Unreachable));
}

#[test]
fn without_gvfs_there_is_no_service() {
    let (bus, server) = (PrivateBus::start(), server());
    let gvfs = Gvfs::new(bus.bus());
    let media = share(&server, "media");
    assert_eq!(
        gvfs.connect(&media, answering(Vec::new()).0),
        Err(NetworkFailure::NoService)
    );
    assert_eq!(gvfs.disconnect(&media), Err(NetworkFailure::NoService));
}

#[test]
fn shares_are_followed_as_they_come_and_go_and_other_mounts_are_left_out() {
    let (bus, server) = (PrivateBus::start(), server());
    let gvfs = StandIn::start(&bus);
    let trash = HashMap::from([(
        "type".to_owned(),
        Value::from(bytes("trash")).try_to_owned().unwrap(),
    )]);
    let trash = mount("x", Path::new("/trash"), trash);
    gvfs.tracker.mounted.lock().unwrap().push(trash);
    let service = Gvfs::new(bus.bus());
    let (sender, seen) = mpsc::channel();
    service.follow(Box::new(move |shares| {
        sender.send(shares).ok();
    }));
    let next = || seen.recv_timeout(WAIT).unwrap();
    assert_eq!(next(), []);

    let media = share(&server, "media");
    let (ask, _) = answering(vec![login("me", RIGHT, false)]);
    service.connect(&media, ask).unwrap();
    let connected = Connected {
        share: media.clone(),
        folder: gvfs.folder("media"),
    };
    assert_eq!(next(), [connected]);
    assert_eq!(service.disconnect(&media), Ok(()));
    assert_eq!(next(), []);
    assert_eq!(service.disconnect(&media), Ok(()), "already done");
}

#[test]
fn a_server_lists_its_shares_and_logs_in_only_the_first_time() {
    const SHARE: u32 = 6;
    const WORKGROUP: u32 = 5;
    let (bus, listens) = (PrivateBus::start(), server());
    let gvfs = StandIn::start(&bus);
    let nas = Server {
        name: "127.0.0.1".to_owned(),
        port: Some(listens.local_addr().unwrap().port()),
        user: None,
    };
    *gvfs.tracker.shares.lock().unwrap() =
        vec![("media", SHARE), ("HOME", WORKGROUP), ("C$", SHARE)];
    let service = Gvfs::new(bus.bus());
    let give_up = || answering(Vec::new()).0;
    assert_eq!(
        service.shares(&nas, give_up()),
        Err(NetworkFailure::Cancelled)
    );
    let (ask, _) = answering(vec![login("me", RIGHT, false)]);
    let names: Result<_, NetworkFailure> = Ok(vec!["media".to_owned(), "C$".to_owned()]);
    assert_eq!(service.shares(&nas, ask), names);
    assert_eq!(service.shares(&nas, give_up()), names);

    gvfs.tracker.lost_server.store(true, Ordering::SeqCst);
    let right = || answering(vec![login("me", RIGHT, false)]).0;
    assert_eq!(service.shares(&nas, right()), names, "asked afresh");
    gvfs.tracker.shares.lock().unwrap().clear();
    assert_eq!(service.shares(&nas, right()), Ok(Vec::new()));
    drop(listens);
    assert_eq!(
        service.shares(&nas, give_up()),
        Err(NetworkFailure::Unreachable)
    );
}
