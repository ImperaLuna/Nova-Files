use std::sync::mpsc::Sender;

use nova_files_api::Password;
use nova_files_network_api::AskLogin;
use nova_files_test_folder::TestFolder;

use super::*;

const WAIT: Duration = Duration::from_secs(10);
const ME: ClientId = ClientId(1);
const FIRST: ConnectId = ConnectId(1);

type Script = Box<dyn Fn(&Share, &AskLogin) -> Result<PathBuf, NetworkFailure> + Send + Sync>;
type Seen = Box<dyn Fn(Vec<Connected>) + Send + Sync>;

struct Scripted {
    connects: Script,
    seen: Mutex<Option<Seen>>,
    disconnected: Mutex<Vec<Share>>,
}

struct Handle(Arc<Scripted>);

impl NetworkService for Handle {
    fn follow(&self, seen: Seen) {
        assert!(lock(&self.0.seen).replace(seen).is_none(), "followed twice");
    }

    fn connect(&self, share: &Share, ask: AskLogin) -> Result<PathBuf, NetworkFailure> {
        (self.0.connects)(share, &ask)
    }

    fn disconnect(&self, share: &Share) -> Result<(), NetworkFailure> {
        lock(&self.0.disconnected).push(share.clone());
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

fn connected(name: &str) -> Connected {
    Connected {
        share: share(name),
        folder: folder(name),
    }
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
    }
}

fn takes_the_right_password(share: &Share, ask: &AskLogin) -> Result<PathBuf, NetworkFailure> {
    loop {
        match ask(asked()) {
            LoginAnswer::GiveUp => return Err(NetworkFailure::Cancelled),
            LoginAnswer::Login(login) if login.password.0 == "right" => {
                return Ok(folder(&share.name));
            }
            LoginAnswer::Guest | LoginAnswer::Login(_) => {}
        }
    }
}

fn store(connects: Script) -> (Store, Arc<Scripted>) {
    let store = Store::open(None);
    let scripted = Arc::new(Scripted {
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
    Event::Connected { id: FIRST, result }
}

fn connect(store: &Store, client: &Client, name: &str) {
    store
        .connect((ME, FIRST), &client.events, share(name))
        .unwrap();
}

#[test]
fn a_share_that_lets_guests_in_asks_nothing() {
    let (store, _) = store(Box::new(|share, ask| match ask(asked()) {
        LoginAnswer::Guest => Ok(folder(&share.name)),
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
    store.login((ME, FIRST), login("wrong", false));
    assert!(asks_again(&client));
    store.login((ME, FIRST), login("right", false));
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
    store.login((ME, FIRST), login("right", false));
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
    store.login((ME, FIRST), login("wrong", true));
    asks_again(&client);
    store.login((ME, FIRST), login("right", true));
    assert_eq!(client.list().kept, [share("media")]);
    assert_eq!(client.next(), done(Ok(folder("media"))));
}

#[test]
fn giving_up_ends_the_question_and_whatever_connected_meanwhile_is_let_go() {
    let (store, _) = store(Box::new(takes_the_right_password));
    let client = Client::new();
    connect(&store, &client, "media");
    asks_again(&client);
    store.cancel((ME, FIRST));
    assert_eq!(client.next(), done(Err(NetworkFailure::Cancelled)));

    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let (store, scripted) = self::store(Box::new(move |share, _| {
        lock(&gate).recv_timeout(WAIT).ok();
        Ok(folder(&share.name))
    }));
    connect(&store, &client, "media");
    store.cancel((ME, FIRST));
    go.send(()).unwrap();
    assert_eq!(client.next(), done(Err(NetworkFailure::Cancelled)));
    assert_eq!(*lock(&scripted.disconnected), [share("media")]);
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
    store.keep(share("media"), true);
    store.keep(share("media"), true);
    assert_eq!(client.list().kept, [share("media")]);
    connect(&store, &client, "media");
    assert_eq!(client.next(), done(Err(NetworkFailure::NoService)));
    store.disconnect(&client.events, share("media")).unwrap();
    assert_eq!(
        client.next(),
        Event::Disconnected {
            share: share("media"),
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
        Connected {
            share: share("media"),
            folder: here.path().to_path_buf(),
        },
        connected("gone"),
    ]);
    client.list();
    for (name, answers) in [("media", true), ("gone", false), ("never", false)] {
        store.check(&client.events, share(name)).unwrap();
        let share = share(name);
        assert_eq!(client.next(), Event::Checked { share, answers });
    }
}
