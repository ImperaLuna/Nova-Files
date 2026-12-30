use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use nova_files_api::{HiddenFiles, Listing, ListingId, Order, Password};
use nova_files_test_folder::TestFolder;

use super::*;

const WAIT: Duration = Duration::from_secs(10);
const ME: ClientId = ClientId(1);
const FIRST: ConnectId = ConnectId(1);

type Script = Box<dyn Fn(&Share, &Ask) -> Result<PathBuf, NetworkFailure> + Send + Sync>;
type Seen = Box<dyn Fn(Vec<Connected>) + Send + Sync>;

struct Scripted {
    connects: Script,
    seen: Mutex<Option<Seen>>,
    disconnected: Mutex<Vec<Share>>,
    let_go: (Mutex<Sender<Share>>, Mutex<Receiver<Share>>),
}

struct Handle(Arc<Scripted>);

impl NetworkService for Handle {
    fn follow(&self, seen: Seen) {
        assert!(lock(&self.0.seen).replace(seen).is_none(), "followed twice");
    }

    fn connect(&self, share: &Share, ask: Ask) -> Result<Connected, NetworkFailure> {
        let folder = (self.0.connects)(share, &ask)?;
        Ok(at(share, folder))
    }

    fn shares(&self, server: &Server, ask: Ask) -> Result<Vec<String>, NetworkFailure> {
        (self.0.connects)(&server.share("ADMIN$"), &ask)?;
        Ok(vec!["photos".to_owned(), "ADMIN$".to_owned()])
    }

    fn disconnect(&self, share: &Share) -> Result<(), NetworkFailure> {
        lock(&self.0.disconnected).push(share.clone());
        lock(&self.0.let_go.0).send(share.clone()).ok();
        Ok(())
    }
}

impl Scripted {
    fn report(&self, connected: Vec<Connected>) {
        lock(&self.seen).as_ref().unwrap()(connected);
    }
}

struct Client {
    events: Events,
    heard: Receiver<Event>,
}

impl Client {
    fn new() -> Self {
        let (sender, heard): (Sender<Event>, _) = mpsc::channel();
        Self {
            events: Arc::new(sender),
            heard,
        }
    }

    fn next(&self) -> Event {
        self.heard.recv_timeout(WAIT).unwrap()
    }

    fn list(&self) -> NetworkList {
        match self.next() {
            Event::Network(list) => (*list).clone(),
            other => panic!("not the list: {other:?}"),
        }
    }
}

fn share(name: &str) -> Share {
    Share::new("nas", None, name, None)
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(format!("/net/{name}"))
}

fn at(share: &Share, folder: PathBuf) -> Connected {
    Connected {
        share: share.clone(),
        start: folder.clone(),
        folder,
    }
}

fn connected(name: &str) -> Connected {
    at(&share(name), folder(name))
}

fn opened(name: &str) -> Opened {
    Opened::Share(connected(name))
}

fn login(password: &str, remember: bool) -> Login {
    Login {
        name: "me".to_owned(),
        password: Password(password.to_owned()),
        remember,
    }
}

fn asked() -> LoginAsked {
    LoginAsked {
        name: "me".to_owned(),
        picks_name: true,
        can_remember: true,
        guest: true,
        question: None,
    }
}

fn takes_the_right_password(share: &Share, ask: &Ask) -> Result<PathBuf, NetworkFailure> {
    loop {
        match ask(Asked::Login(asked())) {
            Answer::GiveUp => return Err(NetworkFailure::Cancelled),
            Answer::Login(login) if login.password.0 == "right" => {
                return Ok(folder(&share.name));
            }
            Answer::Guest | Answer::Trust | Answer::Login(_) => {}
        }
    }
}

fn store(connects: Script) -> (Store, Arc<Scripted>) {
    let store = Store::open(None);
    let (sender, receiver) = mpsc::channel();
    let scripted = Arc::new(Scripted {
        let_go: (Mutex::new(sender), Mutex::new(receiver)),
        connects,
        seen: Mutex::default(),
        disconnected: Mutex::default(),
    });
    store.offer(Arc::new(Handle(Arc::clone(&scripted))));
    (store, scripted)
}

fn asks_again(client: &Client) -> bool {
    match client.next() {
        Event::LoginNeeded { id, again, .. } => {
            assert_eq!(id, FIRST);
            again
        }
        other => panic!("no login asked: {other:?}"),
    }
}

fn done(result: Result<PathBuf, NetworkFailure>) -> Event {
    let result = result.map(|folder| {
        let name = folder.file_name().unwrap().to_string_lossy();
        Opened::Share(connected(&name))
    });
    Event::Connected { id: FIRST, result }
}

fn target(name: &str) -> Target {
    Target::Share(share(name))
}

fn connect(store: &Store, client: &Client, name: &str) {
    store
        .connect((ME, FIRST), &client.events, &target(name))
        .unwrap();
}

#[test]
fn a_share_that_lets_guests_in_asks_nothing() {
    let (store, _) = store(Box::new(|share, ask| match ask(Asked::Login(asked())) {
        Answer::Guest => Ok(folder(&share.name)),
        other => panic!("not tried as a guest: {other:?}"),
    }));
    let client = Client::new();
    connect(&store, &client, "open");
    assert_eq!(client.next(), done(Ok(folder("open"))));
}

#[test]
fn a_wrong_login_is_asked_again_and_a_right_one_opens_the_next_share_too() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    connect(&store, &client, "media");
    assert!(!asks_again(&client));
    store.answer((ME, FIRST), &Answer::Login(login("wrong", false)));
    assert!(asks_again(&client));
    store.answer((ME, FIRST), &Answer::Login(login("right", false)));
    assert_eq!(client.next(), done(Ok(folder("media"))));

    connect(&store, &client, "photos");
    assert_eq!(client.next(), done(Ok(folder("photos"))));
}

#[test]
fn a_login_is_forgotten_once_its_server_has_no_connected_share() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    connect(&store, &client, "media");
    asks_again(&client);
    store.answer((ME, FIRST), &Answer::Login(login("right", false)));
    client.next();
    scripted.report(vec![connected("media")]);
    scripted.report(Vec::new());
    client.list();
    client.list();

    connect(&store, &client, "photos");
    assert!(!asks_again(&client));
    store.cancel((ME, FIRST));
}

#[test]
fn only_a_remembered_login_that_worked_keeps_the_share() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    connect(&store, &client, "media");
    asks_again(&client);
    store.answer((ME, FIRST), &Answer::Login(login("wrong", true)));
    asks_again(&client);
    store.answer((ME, FIRST), &Answer::Login(login("right", true)));
    assert_eq!(client.list().kept, [target("media")]);
    assert_eq!(client.next(), done(Ok(folder("media"))));
}

#[test]
fn giving_up_ends_the_question_and_whatever_connected_meanwhile_is_let_go() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    connect(&store, &client, "media");
    asks_again(&client);
    store.cancel((ME, FIRST));

    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let (store, scripted) = self::store(Box::new(move |share, _| {
        lock(&gate).recv_timeout(WAIT).ok();
        Ok(folder(&share.name))
    }));
    connect(&store, &client, "media");
    store.cancel((ME, FIRST));
    go.send(()).unwrap();
    let let_go = scripted.let_go.1.lock().unwrap().recv_timeout(WAIT);
    assert_eq!(let_go, Ok(share("media")));
    assert!(client.heard.try_recv().is_err());
}

#[test]
fn a_client_that_leaves_gives_up_its_question() {
    let (over, ended) = mpsc::channel();
    let over = Mutex::new(over);
    let (store, _) = store(Box::new(move |share, ask| {
        let result = takes_the_right_password(share, ask);
        lock(&over).send(result.clone()).ok();
        result
    }));
    let client = Client::new();
    connect(&store, &client, "media");
    asks_again(&client);
    store.forget(ME);
    assert_eq!(
        ended.recv_timeout(WAIT).unwrap(),
        Err(NetworkFailure::Cancelled)
    );
}

#[test]
fn a_share_already_connected_opens_without_the_service() {
    let (store, scripted) = store(Box::new(|_, _| panic!("connected twice")));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    scripted.report(vec![connected("media")]);
    assert_eq!(client.list().connected, [connected("media")]);
    connect(&store, &client, "media");
    assert_eq!(client.next(), done(Ok(folder("media"))));
}

#[test]
fn without_a_service_nothing_connects_and_kept_shares_still_show() {
    let state = TestFolder::new("network-kept");
    let client = Client::new();
    let store = Store::open(Some(state.path()));
    store.listen(ME, &client.events).unwrap();
    assert_eq!(client.list(), NetworkList::default());
    store.keep(target("media"), true);
    store.keep(target("media"), true);
    assert_eq!(client.list().kept, [target("media")]);
    connect(&store, &client, "media");
    assert_eq!(client.next(), done(Err(NetworkFailure::NoService)));
    store.disconnect(&client.events, target("media")).unwrap();
    assert_eq!(
        client.next(),
        Event::Disconnected {
            target: target("media"),
            result: Err(NetworkFailure::NoService)
        }
    );
}

#[test]
fn a_check_says_whether_the_folder_can_be_read() {
    let here = TestFolder::new("network-check");
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    scripted.report(vec![
        at(&share("media"), here.path().to_path_buf()),
        connected("gone"),
    ]);
    client.list();
    for (name, answers) in [("media", true), ("gone", false), ("never", false)] {
        store.check(&client.events, share(name)).unwrap();
        let share = share(name);
        assert_eq!(client.next(), Event::Checked { share, answers });
    }
}

const OTHER: ClientId = ClientId(2);
const SECOND: ConnectId = ConnectId(2);

fn asks(client: &Client) -> ConnectId {
    match client.next() {
        Event::LoginNeeded { id, again, .. } => {
            assert!(!again);
            id
        }
        other => panic!("no login asked: {other:?}"),
    }
}

#[test]
fn a_second_window_shares_the_connect_and_takes_over_its_question() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let (first, second) = (Client::new(), Client::new());
    connect(&store, &first, "media");
    assert_eq!(asks(&first), FIRST);
    store
        .connect((OTHER, SECOND), &second.events, &target("media"))
        .unwrap();
    assert_eq!(asks(&second), SECOND, "whoever asked last is asked");
    store.cancel((ME, FIRST));
    store.answer((OTHER, SECOND), &Answer::Login(login("right", false)));
    let result = Ok(opened("media"));
    let id = SECOND;
    assert_eq!(second.next(), Event::Connected { id, result });
    assert!(first.heard.try_recv().is_err());
    assert!(lock(&scripted.disconnected).is_empty());
}

#[test]
fn asking_again_after_giving_up_starts_over() {
    let (entered, waits) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let held = Mutex::new((entered, gate));
    let (store, _) = store(Box::new(move |share, ask| {
        let result = takes_the_right_password(share, ask);
        if result.is_err() {
            let held = lock(&held);
            held.0.send(()).ok();
            held.1.recv_timeout(WAIT).ok();
        }
        result
    }));
    let client = Client::new();
    connect(&store, &client, "media");
    assert_eq!(asks(&client), FIRST);
    store.cancel((ME, FIRST));
    waits.recv_timeout(WAIT).unwrap();
    store
        .connect((ME, SECOND), &client.events, &target("media"))
        .unwrap();
    go.send(()).unwrap();
    assert_eq!(asks(&client), SECOND);
    store.answer((ME, SECOND), &Answer::Login(login("right", false)));
    let result = Ok(opened("media"));
    assert_eq!(client.next(), Event::Connected { id: SECOND, result });
}

#[test]
fn copies_in_a_connected_share_are_counted() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    scripted.report(vec![connected("media")]);
    let into =
        |folder: &str| nova_files_transfer_api::copy(vec!["/a".into(), "/b".into()], folder.into());
    let running = [(JobId(1), into("/net/media")), (JobId(2), into("/home"))];
    let copies = Copies {
        items: 2,
        jobs: vec![JobId(1)],
    };
    assert_eq!(store.copies_in(&target("media"), &running), copies);
    assert_eq!(
        store.copies_in(&target("other"), &running),
        Copies::default()
    );
}

#[test]
fn a_server_disconnects_every_share_on_it_and_counts_their_copies_once() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    let other = Share::new("other", None, "media", None);
    let as_me = Share::new("nas", None, "photos", Some("me"));
    scripted.report(vec![
        connected("media"),
        at(&as_me, folder("photos")),
        at(&other, folder("other")),
    ]);
    client.list();
    let across = nova_files_transfer_api::copy(
        vec!["/net/media/a".into(), "/net/media/b".into()],
        "/net/photos".into(),
    );
    let elsewhere = nova_files_transfer_api::copy(vec!["/a".into()], "/net/other".into());
    let running = [(JobId(1), across), (JobId(2), elsewhere)];
    let copies = Copies {
        items: 2,
        jobs: vec![JobId(1)],
    };
    let server = Target::Server(nas());
    assert_eq!(store.copies_in(&server, &running), copies);

    store.disconnect(&client.events, server).unwrap();
    let mut told: Vec<_> = (0..2)
        .map(|_| match client.next() {
            Event::Disconnected { target, result } => {
                assert_eq!(result, Ok(()));
                target.address()
            }
            other => panic!("not disconnected: {other:?}"),
        })
        .collect();
    told.sort();
    assert_eq!(told, ["smb://me@nas/photos", "smb://nas/media"]);
    let mut asked = lock(&scripted.disconnected).clone();
    asked.sort();
    let mut on_nas = [share("media"), as_me];
    on_nas.sort();
    assert_eq!(asked, on_nas);
}

#[test]
fn a_remembered_login_adds_no_share_to_a_kept_server() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    store.keep(Target::Server(nas()), true);
    assert_eq!(client.list().kept, [Target::Server(nas())]);
    connect(&store, &client, "media");
    asks_again(&client);
    store.answer((ME, FIRST), &Answer::Login(login("right", true)));
    assert_eq!(client.next(), done(Ok(folder("media"))));
}

#[test]
fn the_window_before_is_asked_again_when_the_last_one_gives_up() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let (first, second) = (Client::new(), Client::new());
    connect(&store, &first, "media");
    assert_eq!(asks(&first), FIRST);
    store
        .connect((OTHER, SECOND), &second.events, &target("media"))
        .unwrap();
    assert_eq!(asks(&second), SECOND);
    store.cancel((OTHER, SECOND));
    assert_eq!(asks(&first), FIRST);
    store.answer((ME, FIRST), &Answer::Login(login("right", false)));
    assert_eq!(first.next(), done(Ok(folder("media"))));
}

fn nas() -> Server {
    share("any").on()
}

fn listed(store: &Store) -> nova_files_api::Event {
    let (sender, heard) = mpsc::channel::<nova_files_api::Event>();
    let icons: Arc<dyn nova_files_disk::ports::Icons> = Arc::new(NoIcons);
    let client = nova_files_entries_core::Client::new(Arc::new(sender), None, &icons);
    let shown = (Order::default(), HiddenFiles::Left);
    store.list(&client, (ListingId(1), nas()), shown);
    heard.recv_timeout(WAIT).unwrap()
}

struct NoIcons;

impl nova_files_disk::ports::Icons for NoIcons {
    fn of(&self, _: &std::ffi::OsStr, _: nova_files_api::EntryKind) -> nova_files_api::FileIcon {
        nova_files_api::FileIcon::BuiltIn(nova_files_api::IconKind::Folder)
    }

    fn kind_name(&self, _: &std::ffi::OsStr, _: nova_files_api::EntryKind) -> Option<Arc<str>> {
        None
    }

    fn follow_desktop(&self, _: &[String]) {}
}

#[test]
fn a_server_logs_in_once_then_lists_its_shares_and_opens_them() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    let unread = listed(&store);
    assert!(
        matches!(&unread, nova_files_api::Event::FolderUnreadable { path, .. } if path == Path::new("smb://nas")),
        "a list never asks for a login: {unread:?}"
    );

    let to = Target::Server(nas());
    store.connect((ME, FIRST), &client.events, &to).unwrap();
    assert!(!asks_again(&client));
    store.answer((ME, FIRST), &Answer::Login(login("right", true)));
    let result = Ok(Opened::Shares);
    assert_eq!(
        client.next(),
        Event::Connected { id: FIRST, result },
        "a server isn't kept under Drives"
    );

    let nova_files_api::Event::FolderListed(Listing { path, entries, .. }) = listed(&store) else {
        panic!("no list")
    };
    let names: Vec<_> = entries.iter().map(|entry| entry.name.clone()).collect();
    assert_eq!((path, names), ("smb://nas".into(), vec!["photos".into()]));
    connect(&store, &client, "photos");
    assert_eq!(client.next(), done(Ok(folder("photos"))));
}

#[test]
fn a_login_for_a_list_outlives_another_server_s_shares() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    let to = Target::Server(nas());
    store.connect((ME, FIRST), &client.events, &to).unwrap();
    asks_again(&client);
    store.answer((ME, FIRST), &Answer::Login(login("right", false)));
    client.next();
    store.listen(ME, &client.events).unwrap();
    client.list();
    let other = at(&Share::new("pi", None, "x", None), folder("x"));
    scripted.report(vec![other]);
    scripted.report(Vec::new());
    client.list();
    client.list();
    connect(&store, &client, "photos");
    assert_eq!(client.next(), done(Ok(folder("photos"))));
}

#[test]
fn a_new_key_is_shown_and_trusted_or_given_up() {
    let (store, _) = store(Box::new(|_, ask| {
        let fingerprint = "SHA256:abc".to_owned();
        match ask(Asked::Key { fingerprint }) {
            Answer::Trust => Ok(folder("pi")),
            _ => Err(NetworkFailure::Cancelled),
        }
    }));
    let pi = Server::new(Scheme::Sftp, "pi", None, None).share("");
    let client = Client::new();
    for trusted in [false, true] {
        let to = Target::Share(pi.clone());
        store.connect((ME, FIRST), &client.events, &to).unwrap();
        let fingerprint = "SHA256:abc".to_owned();
        let id = FIRST;
        assert_eq!(client.next(), Event::KeyUnknown { id, fingerprint });
        if trusted {
            store.answer((ME, FIRST), &Answer::Trust);
            let result = Ok(Opened::Share(at(&pi, folder("pi"))));
            assert_eq!(client.next(), Event::Connected { id, result });
        } else {
            store.cancel((ME, FIRST));
        }
    }
}

#[test]
fn only_an_sftp_server_that_ends_by_itself_is_lost() {
    let (store, scripted) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    let pi = Server::new(Scheme::Sftp, "pi", None, None).share("");
    let none: [Share; 0] = [];
    let both = || vec![at(&pi, folder("pi")), connected("media")];
    scripted.report(both());
    assert_eq!(client.list().lost, none);
    scripted.report(Vec::new());
    assert_eq!(client.list().lost, std::slice::from_ref(&pi));
    scripted.report(both());
    assert_eq!(client.list().lost, none);

    let disconnect = || {
        store
            .disconnect(&client.events, Target::Share(pi.clone()))
            .unwrap();
        assert!(matches!(client.next(), Event::Disconnected { .. }));
    };
    disconnect();
    scripted.report(vec![connected("media")]);
    assert_eq!(client.list().lost, none);
    disconnect();
    scripted.report(both());
    assert_eq!(client.list().lost, none);
    scripted.report(Vec::new());
    assert_eq!(client.list().lost, std::slice::from_ref(&pi));
}

#[test]
fn remember_holds_when_a_code_follows_the_password() {
    let (store, _) = store(Box::new(|_, ask| {
        ask(Asked::Login(asked_plainly()));
        let code = LoginAsked {
            question: Some("Code".to_owned()),
            can_remember: false,
            ..asked_plainly()
        };
        ask(Asked::Login(code));
        Ok(folder("pi"))
    }));
    let client = Client::new();
    store.listen(ME, &client.events).unwrap();
    client.list();
    let pi = Server::new(Scheme::Sftp, "pi", None, None).share("");
    let to = Target::Share(pi.clone());
    store.connect((ME, FIRST), &client.events, &to).unwrap();
    asks(&client);
    store.answer((ME, FIRST), &Answer::Login(login("pw", true)));
    asks(&client);
    store.answer((ME, FIRST), &Answer::Login(login("123456", false)));
    assert_eq!(client.list().kept, [Target::Share(pi)]);
}

fn asked_plainly() -> LoginAsked {
    LoginAsked {
        guest: false,
        ..asked()
    }
}

#[test]
fn trust_never_answers_a_login() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    connect(&store, &client, "media");
    asks(&client);
    store.answer((ME, FIRST), &Answer::Trust);
    store.answer((ME, FIRST), &Answer::Login(login("right", false)));
    assert_eq!(client.next(), done(Ok(folder("media"))));
}
