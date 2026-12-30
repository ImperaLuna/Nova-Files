use super::*;

pub(super) fn with_server(connected: &[&str], kept: &[&str]) -> NetworkEvent {
    let NetworkEvent::Network(list) = network(connected, kept) else {
        unreachable!()
    };
    let mut list = (*list).clone();
    list.kept.push(Target::Server(nas()));
    NetworkEvent::Network(Arc::new(list))
}

fn disconnect_server(anyway: bool) -> NetworkCommand {
    let target = Target::Server(nas());
    NetworkCommand::Disconnect { target, anyway }
}

pub(super) fn checked(name: &str, answers: bool) -> NetworkEvent {
    let share = nas().share(name);
    NetworkEvent::Checked { share, answers }
}

impl Net<'_> {
    pub(super) fn menu_labels(&self) -> Vec<String> {
        self.view.read_with(self.cx, |view, _| {
            let items = view.menu().into_iter().flat_map(|menu| &menu.items);
            items.map(|item| item.label.to_string()).collect()
        })
    }

    fn at_home(&self) -> bool {
        self.folder() == Path::new(SHOWN)
    }
}

#[gpui::test]
fn a_kept_server_is_one_row_and_a_folder_kept_too_has_its_own(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&["backup", "media", "photos"], &[]));
    assert!(net.drawn("network-2") && !net.drawn("network-3"));
    net.tell(with_server(&["backup", "media", "photos"], &[]));
    assert!(net.drawn("network-0-button") && !net.drawn("network-1"));
    net.tell(with_server(&["backup", "media", "photos"], &["media"]));
    assert!(net.drawn("network-1-button") && !net.drawn("network-2"));

    net.click("network-1");
    net.arrive(MEDIA);
    assert!(net.drawn("network-1-here") && !net.drawn("network-0-here"));
    net.tell(with_server(&["backup", "media", "photos"], &[]));
    assert!(net.drawn("network-0-here"));
}

#[gpui::test]
fn the_menus_keep_the_server_and_let_it_go(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&["media"], &[]));
    let keep_sent = |keep| {
        let target = Target::Server(nas());
        [NetworkCommand::Keep { target, keep }]
    };
    net.right_click("network-0");
    let labels = [
        "Open",
        "Open in new tab",
        "Always show",
        "Always show server",
        "Disconnect",
    ];
    assert_eq!(net.menu_labels(), labels);
    net.click("menu-3");
    assert_eq!(net.sent(), keep_sent(true));

    net.tell(with_server(&["media"], &[]));
    net.right_click("network-0");
    let labels = [
        "Open",
        "Open in new tab",
        "Always show server",
        "Disconnect",
    ];
    assert_eq!(net.menu_labels(), labels);
    net.click("menu-2");
    assert_eq!(net.sent(), keep_sent(false));
}

#[gpui::test]
fn a_server_with_nothing_connected_opens_its_list_and_asks_for_the_login(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&[], &[]));
    assert!(net.drawn("network-0") && !net.drawn("network-0-button"));
    net.click("network-0");
    net.list_fails();
    let (id, to) = net.target_sent();
    assert_eq!(to, Target::Server(nas()));
    net.ask_login(id, false);
    assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
    net.connected(id, Opened::Shares);
    net.list_arrives();
    assert!(net.drawn("network-0-here"));
}

#[gpui::test]
fn disconnecting_the_server_goes_home_from_a_folder_and_from_its_list(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &[]));
    for on_list in [false, true] {
        net.tell(with_server(&["media", "photos"], &[]));
        net.click("network-0");
        net.list_arrives();
        if !on_list {
            net.cx.simulate_keystrokes("down down enter");
            net.arrive(MEDIA);
        }
        net.click("network-0-button");
        assert_eq!(net.sent(), [disconnect_server(false)]);
        net.tell(with_server(&["photos"], &[]));
        if on_list {
            assert!(net.on_list(), "a folder is still connected");
        }
        net.tell(with_server(&[], &[]));
        net.arrive(SHOWN);
        assert!(net.at_home() && net.drawn("network-0"));
        assert!(!net.drawn("network-0-button"));
    }
}

#[gpui::test]
fn the_last_folder_disconnected_by_itself_leaves_the_list_up(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media"], &["media"]));
    net.click("network-0");
    net.list_arrives();
    net.click("network-1-button");
    net.tell(with_server(&[], &["media"]));
    assert!(net.on_list());
}

#[gpui::test]
fn a_copy_holds_the_whole_server_until_disconnected_anyway(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &[]));
    net.click("network-0-button");
    assert_eq!(net.sent(), [disconnect_server(false)]);
    net.tell(NetworkEvent::Disconnected {
        target: Target::Server(nas()),
        result: Err(NetworkFailure::Copying { items: 3 }),
    });
    assert_eq!(net.says().as_deref(), Some("nas: still copying 3 items"));
    net.click("island-disconnect");
    assert_eq!(net.sent(), [disconnect_server(true)]);
}

#[gpui::test]
fn a_gone_server_reconnects_to_its_list_or_disconnects_whole(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &[]));
    let photos = nas().share("photos");
    net.tell(checked("media", false));
    assert_eq!(net.sent(), [NetworkCommand::Check(photos.clone())]);
    net.tell(checked("photos", false));
    assert_eq!(net.sent(), []);
    net.click("network-0");
    assert_eq!(net.sent(), []);
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.click("island-reconnect");
    let both = [media(), photos.clone()].map(NetworkCommand::Check);
    assert_eq!(net.sent(), both);
    net.tell(checked("media", true));
    let sent = net.sent();
    assert!(sent.contains(&NetworkCommand::Check(photos)));
    let lists = |command: &NetworkCommand| matches!(command, NetworkCommand::ListShares { .. });
    assert!(sent.iter().any(lists));

    net.tell(checked("media", false));
    net.click("network-0");
    net.click("island-disconnect");
    assert_eq!(net.sent(), [disconnect_server(false)], "a copy still asks");
}

#[gpui::test]
fn one_folder_gone_leaves_the_rest_of_the_server_open(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &["media"]));
    net.tell(checked("media", false));
    net.sent();
    net.tell(checked("photos", true));
    net.click("network-0");
    net.list_arrives();
    assert_eq!(net.says(), None);
    assert_eq!(net.sent(), [NetworkCommand::Check(media())]);

    net.click("network-1");
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.click("island-disconnect");
    let target = Target::Share(media());
    let anyway = true;
    assert_eq!(net.sent(), [NetworkCommand::Disconnect { target, anyway }]);
}

#[gpui::test]
fn disconnecting_the_server_takes_its_own_login_away(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media"], &[]));
    net.click("network-0");
    net.list_fails();
    let (id, _) = net.target_sent();
    net.ask_login(id, false);
    net.click("network-0-button");
    let sent = net.sent();
    assert_eq!(sent, [NetworkCommand::Cancel(id), disconnect_server(false)]);
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn any_folder_that_answers_brings_the_server_back(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &[]));
    net.tell(checked("media", false));
    net.tell(checked("photos", false));
    net.click("network-0");
    net.click("island-reconnect");
    net.sent();
    net.tell(checked("media", false));
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.click("island-reconnect");
    net.sent();
    net.tell(checked("photos", true));
    net.list_arrives();
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn the_list_takes_away_what_was_said_about_a_folder_on_it(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media", "photos"], &[]));
    net.view
        .update(net.cx, |view, _| view.open(Path::new("/net/photos")));
    net.arrive("/net/photos");
    net.tell(checked("photos", false));
    net.tell(checked("media", false));
    net.click("network-0");
    net.click("island-reconnect");
    net.sent();
    net.tell(checked("media", true));
    net.tell(checked("photos", false));
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    net.list_arrives();
    assert_eq!(net.says(), None);
    net.tell(checked("photos", false));
    assert_eq!(net.says(), None);
}

#[gpui::test]
fn disconnecting_the_server_drops_the_folders_still_to_open(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["other"], &[]));
    net.click("network-0");
    net.list_arrives();
    net.cx.simulate_keystrokes("ctrl-a enter");
    net.cx.run_until_parked();
    let (id, _) = net.connect_sent();
    net.click("network-0-button");
    let sent = net.sent();
    assert_eq!(sent, [NetworkCommand::Cancel(id), disconnect_server(false)]);
    net.tell(with_server(&[], &[]));
    net.arrive(SHOWN);
    assert_eq!(net.sent(), []);
}
