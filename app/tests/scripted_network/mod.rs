use std::time::Duration;

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent};
use nova_files_api::{Failure, JobId, JobTag, Outcome, Password, Tally};
use nova_files_network_api::{
    Command as NetworkCommand, ConnectId, Connected, Event as NetworkEvent, Login, LoginAsked,
    NetworkFailure, NetworkList, Opened, Server, Share, Target,
};
use nova_files_network_ui::{NetworkPart, SharesPage, place};
use nova_files_transfer_api::copy;

use super::*;

const MEDIA: &str = "/net/media";
const FILMS: &str = "/net/media/Films";
const PAST_THE_WAIT: Duration = Duration::from_millis(1100);

fn nas() -> Server {
    media().on()
}

fn media() -> Share {
    Share::new("nas", None, "media", None)
}

fn network(connected: &[&str], kept: &[&str]) -> NetworkEvent {
    let share = |name: &&str| Share::new("nas", None, name, None);
    NetworkEvent::Network(Arc::new(NetworkList {
        connected: connected
            .iter()
            .map(|name| Connected {
                share: share(name),
                folder: Path::new("/net").join(name),
            })
            .collect(),
        kept: kept.iter().map(share).collect(),
    }))
}

struct Net<'a> {
    view: Entity<MainWindow>,
    cx: &'a mut VisualTestContext,
    core: Core,
}

impl<'a> Net<'a> {
    fn open(cx: &'a mut TestAppContext, list: NetworkEvent) -> Self {
        cx.update(|cx| {
            nova_files_window::bind_window_keys(cx);
            nova_files_window::bind_text_keys(cx);
        });
        let (view, cx, mut core) = window(cx);
        answer_listing(&mut core, ENTRIES);
        let net = Self { view, cx, core };
        net.tell(list);
        net
    }

    fn in_media(cx: &'a mut TestAppContext) -> Self {
        let mut net = Self::open(cx, network(&["media"], &[]));
        net.click("network-0");
        net.arrive(MEDIA);
        net
    }

    fn tell(&self, event: NetworkEvent) {
        self.core.send(event);
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let at = self.cx.debug_bounds(selector).unwrap().center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn right_click(&mut self, selector: &'static str) {
        let position = self.cx.debug_bounds(selector).unwrap().center();
        self.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Right,
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    fn arrive(&mut self, folder: &str) {
        let (id, path) = loop {
            let (id, path) = self.core.next_listing().unwrap();
            if path == Path::new(folder) {
                break (id, path);
            }
        };
        self.core.send(Event::FolderListed(Listing {
            id,
            path,
            entries: Arc::new([Entry {
                id: EntryId(0),
                name: "Films".into(),
                kind: EntryKind::Folder,
            }]),
            folders: None,
        }));
        self.cx.run_until_parked();
        assert_eq!(self.folder(), Path::new(folder));
    }

    fn folder(&self) -> PathBuf {
        self.view
            .read_with(self.cx, |view, _| view.folder().unwrap().to_path_buf())
    }

    fn type_address(&mut self, address: &str) {
        self.cx.simulate_keystrokes("ctrl-l ctrl-a");
        self.cx.simulate_input(address);
        self.cx.simulate_keystrokes("enter");
        self.cx.run_until_parked();
    }

    fn typed(&self) -> Option<String> {
        self.view.read_with(self.cx, |view, cx| {
            view.path_field(cx)
                .map(|field| field.read(cx).text().to_owned())
        })
    }

    fn says(&self) -> Option<String> {
        self.view.read_with(self.cx, |view, cx| {
            let part = view.part::<NetworkPart>().unwrap();
            part.read(cx)
                .says()
                .map(|(name, words)| format!("{name}{words}"))
        })
    }

    fn sent(&mut self) -> Vec<NetworkCommand> {
        self.core.sent()
    }

    fn target_sent(&mut self) -> (ConnectId, Target) {
        let sent = self.sent().into_iter().find_map(|command| match command {
            NetworkCommand::Connect { id, to } => Some((id, to)),
            _ => None,
        });
        sent.unwrap()
    }

    fn connect_sent(&mut self) -> (ConnectId, Share) {
        let (id, to) = self.target_sent();
        let share = match to {
            Target::Share(share) => Some(share),
            Target::Server(_) => None,
        };
        (id, share.unwrap())
    }

    fn ask_login(&self, id: ConnectId, again: bool) {
        self.tell(NetworkEvent::LoginNeeded {
            id,
            asked: LoginAsked {
                name: "me".to_owned(),
                picks_name: true,
                can_remember: true,
                guest: false,
            },
            again,
        });
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }
}

fn login(password: &str, remember: bool) -> Login {
    Login {
        name: "me".to_owned(),
        password: Password(password.to_owned()),
        remember,
    }
}

#[gpui::test]
fn a_typed_address_asks_for_the_login_then_opens_the_folder_inside(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.type_address("smb://nas/media/Films");
    let (id, share) = net.connect_sent();
    assert_eq!(share, media());
    assert_eq!(net.says().as_deref(), Some("nas: connecting"));

    net.ask_login(id, false);
    assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
    assert_eq!(net.typed().as_deref(), Some("smb://nas/media/Films"));
    net.cx.simulate_keystrokes("enter");
    assert_eq!(net.sent(), [], "an empty password is not sent");
    net.cx.simulate_input("wrong");
    net.cx.simulate_keystrokes("enter");
    let login_sent = |login| [NetworkCommand::Login { id, login }];
    assert_eq!(net.sent(), login_sent(login("wrong", false)));
    assert_eq!(net.says().as_deref(), Some("nas: connecting"));

    net.ask_login(id, true);
    assert_eq!(net.says().as_deref(), Some("nas: wrong name or password"));
    net.click("login-remember");
    net.cx.simulate_input("right");
    net.click("island-connect");
    assert_eq!(net.sent(), login_sent(login("right", true)));

    net.core.send(network(&["media"], &["media"]));
    net.tell(NetworkEvent::Connected {
        id,
        result: Ok(Opened::Folder(PathBuf::from(MEDIA))),
    });
    net.arrive(FILMS);
    assert_eq!((net.typed(), net.says()), (None, None));
    assert!(net.drawn("network-0-here") && !net.drawn("drive-0-here"));
}

#[gpui::test]
fn the_path_starts_at_the_server_and_stops_there(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    let crumb = |net: &mut Net<'_>, at| net.drawn(at);
    assert!(crumb(&mut net, "crumb-1") && !crumb(&mut net, "crumb-2"));
    net.view.read_with(net.cx, |view, _| {
        assert_eq!(view.parent(), Some(place(nas())));
    });
    net.view
        .update(net.cx, |view, _| view.open(Path::new(FILMS)));
    net.arrive(FILMS);
    assert!(crumb(&mut net, "crumb-2"));
    net.cx.simulate_keystrokes("ctrl-l");
    assert_eq!(net.typed().as_deref(), Some("smb://nas/media/Films"));
}

#[gpui::test]
fn cancel_and_escape_give_up_and_bring_the_address_back(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.type_address("smb://nas/media");
    let (id, _) = net.connect_sent();
    net.ask_login(id, false);
    net.cx.simulate_keystrokes("escape");
    net.cx.run_until_parked();
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    assert_eq!(net.says(), None);
    assert_eq!(net.typed().as_deref(), Some("smb://nas/media"));
    net.cx.simulate_input("smb://pi/x");
    assert_eq!(
        net.typed().as_deref(),
        Some("smb://pi/x"),
        "it was selected"
    );

    net.cx.simulate_keystrokes("enter");
    let (id, _) = net.connect_sent();
    net.cx.simulate_keystrokes("escape");
    net.cx.run_until_parked();
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    assert_eq!(net.typed(), None);
}

#[gpui::test]
fn what_goes_wrong_says_why_and_keeps_the_address(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    for (failure, says) in [
        (NetworkFailure::Unreachable, "nas: can't be reached"),
        (NetworkFailure::NoShare, "nas: no share named media"),
        (NetworkFailure::NoService, "nas: network folders need GVfs"),
        (
            NetworkFailure::Failed("odd".to_owned()),
            "nas: can't be opened",
        ),
    ] {
        net.type_address("smb://nas/media");
        let (id, _) = net.connect_sent();
        let result = Err(failure);
        net.tell(NetworkEvent::Connected { id, result });
        assert_eq!(net.says().as_deref(), Some(says));
        assert_eq!(net.typed().as_deref(), Some("smb://nas/media"), "{says}");
    }
    net.click("island-retry");
    assert_eq!(net.connect_sent().1, media());
    net.click("island-cancel");
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn an_answer_to_a_connect_given_up_is_ignored(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.type_address("smb://nas/media");
    let (id, _) = net.connect_sent();
    net.view.update(net.cx, |view, cx| {
        view.open(Path::new(OTHER));
        cx.notify();
    });
    net.cx.run_until_parked();
    assert_eq!(net.says(), None);
    net.arrive(OTHER);
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    net.tell(NetworkEvent::Connected {
        id,
        result: Ok(Opened::Folder(PathBuf::from(MEDIA))),
    });
    assert!(net.core.next_listing().is_none());
}

#[gpui::test]
fn a_kept_folder_shows_unconnected_and_one_click_opens_it(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &["media", "photos"]));
    assert!(net.drawn("network-1") && !net.drawn("network-0-button"));
    net.click("network-0");
    let (id, share) = net.connect_sent();
    assert_eq!(share, media());
    net.core.send(network(&["media"], &["media", "photos"]));
    net.tell(NetworkEvent::Connected {
        id,
        result: Ok(Opened::Folder(PathBuf::from(MEDIA))),
    });
    net.arrive(MEDIA);
    assert!(net.drawn("network-0-button") && !net.drawn("network-1-button"));

    net.click("network-0-button");
    assert_eq!(net.sent(), [disconnect(false)]);
    net.tell(network(&[], &["media", "photos"]));
    net.arrive(SHOWN);
    assert!(net.drawn("network-0"));
}

#[gpui::test]
fn the_menu_keeps_a_folder_and_lets_it_go(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&["media"], &[]));
    for (kept, keep) in [(vec![], true), (vec!["media"], false)] {
        net.tell(network(&["media"], &kept));
        net.right_click("network-0");
        net.click("menu-2");
        let share = media();
        assert_eq!(net.sent(), [NetworkCommand::Keep { share, keep }]);
    }
}

fn disconnect(anyway: bool) -> NetworkCommand {
    let share = media();
    NetworkCommand::Disconnect { share, anyway }
}

#[gpui::test]
fn a_disconnect_asks_only_while_a_copy_runs(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    let copying = || NetworkEvent::Disconnected {
        share: media(),
        result: Err(NetworkFailure::Copying { items: 2 }),
    };
    net.click("network-0-button");
    assert_eq!(net.sent(), [disconnect(false)]);
    net.tell(copying());
    assert_eq!(net.says().as_deref(), Some("media: still copying 2 items"));
    net.click("island-cancel");
    assert_eq!((net.says(), net.sent()), (None, vec![]));

    net.tell(copying());
    net.click("island-disconnect");
    assert_eq!(net.sent(), [disconnect(true)]);
}

#[gpui::test]
fn a_copy_the_server_broke_off_is_said_with_it(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    let job = JobId(7);
    net.core.send(Event::JobStarted {
        tag: JobTag(1),
        job,
        operation: copy(vec!["/a".into()], FILMS.into()),
    });
    net.core.send(Event::JobFinished {
        job,
        outcome: Outcome::Failed {
            path: "/a".into(),
            reason: Failure::Other,
        },
        changed: Vec::new(),
        tally: Tally::default(),
    });
    net.cx.run_until_parked();
    assert_eq!(net.sent(), [NetworkCommand::Check(media())]);
    net.tell(NetworkEvent::Checked {
        share: media(),
        answers: false,
    });
    assert_eq!(
        net.says().as_deref(),
        Some("nas: stopped answering, the copy didn't finish")
    );
}

#[gpui::test]
fn the_start_page_shows_the_login_and_clicking_twice_connects_once(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &["media"]));
    net.click("place-start");
    assert!(net.view.read_with(net.cx, |view, _| view.is_on_start()));
    net.click("network-0");
    let (id, _) = net.connect_sent();
    net.click("network-0");
    assert_eq!(net.sent(), []);
    net.ask_login(id, false);
    assert!(net.drawn("login-password") && net.drawn("island-cancel"));
    net.cx.simulate_input("right");
    net.cx.simulate_keystrokes("enter");
    let login = login("right", false);
    assert_eq!(net.sent(), [NetworkCommand::Login { id, login }]);
}

#[gpui::test]
fn going_to_start_gives_up_connecting(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.type_address("smb://nas/media");
    let (id, _) = net.connect_sent();
    net.click("place-start");
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    assert_eq!((net.typed(), net.says()), (None, None));
}

#[gpui::test]
fn a_new_tab_on_a_slow_folder_falls_back_to_start(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.view.update(net.cx, |view, cx| {
        view.open_in_new_tab(FILMS.into(), cx);
    });
    net.cx.run_until_parked();
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    net.click("island-cancel");
    assert!(net.view.read_with(net.cx, |view, _| view.is_on_start()));
}

#[gpui::test]
fn a_slow_folder_says_so_after_a_second_and_can_be_left(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.cx.simulate_keystrokes("down enter");
    net.cx.run_until_parked();
    assert_eq!(net.says(), None);
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert_eq!(net.says().as_deref(), Some("nas: waiting for an answer"));
    let (late, path) = net.core.next_listing().unwrap();
    net.click("island-cancel");
    assert_eq!(net.says(), None);
    net.view
        .read_with(net.cx, |view, _| assert!(!view.waiting()));
    net.core.send(Event::FolderListed(Listing {
        id: late,
        path,
        entries: Arc::new([]),
        folders: None,
    }));
    net.cx.run_until_parked();
    assert_eq!(net.folder(), Path::new(MEDIA));
    let read_again = net.core.next_listing().map(|(_, path)| path);
    assert_eq!(read_again.as_deref(), Some(Path::new(MEDIA)));
}

#[gpui::test]
fn a_server_that_stops_answering_is_offline_until_it_answers_again(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.cx.simulate_keystrokes("down enter");
    net.cx.run_until_parked();
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert!(net.sent().contains(&NetworkCommand::Check(media())));
    let checked = |answers| NetworkEvent::Checked {
        share: media(),
        answers,
    };
    net.tell(checked(false));
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.view.read_with(net.cx, |view, cx| {
        assert!(view.dims(0, cx) && !view.waiting());
    });
    net.click("island-reconnect");
    assert_eq!(net.sent(), [NetworkCommand::Check(media())]);
    assert_eq!(net.says().as_deref(), Some("nas: connecting"));
    net.tell(checked(false));
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.click("island-reconnect");
    net.tell(checked(true));
    net.arrive(FILMS);
    assert_eq!(net.says(), None);
    net.view
        .read_with(net.cx, |view, cx| assert!(!view.dims(0, cx)));
}

#[gpui::test]
fn a_share_disconnected_elsewhere_sends_the_window_home(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.tell(network(&[], &[]));
    net.arrive(SHOWN);
    assert!(!net.drawn("network-0"));
}

#[gpui::test]
fn disconnecting_another_share_leaves_the_login_up(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&["photos"], &["media"]));
    net.click("network-0");
    let (id, _) = net.connect_sent();
    net.ask_login(id, false);
    net.click("network-1-button");
    let sent = net.sent();
    assert!(matches!(sent[..], [NetworkCommand::Disconnect { .. }]));
    assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
}

#[gpui::test]
fn whatever_takes_the_login_away_gives_it_up(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    for address in ["smb://nas", "smb://nas:port/x", "smb://pi/x"] {
        net.type_address("smb://nas/media");
        let (id, _) = net.connect_sent();
        net.ask_login(id, false);
        net.type_address(address);
        let sent = net.sent();
        assert_eq!(sent.first(), Some(&NetworkCommand::Cancel(id)), "{address}");
    }
}

fn back_in_the_slow_tab(cx: &mut TestAppContext) -> Net<'_> {
    let net = Net::in_media(cx);
    net.view.update(net.cx, |view, cx| {
        view.new_tab(&nova_files_shell::Location::start(), cx);
    });
    net.cx.run_until_parked();
    net.view.update(net.cx, |view, cx| view.switch_tab(0, cx));
    net.cx.run_until_parked();
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert_eq!(net.says().as_deref(), Some("nas: waiting for an answer"));
    net
}

#[gpui::test]
fn a_tab_gone_back_to_keeps_its_files_when_the_wait_is_cancelled(cx: &mut TestAppContext) {
    let mut net = back_in_the_slow_tab(cx);
    net.click("island-cancel");
    assert_eq!(net.folder(), Path::new(MEDIA));
}

#[gpui::test]
fn a_tab_gone_back_to_keeps_its_files_when_the_server_is_gone(cx: &mut TestAppContext) {
    let net = back_in_the_slow_tab(cx);
    net.tell(NetworkEvent::Checked {
        share: media(),
        answers: false,
    });
    assert_eq!(net.folder(), Path::new(MEDIA));
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
}

impl Net<'_> {
    fn list_asked(&mut self) -> ListingId {
        let asked = self.sent().into_iter().find_map(|command| match command {
            NetworkCommand::ListShares { id, server, .. } => Some((id, server)),
            _ => None,
        });
        let (id, server) = asked.unwrap();
        assert_eq!(server, nas());
        id
    }

    fn list_arrives(&mut self) {
        let id = self.list_asked();
        let entries = (0..).zip(["C$", "media", "photos"]);
        let entries = entries.map(|(id, name)| Entry {
            id: EntryId(id),
            name: name.into(),
            kind: EntryKind::Folder,
        });
        self.core.send(Event::FolderListed(Listing {
            id,
            path: "smb://nas".into(),
            entries: entries.collect(),
            folders: None,
        }));
        self.cx.run_until_parked();
        assert!(self.on_list());
    }

    fn list_fails(&mut self) {
        let id = self.list_asked();
        self.tell_unread(id);
    }

    fn tell_unread(&self, id: ListingId) {
        self.core.send(Event::FolderUnreadable {
            id,
            path: "smb://nas".into(),
            reason: Unreadable::Failed,
        });
        self.cx.run_until_parked();
    }

    fn on_list(&self) -> bool {
        self.view.read_with(self.cx, |view, cx| {
            let scene = view.scene(cx);
            scene.on_page::<SharesPage>().is_some()
        })
    }

    fn connected(&self, id: ConnectId, opened: Opened) {
        let result = Ok(opened);
        self.tell(NetworkEvent::Connected { id, result });
    }

    fn at_the_list(cx: &mut TestAppContext, list: NetworkEvent) -> Net<'_> {
        let mut net = Net::open(cx, list);
        net.type_address("smb://nas");
        let (id, to) = net.target_sent();
        assert_eq!(to, Target::Server(nas()));
        net.ask_login(id, false);
        assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
        net.connected(id, Opened::Shares);
        net.list_arrives();
        net
    }
}

#[gpui::test]
fn a_server_lists_its_shares_and_each_opens(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&["photos"], &[]));
    assert_eq!((net.typed(), net.says()), (None, None));
    assert!(net.drawn("crumb-0") && !net.drawn("crumb-1"));
    net.view.read_with(net.cx, |view, cx| {
        assert_eq!(view.tab_names(cx), ["nas"]);
        assert!(view.dims(0, cx) && !view.dims(1, cx));
        assert!(!view.folder_rules().allows(nova_files_shell::Allow::Change));
        assert!(!view.folder_rules().allows(nova_files_shell::Allow::TakeOut));
    });
    net.cx.simulate_keystrokes("ctrl-l");
    assert_eq!(net.typed().as_deref(), Some("smb://nas"));
    net.cx.simulate_keystrokes("escape down down enter");
    net.cx.run_until_parked();
    let (id, share) = net.connect_sent();
    assert_eq!(share, media());
    net.core.send(network(&["photos", "media"], &[]));
    net.connected(id, Opened::Folder(MEDIA.into()));
    net.arrive(MEDIA);

    net.click("up");
    net.list_arrives();
    net.cx.simulate_keystrokes("down down down enter");
    net.arrive("/net/photos");
    assert_eq!(net.sent(), [], "one already connected opens at once");
    net.click("crumb-0");
    net.list_arrives();
}

#[gpui::test]
fn a_share_from_the_list_opens_in_a_new_tab(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.view.update(net.cx, |view, cx| {
        view.open_in_new_tab("smb://nas/media".into(), cx);
    });
    net.cx.run_until_parked();
    let (id, _) = net.connect_sent();
    assert_eq!(net.view.read_with(net.cx, |view, _| view.tab_count()), 1);
    net.connected(id, Opened::Folder(MEDIA.into()));
    net.arrive(MEDIA);
    assert_eq!(net.view.read_with(net.cx, |view, _| view.tab_count()), 2);
}

#[gpui::test]
fn a_name_typed_on_the_list_is_a_share_of_that_server(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.type_address("media");
    assert_eq!(net.connect_sent().1, media());
}

#[gpui::test]
fn a_missing_share_offers_the_list(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.type_address("smb://nas/medai");
    let (id, _) = net.connect_sent();
    let result = Err(NetworkFailure::NoShare);
    net.tell(NetworkEvent::Connected { id, result });
    assert_eq!(net.says().as_deref(), Some("nas: no share named medai"));
    net.click("island-retry");
    let (id, to) = net.target_sent();
    assert_eq!(to, Target::Server(nas()));
    net.connected(id, Opened::Shares);
    net.list_arrives();
    assert_eq!((net.typed(), net.says()), (None, None));
}

#[gpui::test]
fn a_list_that_needs_a_login_again_asks_for_it(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.click("up");
    net.list_fails();
    let (id, to) = net.target_sent();
    assert_eq!(to, Target::Server(nas()));
    assert_eq!(net.folder(), Path::new(MEDIA));
    net.ask_login(id, false);
    assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
    net.connected(id, Opened::Shares);
    net.list_fails();
    assert_eq!(net.sent(), [], "it doesn't go round");
    assert_eq!(net.says().as_deref(), Some("nas: can't be opened"));
}

#[gpui::test]
fn a_slow_list_says_so_and_can_be_left(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.click("up");
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert_eq!(net.says().as_deref(), Some("nas: waiting for an answer"));
    net.click("island-cancel");
    assert_eq!((net.says(), net.on_list()), (None, false));
    assert_eq!(net.folder(), Path::new(MEDIA));
}

#[gpui::test]
fn a_list_read_again_takes_its_failure_away(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.cx.simulate_keystrokes("f5");
    net.list_fails();
    let (id, _) = net.target_sent();
    let result = Err(NetworkFailure::Unreachable);
    net.tell(NetworkEvent::Connected { id, result });
    assert_eq!(net.says().as_deref(), Some("nas: can't be reached"));
    net.cx.simulate_keystrokes("f5");
    net.list_arrives();
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn a_share_in_the_list_offers_nothing_that_changes_files(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.right_click("name-1");
    net.view.read_with(net.cx, |view, _| {
        let labels: Vec<_> = view
            .menu()
            .into_iter()
            .flat_map(|menu| &menu.items)
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels, ["Open", "Open in new tab", "Preview"]);
    });
}

#[gpui::test]
fn a_list_that_fails_after_it_was_left_changes_nothing(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.click("up");
    let id = net.list_asked();
    net.click("place-start");
    net.tell_unread(id);
    assert_eq!((net.sent(), net.says()), (vec![], None));
    assert!(net.view.read_with(net.cx, |view, _| view.is_on_start()));
}

#[gpui::test]
fn several_shares_open_one_after_the_other(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&["media"], &[]));
    net.cx.simulate_keystrokes("ctrl-a enter");
    net.cx.run_until_parked();
    let (id, share) = net.connect_sent();
    assert_eq!(share.name, "c$");
    let result = Err(NetworkFailure::Failed("denied".to_owned()));
    net.tell(NetworkEvent::Connected { id, result });
    net.arrive(MEDIA);
    let (id, share) = net.connect_sent();
    assert_eq!(share.name, "photos");
    net.connected(id, Opened::Folder("/net/photos".into()));
    net.arrive("/net/photos");
    assert_eq!(net.view.read_with(net.cx, |view, _| view.tab_count()), 3);
    assert_eq!((net.sent(), net.says()), (vec![], None));
}

#[gpui::test]
fn giving_up_one_of_several_shares_gives_up_the_rest(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.cx.simulate_keystrokes("ctrl-a enter");
    net.cx.run_until_parked();
    let (id, _) = net.connect_sent();
    net.click("island-cancel");
    assert_eq!(net.sent(), [NetworkCommand::Cancel(id)]);
    net.cx.simulate_keystrokes("f5");
    net.list_arrives();
    assert_eq!(net.sent(), []);
}
