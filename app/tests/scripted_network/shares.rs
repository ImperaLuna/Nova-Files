use nova_files_network_ui::SharesPage;

use super::*;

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

#[gpui::test]
fn opening_something_else_drops_the_shares_still_to_open(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    net.cx.simulate_keystrokes("ctrl-a enter");
    net.cx.run_until_parked();
    net.connect_sent();
    net.type_address("smb://pi/x");
    let (id, _) = net.connect_sent();
    net.connected(id, Opened::Folder("/net/x".into()));
    net.arrive("/net/x");
    assert_eq!(net.sent(), []);
    assert_eq!(net.view.read_with(net.cx, |view, _| view.tab_count()), 1);
}

#[gpui::test]
fn a_new_tab_still_opens_after_another_share_took_its_place(cx: &mut TestAppContext) {
    let mut net = Net::at_the_list(cx, network(&[], &[]));
    let in_new_tab = |net: &mut Net<'_>| {
        net.view.update(net.cx, |view, cx| {
            view.open_in_new_tab("smb://nas/media".into(), cx);
        });
        net.cx.run_until_parked();
        assert_eq!(net.connect_sent().1, media());
    };
    in_new_tab(&mut net);
    net.cx.simulate_keystrokes("down down down enter");
    net.cx.run_until_parked();
    let (id, share) = net.connect_sent();
    assert_eq!(share.name, "photos");
    let result = Err(NetworkFailure::Unreachable);
    net.tell(NetworkEvent::Connected { id, result });
    in_new_tab(&mut net);
}
