use super::trees::folder;
use super::*;

const ROOT: &str = "/net/pi";
const HOME: &str = "/net/pi/home/me";
const PRINT: &str = "SHA256:q7Vd0nYk3sXhE2mRzT9uLwJ5cBfA8gPo1iKeN4vQbZs";

fn pi() -> Share {
    Server::new(Scheme::Sftp, "pi", None, None).share("")
}

fn at_home() -> Connected {
    mounted(pi(), ROOT.into(), "home/me")
}

fn listed() -> NetworkEvent {
    NetworkEvent::Network(Arc::new(NetworkList {
        connected: vec![at_home()],
        kept: Vec::new(),
        lost: Vec::new(),
    }))
}

impl Net<'_> {
    fn dial(&mut self, address: &str) -> ConnectId {
        self.type_address(address);
        let (id, share) = self.connect_sent();
        assert_eq!(share, pi());
        id
    }

    fn question(&self, id: ConnectId, words: &str, again: bool) {
        self.tell(NetworkEvent::LoginNeeded {
            id,
            asked: LoginAsked {
                name: String::new(),
                picks_name: false,
                can_remember: false,
                guest: false,
                question: Some(words.to_owned()),
            },
            again,
        });
    }
}

#[gpui::test]
fn a_new_server_shows_its_key_asks_its_question_and_opens_home(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    let id = net.dial("sftp://pi");
    let fingerprint = PRINT.to_owned();
    net.tell(NetworkEvent::KeyUnknown { id, fingerprint });
    assert_eq!(net.says().as_deref(), Some("pi: first connection"));
    net.click("island-trust");
    assert_eq!(net.sent(), [NetworkCommand::Trust(id)]);
    assert_eq!(net.says().as_deref(), Some("pi: connecting"));

    let code = "Enter verification code for me on pi";
    net.question(id, code, false);
    assert_eq!(net.says().as_deref(), Some(code));
    assert!(!net.drawn("login-name") && !net.drawn("login-remember"));
    net.cx.simulate_input("123456");
    net.cx.simulate_keystrokes("enter");
    let sent = net.sent();
    assert!(
        matches!(&sent[..], [NetworkCommand::Login { login, .. }] if login.password.0 == "123456"),
        "{sent:?}"
    );
    net.question(id, code, true);
    assert_eq!(net.says(), Some(format!("Wrong: {code}")));

    net.core.send(listed());
    net.connected(id, Opened::Share(at_home()));
    net.arrive(HOME);
    assert!(net.drawn("crumb-2") && !net.drawn("crumb-3"));
    assert!(net.drawn("network-0-here"));
    net.cx.simulate_keystrokes("ctrl-l");
    assert_eq!(net.typed().as_deref(), Some("sftp://pi/home/me"));
}

#[gpui::test]
fn a_key_not_trusted_brings_the_address_back(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    let id = net.dial("sftp://pi/srv");
    let fingerprint = PRINT.to_owned();
    net.tell(NetworkEvent::KeyUnknown { id, fingerprint });
    net.click("island-cancel");
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    assert_eq!(net.typed().as_deref(), Some("sftp://pi/srv"));
}

#[gpui::test]
fn the_path_starts_at_the_server_and_its_row_opens_home(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, listed());
    let id = net.dial("sftp://pi/srv");
    net.connected(id, Opened::Share(at_home()));
    net.arrive("/net/pi/srv");
    net.click("up");
    net.arrive(ROOT);
    assert!(net.drawn("crumb-0") && !net.drawn("crumb-1"));
    net.view
        .read_with(net.cx, |view, _| assert_eq!(view.parent(), None));
    net.click("network-0");
    net.arrive(HOME);
}

#[gpui::test]
fn a_changed_key_offers_nothing_and_a_refused_login_a_retry(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    for (failure, says, retries) in [
        (NetworkFailure::KeyChanged, "pi: its key has changed", false),
        (NetworkFailure::Refused, "pi: didn't accept the login", true),
    ] {
        let id = net.dial("sftp://pi");
        let result = Err(failure);
        net.tell(NetworkEvent::Connected { id, result });
        assert_eq!(net.says().as_deref(), Some(says));
        assert_eq!(net.drawn("island-retry"), retries);
    }
}

#[gpui::test]
fn a_server_that_goes_away_is_said_and_reconnect_opens_the_same_folder(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, listed());
    let id = net.dial("sftp://pi/srv");
    net.connected(id, Opened::Share(at_home()));
    net.arrive("/net/pi/srv");
    net.tell(NetworkEvent::Network(Arc::new(NetworkList {
        connected: Vec::new(),
        kept: Vec::new(),
        lost: vec![pi()],
    })));
    net.arrive(SHOWN);
    assert_eq!(net.says().as_deref(), Some("pi: stopped answering"));
    net.click("island-retry");
    let (id, share) = net.connect_sent();
    assert_eq!(share, pi());
    net.core.send(listed());
    net.connected(id, Opened::Share(at_home()));
    net.arrive("/net/pi/srv");
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn a_login_asked_after_the_key_takes_its_place(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    let id = net.dial("sftp://pi");
    let fingerprint = PRINT.to_owned();
    net.tell(NetworkEvent::KeyUnknown { id, fingerprint });
    net.ask_login(id, false);
    assert_eq!(net.says().as_deref(), Some("pi: needs a login"));
    assert!(net.drawn("login-password") && !net.drawn("island-trust"));
}

#[gpui::test]
fn its_tree_starts_at_the_root_and_opens_down_to_home(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, listed());
    net.click("network-0");
    net.arrive(HOME);
    net.branch_listed(0, &folder(ROOT), &["etc", "home"]);
    net.branch_listed(0, &folder("/net/pi/home"), &["me", "you"]);
    assert_eq!(net.marked_in_tree(), ["me"]);
    net.click("network-tree-0");
    net.arrive(ROOT);
    assert_eq!(net.marked_in_tree(), ["pi"]);

    net.right_click("network-tree-0");
    let labels = ["Open", "Open in new tab", "Always show", "Disconnect"];
    assert_eq!(net.menu_labels(), labels);
}

#[gpui::test]
fn a_kept_servers_arrow_connects_it_and_stays_on_the_page(cx: &mut TestAppContext) {
    let kept = |connected| {
        NetworkEvent::Network(Arc::new(NetworkList {
            connected,
            kept: vec![Target::Share(pi())],
            lost: Vec::new(),
        }))
    };
    let mut net = Net::open(cx, kept(vec![]));
    net.click("network-tree-0-expander");
    let (id, share) = net.connect_sent();
    assert_eq!(share, pi());
    net.tell(kept(vec![at_home()]));
    net.connected(id, Opened::Share(at_home()));
    net.branch_listed(0, &folder(ROOT), &["etc", "home"]);
    assert!(net.drawn("network-tree-2"));
    assert_eq!(net.folder(), Path::new(SHOWN));
}
