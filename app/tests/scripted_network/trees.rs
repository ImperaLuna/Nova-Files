use super::server::{checked, with_server};
use super::*;
use crate::scripted_parts::rows::picking;
use crate::scripted_tree::folders;
use gpui::App;
use nova_files_network_ui::tree_rows;
use nova_files_shell::SidebarRow;

const PHOTOS: &str = "/net/photos";
const ELSEWHERE: &str = "/net/elsewhere";

#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    Shares,
    Folder(PathBuf),
}

fn shown_rows(view: &MainWindow, cx: &App) -> Vec<SidebarRow> {
    let part = view.part::<NetworkPart>().unwrap();
    tree_rows(part.read(cx), &view.scene(cx), cx)
}

pub fn folder(path: &str) -> Asked {
    Asked::Folder(path.into())
}

impl Net<'_> {
    fn branch_asked(&mut self, line: usize) -> Option<(ListingId, Asked)> {
        self.cx.run_until_parked();
        self.core.hear_others();
        let sent = &mut self.core.others[line].sent;
        if sent.is_empty() {
            return None;
        }
        let command = sent.remove(0);
        if let Some(NetworkCommand::ListShares { id, .. }) = command.get() {
            return Some((*id, Asked::Shares));
        }
        let Some(Command::ListFolder { id, path, .. }) = command.taken_as() else {
            unreachable!("only listings are asked for")
        };
        Some((id, Asked::Folder(path)))
    }

    pub fn branch_listed(&mut self, line: usize, wanted: &Asked, names: &[&str]) {
        let (id, asked) = self.branch_asked(line).unwrap();
        assert_eq!(asked, *wanted);
        let path = match asked {
            Asked::Shares => "smb://nas".into(),
            Asked::Folder(path) => path,
        };
        let listing = Listing {
            id,
            path,
            entries: folders(names),
            folders: None,
        };
        self.answer_branch(line, Event::FolderListed(listing));
    }

    fn branch_refused(&mut self, line: usize) {
        let (id, _) = self.branch_asked(line).unwrap();
        let (path, reason) = (PathBuf::new(), Unreadable::Failed);
        self.answer_branch(line, Event::FolderUnreadable { id, path, reason });
    }

    fn answer_branch(&self, line: usize, event: Event) {
        let events = &self.core.others[line].events;
        events.deliver(event).unwrap();
        self.cx.run_until_parked();
    }

    pub fn marked_in_tree(&self) -> Vec<String> {
        self.view.read_with(self.cx, |view, cx| {
            let rows = shown_rows(view, cx);
            let marked = rows.iter().filter(|row| row.here);
            marked.map(|row| row.name.to_string()).collect()
        })
    }

    fn stays(&self) -> bool {
        self.folder() == Path::new(SHOWN)
    }

    fn with_open_server<'a>(cx: &'a mut TestAppContext, connected: &[&str]) -> Net<'a> {
        let mut net = Net::open(cx, with_server(connected, &[]));
        net.click("network-tree-0-expander");
        net.branch_listed(0, &Asked::Shares, &["C$", "Media", "Photos"]);
        net
    }
}

#[gpui::test]
fn a_server_has_a_tree_while_it_is_connected_or_kept(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &["media"]));
    assert!(!net.drawn("network-tree-0"), "a kept folder isn't a server");
    net.tell(network(&["media", "photos"], &[]));
    assert!(net.drawn("network-tree-0") && !net.drawn("network-tree-1"));
    net.tell(network(&[], &[]));
    assert!(!net.drawn("network-tree-0"));
    net.tell(with_server(&[], &[]));
    assert!(net.drawn("network-tree-0-expander"));
}

#[gpui::test]
fn arrows_open_folders_and_leave_the_page_alone(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    assert!(net.drawn("network-tree-2") && !net.drawn("network-tree-3"));
    net.click("network-tree-1-expander");
    net.branch_listed(0, &folder(MEDIA), &["Films", "Music"]);
    assert!(net.drawn("network-tree-4") && !net.drawn("network-tree-5"));
    assert!(net.stays());

    net.click("network-tree-2");
    net.arrive(FILMS);
    net.click("network-tree-0");
    net.list_arrives();
}

#[gpui::test]
fn an_arrow_on_a_folder_not_connected_connects_it_first(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.click("network-tree-2-expander");
    let (id, share) = net.connect_sent();
    assert_eq!(share.name, "photos");
    net.ask_login(id, false);
    assert_eq!(net.says().as_deref(), Some("nas: needs a login"));
    let mounted = mounted(share, PHOTOS.into(), "");
    net.connected(id, Opened::Share(mounted));
    assert_eq!(net.branch_asked(0), None, "it isn't in the list yet");
    net.tell(with_server(&["media", "photos"], &[]));
    net.branch_listed(0, &folder(PHOTOS), &["2025"]);
    assert!(net.drawn("network-tree-3") && net.stays());
    assert_eq!(net.says(), None);

    net.tell(with_server(&["media"], &[]));
    assert!(net.drawn("network-tree-2") && !net.drawn("network-tree-3"));
}

#[gpui::test]
fn the_servers_arrow_asks_for_the_login_and_cancel_leaves_it_closed(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&[], &[]));
    for cancelled in [true, false] {
        net.click("network-tree-0-expander");
        net.branch_refused(0);
        let (id, to) = net.target_sent();
        assert_eq!(to, Target::Server(nas()));
        net.ask_login(id, false);
        if cancelled {
            net.click("island-cancel");
            assert_eq!(net.branch_asked(0), None);
        } else {
            net.connected(id, Opened::Shares);
            net.branch_listed(0, &Asked::Shares, &["media"]);
        }
        assert_eq!(net.drawn("network-tree-1"), !cancelled);
        assert!(net.stays() && net.drawn("network-tree-0-expander"));
    }
}

#[gpui::test]
fn a_list_that_fails_after_the_login_says_so_once(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&[], &[]));
    net.click("network-tree-0-expander");
    net.branch_refused(0);
    let (id, _) = net.target_sent();
    net.connected(id, Opened::Shares);
    net.branch_refused(0);
    assert_eq!(net.says().as_deref(), Some("nas: can't be opened"));
    assert_eq!((net.sent(), net.branch_asked(0)), (vec![], None));
}

#[gpui::test]
fn moving_to_a_folder_opens_the_tree_down_to_it(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&["media"], &[]));
    net.view
        .update(net.cx, |view, _| view.open(Path::new(FILMS)));
    net.arrive(FILMS);
    net.branch_listed(0, &Asked::Shares, &["Media", "Photos"]);
    net.branch_listed(0, &folder(MEDIA), &["Films", "Music"]);
    assert!(net.drawn("network-tree-4"));
    assert_eq!(net.marked_in_tree(), ["Films"]);
    net.view.read_with(net.cx, |view, cx| {
        let rows = shown_rows(view, cx);
        assert_eq!(rows[1].name, "Media", "spelled as the server does");
    });
}

#[gpui::test]
fn moving_in_never_asks_for_a_login(cx: &mut TestAppContext) {
    let mut net = Net::in_media(cx);
    net.branch_refused(0);
    assert!(net.drawn("network-tree-1"), "the connected folder is there");
    assert_eq!((net.sent(), net.says()), (vec![], None));
}

#[gpui::test]
fn a_server_that_says_nothing_holds_up_no_other_tree(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    let other = Share::new("other", None, "elsewhere", None);
    let NetworkEvent::Network(list) = with_server(&["media"], &[]) else {
        unreachable!()
    };
    let mut list = (*list).clone();
    list.connected.push(mounted(other, ELSEWHERE.into(), ""));
    net.tell(NetworkEvent::Network(Arc::new(list)));
    net.click("network-tree-1-expander");
    let (_, asked) = net.branch_asked(0).unwrap();
    assert_eq!(asked, folder(MEDIA));

    net.click("network-tree-3-expander");
    net.branch_listed(1, &Asked::Shares, &["elsewhere"]);
    assert!(net.drawn("network-tree-4"));
    net.view.update(net.cx, |view, cx| {
        tree_part(view).update(cx, |tree, cx| tree.toggle(Path::new(SHOWN), cx));
    });
    assert_eq!(net.core.tree_listing().1, Path::new(SHOWN));
}

#[gpui::test]
fn a_folder_that_never_answers_closes_once_its_server_is_gone(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.click("network-tree-1-expander");
    net.branch_asked(0).unwrap();
    net.sent();
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert_eq!(net.sent(), [NetworkCommand::Check(media())]);
    net.tell(checked("media", false));
    net.view.read_with(net.cx, |view, cx| {
        let rows = shown_rows(view, cx);
        let dimmed: Vec<_> = rows.iter().map(|row| row.dimmed).collect();
        assert_eq!(dimmed, [true; 3]);
    });
    net.click("network-tree-1-expander");
    assert_eq!(net.says().as_deref(), Some("nas: stopped answering"));
    assert_eq!(net.branch_asked(0), None);

    net.tell(checked("media", true));
    net.click("network-tree-1-expander");
    net.branch_listed(0, &folder(MEDIA), &["Films"]);
    assert!(net.drawn("network-tree-3"));
}

#[gpui::test]
fn disconnecting_the_server_closes_its_tree(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.right_click("network-tree-0");
    let labels = [
        "Open",
        "Open in new tab",
        "Always show server",
        "Disconnect",
    ];
    assert_eq!(net.menu_labels(), labels);
    net.click("menu-3");
    let (target, anyway) = (Target::Server(nas()), false);
    assert_eq!(net.sent(), [NetworkCommand::Disconnect { target, anyway }]);
    net.tell(with_server(&[], &[]));
    assert!(net.drawn("network-tree-0") && !net.drawn("network-tree-1"));
}

#[gpui::test]
fn the_picker_shows_only_the_folders_that_are_connected(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&["media"], &[]));
    net.view.update_in(net.cx, |view, window, cx| {
        view.open_as(picking(), window, cx);
    });
    net.tell(with_server(&["media"], &[]));
    net.click("network-tree-0");
    assert_eq!(net.branch_asked(0), None, "nothing is asked of the server");
    assert!(net.drawn("network-tree-1") && !net.drawn("network-tree-2"));
    net.click("network-tree-1-expander");
    net.branch_listed(0, &folder(MEDIA), &["Films"]);
    net.click("network-tree-2");
    net.arrive(FILMS);
    net.click("network-tree-1-expander");
    net.tell(checked("media", false));
    for refused in [true, false] {
        net.click("network-tree-1-expander");
        if refused {
            net.branch_refused(0);
        } else {
            net.branch_asked(0).unwrap();
        }
        net.tell(checked("media", false));
        assert!(net.drawn("network-tree-1-expander"));
        assert!(!net.drawn("network-tree-2"));
    }
    net.click("network-tree-1");
    net.arrive(MEDIA);
    net.tell(with_server(&[], &[]));
    assert!(!net.drawn("network-tree-0"));
}

#[gpui::test]
fn a_tree_that_fails_leaves_another_servers_login_alone(cx: &mut TestAppContext) {
    for may_ask in [true, false] {
        let mut net = Net::open(cx, with_server(&[], &[]));
        net.click("network-tree-0-expander");
        if !may_ask {
            net.branch_refused(0);
            let (id, _) = net.target_sent();
            net.connected(id, Opened::Shares);
        }
        net.type_address("smb://pi/x");
        let (id, _) = net.connect_sent();
        net.ask_login(id, false);
        net.branch_refused(0);
        assert_eq!(net.says().as_deref(), Some("pi: needs a login"));
        assert_eq!(net.sent(), []);
    }
}

#[gpui::test]
fn folders_connected_elsewhere_come_and_go_in_an_open_tree(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.tell(with_server(&["media", "secret$"], &[]));
    assert!(net.drawn("network-tree-3") && !net.drawn("network-tree-4"));
    net.tell(with_server(&["media"], &[]));
    assert!(net.drawn("network-tree-2") && !net.drawn("network-tree-3"));

    net.tell(network(&[], &[]));
    net.tell(network(&["media"], &[]));
    net.view
        .update(net.cx, |view, _| view.open(Path::new(MEDIA)));
    net.arrive(MEDIA);
    net.branch_refused(0);
    assert!(net.drawn("network-tree-1") && !net.drawn("network-tree-2"));
    net.tell(network(&["media", "photos"], &[]));
    assert!(net.drawn("network-tree-2"));
}

#[gpui::test]
fn a_listing_that_never_ends_makes_way_for_the_next_one(cx: &mut TestAppContext) {
    for gone in [true, false] {
        let mut net = Net::with_open_server(cx, &["media", "photos"]);
        net.click("network-tree-1-expander");
        net.click("network-tree-2-expander");
        net.branch_asked(0).unwrap();
        assert_eq!(net.branch_asked(0), None, "one at a time");
        net.sent();
        net.cx.executor().advance_clock(PAST_THE_WAIT);
        net.cx.run_until_parked();
        assert_eq!(net.sent(), [NetworkCommand::Check(media())]);
        net.tell(checked("media", !gone));
        if !gone {
            assert_eq!(net.branch_asked(0), None, "it may only be slow");
            net.cx.executor().advance_clock(Duration::from_secs(31));
        }
        net.branch_listed(0, &folder(PHOTOS), &["2025"]);
        assert!(net.drawn("network-tree-1-expander"));
    }
}

#[gpui::test]
fn closing_an_arrow_gives_up_what_it_asked_for(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, with_server(&[], &[]));
    net.click("network-tree-0-expander");
    net.click("network-tree-0-expander");
    net.branch_refused(0);
    assert_eq!((net.sent(), net.says()), (vec![], None));
    net.click("network-tree-0-expander");
    net.branch_listed(0, &Asked::Shares, &["media"]);
    assert!(net.drawn("network-tree-1"));
}

#[gpui::test]
fn reconnect_opens_the_folder_that_was_clicked(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.click("network-tree-1-expander");
    net.branch_listed(0, &folder(MEDIA), &["Films"]);
    net.tell(checked("media", false));
    net.click("network-tree-2");
    net.click("island-reconnect");
    net.tell(checked("media", true));
    net.arrive(FILMS);
}

#[gpui::test]
fn a_folder_that_cant_be_read_loses_its_arrow_unless_the_server_is_gone(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    for gone in [true, false] {
        net.click("network-tree-1-expander");
        net.branch_refused(0);
        assert!(!net.drawn("network-tree-1-expander"));
        net.tell(checked("media", !gone));
        net.tell(checked("media", true));
        assert_eq!(net.drawn("network-tree-1-expander"), gone);
    }
}

#[gpui::test]
fn a_folder_shown_before_its_server_is_known_is_found_later(cx: &mut TestAppContext) {
    let mut net = Net::open(cx, network(&[], &[]));
    net.view
        .update(net.cx, |view, _| view.open(Path::new(MEDIA)));
    net.arrive(MEDIA);
    net.tell(network(&["media"], &[]));
    net.branch_listed(0, &Asked::Shares, &["Media"]);
    assert_eq!(net.marked_in_tree(), ["Media"]);
}

#[gpui::test]
fn a_folder_disconnected_while_it_is_listed_is_checked_no_more(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media", "photos"]);
    net.click("network-tree-2-expander");
    net.branch_refused(0);
    net.click("network-tree-1-expander");
    net.branch_asked(0).unwrap();
    net.tell(checked("media", false));
    assert!(!net.drawn("network-tree-2-expander"), "photos was refused");
    net.tell(checked("media", true));
    net.click("network-tree-1-expander");
    net.branch_asked(0).unwrap();
    net.tell(with_server(&["photos"], &[]));
    net.sent();
    net.cx.executor().advance_clock(PAST_THE_WAIT);
    net.cx.run_until_parked();
    assert_eq!(net.sent(), []);
}

#[gpui::test]
fn moving_into_a_server_that_came_back_opens_the_tree_to_it(cx: &mut TestAppContext) {
    let mut net = Net::with_open_server(cx, &["media"]);
    net.tell(checked("media", false));
    net.view
        .update(net.cx, |view, _| view.open(Path::new(FILMS)));
    net.arrive(FILMS);
    net.branch_listed(0, &folder(MEDIA), &["Films"]);
    assert_eq!(net.marked_in_tree(), ["Films"]);
}
