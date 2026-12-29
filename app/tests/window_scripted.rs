#![expect(clippy::unwrap_used, reason = "test setup should fail loudly")]

mod scripted_drives;
mod scripted_follow;
mod scripted_icons;
mod scripted_jobs;
mod scripted_network;
mod scripted_parts;
mod scripted_play;
mod scripted_properties;
mod scripted_search;
mod scripted_select;
mod scripted_tree;
mod scripted_views;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use gpui::{Entity, Point, TestAppContext, VisualTestContext, point, px};
use nova_files_api::{
    ClientId, Command, CoreMessage, Details, Entry, EntryId, EntryKind, Event, EventSink, Fit,
    HiddenFiles, Listing, ListingId, Message, Mode, Order, Palette, SortKey, Theme, ThumbnailSize,
    Unreadable,
};
use nova_files_look_api as look_api;
use nova_files_places_api::{self as places_api, Bookmark, Place, PlaceKind};
use nova_files_places_ui::{PlacesPart, TreePart};
use nova_files_preview_ui::{PreviewPart, Previewed};
use nova_files_settings_api::{
    self as settings_api, Appearance, SettingChange, Settings, Thumbnails,
};
use nova_files_thumbnails_api::Event as ThumbnailsEvent;
use nova_files_thumbnails_ui::ThumbnailsPart;
use nova_files_window::{Colors, MainWindow};

const SHOWN: &str = "/shown";
const MISSING: &str = "/shown/missing";
const OTHER: &str = "/other";
const ENTRIES: u32 = 3;
const MANY: u32 = 500;

struct Core {
    messages: Receiver<CoreMessage>,
    events: Option<Box<dyn EventSink>>,
    window: Option<ClientId>,
    tree: Option<(ClientId, Box<dyn EventSink>)>,
    tree_listings: Vec<(ListingId, PathBuf)>,
}

impl Core {
    fn try_recv(&mut self) -> Option<CoreMessage> {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                CoreMessage::Connected { client, events } if self.window.is_none() => {
                    self.window = Some(client);
                    self.events = Some(events);
                }
                CoreMessage::Connected { client, events } => self.tree = Some((client, events)),
                CoreMessage::Command { client, command } if Some(client) != self.window => {
                    if let Some(Command::ListFolder { id, path, .. }) = command.get::<Command>() {
                        self.tree_listings.push((*id, path.clone()));
                    }
                }
                CoreMessage::Disconnected { client } if Some(client) != self.window => {}
                message => return Some(message),
            }
        }
        None
    }

    fn next_listing(&mut self) -> Option<(ListingId, PathBuf)> {
        while let Some(message) = self.try_recv() {
            if let Some(Command::ListFolder { id, path, .. }) = message.into_command::<Command>() {
                return Some((id, path));
            }
        }
        None
    }

    fn thumbnail_requests(&mut self) -> Vec<(u32, u32)> {
        let mut requests = Vec::new();
        while let Some(message) = self.try_recv() {
            if let Some(Command::Rows { first, count, .. }) = message.into_command::<Command>() {
                requests.push((first.0, count));
            }
        }
        requests
    }

    fn commands(&mut self) -> Vec<Command> {
        self.sent()
    }

    fn sent<M: Message>(&mut self) -> Vec<M> {
        let mut sent = Vec::new();
        while let Some(message) = self.try_recv() {
            if let Some(command) = message.into_command::<M>() {
                sent.push(command);
            }
        }
        sent
    }

    fn send<M: Message>(&self, message: M) {
        self.events.as_ref().unwrap().deliver(message).unwrap();
    }

    fn refuse(&self, id: ListingId, path: &Path) {
        self.send(Event::FolderUnreadable {
            id,
            path: path.to_owned(),
            reason: Unreadable::Missing,
        });
    }
}

fn window(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Core) {
    cx.update(|cx| cx.set_global(nova_files::parts()));
    window_with_parts(cx)
}

fn window_with_parts(
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext, Core) {
    let (connector, messages) = nova_files_api::channel();
    let (view, cx) = cx.add_window_view(|_, cx| {
        MainWindow::with_home(&connector, Path::new(SHOWN), PathBuf::from(SHOWN), cx)
    });
    let core = Core {
        messages,
        events: None,
        window: None,
        tree: None,
        tree_listings: Vec::new(),
    };
    (view, cx, core)
}

fn answer_listing(core: &mut Core, count: u32) -> ListingId {
    let (id, path) = core.next_listing().unwrap();
    let entries: Arc<[Entry]> = (0..count)
        .map(|index| Entry {
            id: EntryId(index),
            name: format!("{index}").into(),
            kind: EntryKind::File,
        })
        .collect();
    core.send(Event::FolderListed(Listing {
        id,
        path,
        entries,
        folders: None,
    }));
    id
}

const fn sized(size: u64) -> Details {
    Details {
        size: Some(size),
        modified: None,
    }
}

fn shown_with_details(
    cx: &mut TestAppContext,
    with_details: u32,
) -> (Entity<MainWindow>, &mut VisualTestContext, Core, ListingId) {
    let (view, cx, mut core) = window(cx);
    let id = answer_listing(&mut core, ENTRIES);
    core.send(Event::DetailsRead {
        id,
        first: EntryId(0),
        details: (0..with_details).map(|_| sized(1)).collect(),
        icons: Arc::new([]),
        kinds: Arc::new([]),
    });
    cx.run_until_parked();
    (view, cx, core, id)
}

#[gpui::test]
fn a_refused_folder_leaves_the_shown_one_alone(cx: &mut TestAppContext) {
    let (view, cx, mut core, _) = shown_with_details(cx, 1);

    view.update(cx, |view, _| view.open(Path::new(MISSING)));
    view.read_with(cx, |view, _| assert!(view.waiting()));
    let (id, path) = core.next_listing().unwrap();
    core.refuse(id, &path);
    cx.run_until_parked();

    let (_, again) = core.next_listing().unwrap();
    assert_eq!(again, Path::new(SHOWN));
    assert!(core.next_listing().is_none());
    view.read_with(cx, |view, _| {
        assert_eq!(view.folder(), Some(Path::new(SHOWN)));
        assert!(!view.waiting());
        assert_eq!(view.columns(0).unwrap().size, "1 B");
    });
}

fn drop_a_listing_then_refuse(
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    core: &mut Core,
) {
    view.update(cx, |view, _| {
        view.open(Path::new(OTHER));
        view.open(Path::new(MISSING));
    });
    answer_listing(core, ENTRIES);
    let (id, path) = core.next_listing().unwrap();
    core.refuse(id, &path);
    cx.run_until_parked();
}

#[gpui::test]
fn a_refused_folder_reads_the_shown_one_again_after_a_dropped_listing(cx: &mut TestAppContext) {
    let (view, cx, mut core, _) = shown_with_details(cx, 1);

    drop_a_listing_then_refuse(&view, cx, &mut core);

    let (_, again) = core.next_listing().unwrap();
    assert_eq!(again, Path::new(SHOWN));
    assert!(core.next_listing().is_none());
}

#[gpui::test]
fn a_listing_dropped_after_the_refusal_reads_the_shown_one_again(cx: &mut TestAppContext) {
    let (view, cx, mut core, _) = shown_with_details(cx, 1);
    view.update(cx, |view, _| {
        view.open(Path::new(OTHER));
        view.open(Path::new(MISSING));
    });
    let (other, other_path) = core.next_listing().unwrap();
    let (missing, missing_path) = core.next_listing().unwrap();

    core.refuse(missing, &missing_path);
    cx.run_until_parked();
    let (again_id, again) = core.next_listing().unwrap();
    assert_eq!(again, Path::new(SHOWN));
    core.send(Event::FolderListed(Listing {
        id: other,
        path: other_path,
        entries: Arc::new([]),
        folders: None,
    }));
    cx.run_until_parked();

    assert!(core.next_listing().is_none());
    answer_again(&view, cx, &core, again_id);
}

fn answer_again(view: &Entity<MainWindow>, cx: &VisualTestContext, core: &Core, id: ListingId) {
    core.send(Event::FolderListed(Listing {
        id,
        path: PathBuf::from(SHOWN),
        entries: Arc::new([]),
        folders: None,
    }));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.listing_id()), Some(id));
}

#[gpui::test]
fn an_older_listing_dropped_leaves_the_shown_one_alone(cx: &mut TestAppContext) {
    let (_view, cx, mut core, id) = shown_with_details(cx, 1);

    core.send(Event::FolderListed(Listing {
        id: ListingId(id.0.saturating_sub(1)),
        path: PathBuf::from(OTHER),
        entries: Arc::new([]),
        folders: None,
    }));
    cx.run_until_parked();

    assert!(core.next_listing().is_none());
}

#[gpui::test]
fn the_shown_folder_refused_too_is_not_asked_for_again(cx: &mut TestAppContext) {
    let (view, cx, mut core, _) = shown_with_details(cx, 1);
    drop_a_listing_then_refuse(&view, cx, &mut core);

    let (id, path) = core.next_listing().unwrap();
    core.refuse(id, &path);
    cx.run_until_parked();

    assert!(core.next_listing().is_none());
    view.read_with(cx, |view, _| {
        assert_eq!(view.folder(), Some(Path::new(SHOWN)));
        assert!(!view.waiting());
    });
}

#[gpui::test]
fn details_for_another_listing_are_left_out(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, 1);

    core.send(Event::DetailsRead {
        id: ListingId(id.0 + 1),
        first: EntryId(1),
        details: Arc::new([sized(5)]),
        icons: Arc::new([]),
        kinds: Arc::new([]),
    });
    cx.run_until_parked();

    view.read_with(cx, |view, _| assert_eq!(view.columns(1).unwrap().size, ""));
}

#[gpui::test]
fn details_after_a_gap_fill_their_own_rows(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, 1);

    core.send(Event::DetailsRead {
        id,
        first: EntryId(2),
        details: Arc::new([sized(5)]),
        icons: Arc::new([]),
        kinds: Arc::new([]),
    });
    cx.run_until_parked();

    view.read_with(cx, |view, _| {
        assert_eq!(view.columns(1).unwrap().size, "");
        assert_eq!(view.columns(2).unwrap().size, "5 B");
    });
}

#[gpui::test]
fn each_file_shows_the_name_the_core_gives_its_type(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, 0);

    core.send(Event::DetailsRead {
        id,
        first: EntryId(0),
        details: Arc::new([sized(1), sized(2)]),
        icons: Arc::new([]),
        kinds: Arc::new([Some(Arc::from("PDF document")), None]),
    });
    cx.run_until_parked();

    view.read_with(cx, |view, _| {
        assert_eq!(view.columns(0).unwrap().kind, "PDF document");
        assert_eq!(view.columns(1).unwrap().kind, "");
        assert_eq!(view.columns(2).unwrap().kind, "");
    });
}

#[gpui::test]
fn skipping_a_place_gone_redraws_the_window(cx: &mut TestAppContext) {
    let (view, cx, mut core) = window(cx);
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    view.update(cx, |view, _| view.open(Path::new(OTHER)));
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    view.update(cx, MainWindow::go_back);
    let (id, path) = core.next_listing().unwrap();
    let redraws = Rc::new(Cell::new(0));
    let counted = Rc::clone(&redraws);
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));

    core.refuse(id, &path);
    cx.run_until_parked();

    view.read_with(cx, |view, _| assert_eq!(view.back_target(), None));
    assert!(redraws.get() > 0);
}

const SCROLLED: Point<gpui::Pixels> = point(px(0.0), px(-240.0));

fn scrolled(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Core) {
    let (view, cx, mut core) = window(cx);
    answer_listing(&mut core, MANY);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        view.scroll().0.borrow().base_handle.set_offset(SCROLLED);
    });
    (view, cx, core)
}

fn offset(view: &Entity<MainWindow>, cx: &VisualTestContext) -> Point<gpui::Pixels> {
    view.read_with(cx, |view, _| view.scroll().0.borrow().base_handle.offset())
}

#[gpui::test]
fn reading_the_shown_folder_again_keeps_its_scroll_position(cx: &mut TestAppContext) {
    let (view, cx, mut core) = scrolled(cx);

    view.update(cx, |view, _| view.open(Path::new(SHOWN)));
    answer_listing(&mut core, MANY);
    cx.run_until_parked();

    assert_eq!(offset(&view, cx), SCROLLED);
}

#[gpui::test]
fn f5_reads_the_shown_folder_again(cx: &mut TestAppContext) {
    cx.update(nova_files_window::bind_window_keys);
    let (_view, cx, mut core) = window(cx);
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    assert_eq!(core.next_listing(), None);

    cx.simulate_keystrokes("f5");
    cx.run_until_parked();
    assert_eq!(
        core.next_listing().map(|(_, path)| path),
        Some(PathBuf::from(SHOWN))
    );
}

#[gpui::test]
fn another_folder_starts_at_the_top(cx: &mut TestAppContext) {
    let (view, cx, mut core) = scrolled(cx);

    view.update(cx, |view, _| view.open(Path::new(OTHER)));
    answer_listing(&mut core, MANY);
    cx.run_until_parked();

    assert_eq!(offset(&view, cx), Point::default());
}

const DENSE_SCALE: f32 = 8.0;

const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0,
    0, 0, 169, 241, 158, 126, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31,
    25, 51, 144, 46, 0, 0, 60, 64, 31, 225, 224, 129, 119, 180, 0, 0, 0, 0, 73, 69, 78, 68, 174,
    66, 96, 130,
];

fn folder_view(view: &MainWindow, cx: &gpui::App) -> nova_files_folders_api::FolderView {
    view.part::<nova_files_folders_ui::FoldersPart>()
        .map(|part| part.read(cx).shown(cx))
        .unwrap_or_default()
}

fn search_query(view: &MainWindow, cx: &gpui::App) -> String {
    view.part::<nova_files_search_ui::SearchPart>()
        .map(|part| part.read(cx).query(cx))
        .unwrap_or_default()
}

fn scope(view: &MainWindow, cx: &gpui::App) -> nova_files_search_ui::Scope {
    view.part::<nova_files_search_ui::SearchPart>()
        .map(|part| part.read(cx).scope(cx))
        .unwrap_or_default()
}

fn previewing(view: &MainWindow, cx: &gpui::App) -> bool {
    view.part::<PreviewPart>()
        .is_some_and(|part| part.read(cx).previewing())
}

fn previewed(view: &MainWindow, cx: &gpui::App) -> Option<Previewed> {
    view.part::<PreviewPart>()?.read(cx).previewed(cx)
}

fn preview_fit(view: &MainWindow, cx: &gpui::App) -> Option<Fit> {
    view.part::<PreviewPart>()?.read(cx).preview_fit()
}

fn has_thumbnail(view: &MainWindow, index: usize, cx: &gpui::App) -> bool {
    view.part::<ThumbnailsPart>()
        .is_some_and(|part| part.read(cx).thumbnail(index).is_some())
}

fn thumbnail(id: ListingId, entry: u32) -> ThumbnailsEvent {
    ThumbnailsEvent::Thumbnail {
        id,
        entry: EntryId(entry),
        size: ThumbnailSize::Normal,
        png: PNG.into(),
    }
}

#[gpui::test]
fn a_thumbnail_for_a_shown_row_is_kept(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, ENTRIES);

    core.send(thumbnail(id, 1));
    cx.run_until_parked();

    view.read_with(cx, |view, cx| {
        assert!(has_thumbnail(view, 1, cx));
        assert!(!has_thumbnail(view, 0, cx));
    });
}

#[gpui::test]
fn a_thumbnail_at_a_size_not_asked_for_is_dropped(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, ENTRIES);

    core.send(ThumbnailsEvent::Thumbnail {
        id,
        entry: EntryId(1),
        size: ThumbnailSize::Large,
        png: PNG.into(),
    });
    cx.run_until_parked();

    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
}

#[gpui::test]
fn a_screen_dense_enough_asks_for_large_thumbnails(cx: &mut TestAppContext) {
    let (view, cx, mut core, _) = shown_with_details(cx, ENTRIES);
    core.commands();

    view.update_in(cx, |view, window, cx| {
        view.set_scale_factor(DENSE_SCALE, window, cx);
    });

    let sizes: Vec<ThumbnailSize> = core
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Rows { size, .. } => Some(size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [ThumbnailSize::Large]);
}

#[gpui::test]
fn a_thumbnail_for_a_listing_left_behind_is_dropped(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = shown_with_details(cx, ENTRIES);

    view.update(cx, |view, _| view.open(Path::new(SHOWN)));
    core.send(thumbnail(id, 1));
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();

    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
}

#[gpui::test]
fn the_same_scale_keeps_the_thumbnails(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = shown_with_details(cx, ENTRIES);
    core.send(thumbnail(id, 1));
    cx.run_until_parked();
    core.thumbnail_requests();

    let scale = cx.update(|window, _| window.scale_factor());
    view.update_in(cx, |view, window, cx| {
        view.set_scale_factor(scale, window, cx);
    });

    view.read_with(cx, |view, cx| assert!(has_thumbnail(view, 1, cx)));
    assert_eq!(core.thumbnail_requests(), []);
}

#[gpui::test]
fn another_scale_drops_the_thumbnails_and_asks_again(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = shown_with_details(cx, ENTRIES);
    core.send(thumbnail(id, 1));
    cx.run_until_parked();
    core.thumbnail_requests();

    let scale = cx.update(|window, _| window.scale_factor());
    view.update_in(cx, |view, window, cx| {
        view.set_scale_factor(scale * 2.0, window, cx);
    });

    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
    assert_eq!(core.thumbnail_requests(), [(0, 0)]);
}

#[gpui::test]
fn a_thumbnail_arriving_asks_for_nothing_new(cx: &mut TestAppContext) {
    let (view, cx, mut core) = window(cx);
    let id = answer_listing(&mut core, MANY);
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        view.scroll().0.borrow().base_handle.set_offset(SCROLLED);
        cx.notify();
    });
    cx.run_until_parked();
    let (first, count) = *core.thumbnail_requests().last().unwrap();
    let row = first + count / 2;

    core.send(thumbnail(id, row));
    cx.run_until_parked();

    view.read_with(cx, |view, cx| {
        assert!(has_thumbnail(view, usize::try_from(row).unwrap(), cx));
    });
    assert_eq!(core.thumbnail_requests(), []);
}

#[gpui::test]
fn new_places_and_pinned_folders_are_told(cx: &mut TestAppContext) {
    let (view, cx, mut core) = window(cx);
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    let places = view.read_with(cx, |view, _| view.part::<PlacesPart>().unwrap());

    core.send(places_api::Event::Places(vec![Place {
        kind: PlaceKind::Home,
        path: PathBuf::from(SHOWN),
    }]));
    cx.run_until_parked();
    places.read_with(cx, |part, _| assert_eq!(part.known().places.len(), 1));
    core.send(places_api::Event::Bookmarks(Arc::from([Bookmark {
        path: PathBuf::from(OTHER),
        label: None,
    }])));
    cx.run_until_parked();
    places.read_with(cx, |part, _| assert_eq!(part.known().pinned.len(), 1));
}

#[gpui::test]
fn the_window_asks_for_the_settings_and_the_theme(cx: &mut TestAppContext) {
    let (_view, _cx, mut core) = window(cx);
    let (mut settings, mut theme) = (false, false);
    while let Some(message) = core.try_recv() {
        settings |=
            message.command::<settings_api::Command>() == Some(&settings_api::Command::Watch);
        theme |= message.command::<look_api::Command>() == Some(&look_api::Command::Watch);
    }
    assert!(settings && theme);
}

#[gpui::test]
fn the_window_draws_with_the_theme_the_core_sends(cx: &mut TestAppContext) {
    let (_view, cx, mut core) = window(cx);
    core.next_listing();
    assert_eq!(cx.update(|_, cx| Colors::of(cx)), Colors::default());
    let light = Theme {
        mode: Mode::Light,
        palette: Palette::carbonfox(Mode::Light),
    };
    core.send(look_api::Event::Theme(Arc::new(light.clone())));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| Colors::of(cx)), Colors::new(&light));
}

#[gpui::test]
fn hidden_thumbnails_are_let_go_and_shown_ones_asked_for_again(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = shown_with_details(cx, ENTRIES);
    core.send(thumbnail(id, 1));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert!(has_thumbnail(view, 1, cx)));

    let hidden = Settings::default().with(SettingChange::Thumbnails(Thumbnails::Hidden));
    core.send(settings_api::Event::Settings(Arc::new(hidden.clone())));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
    core.send(thumbnail(id, 2));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 2, cx)));

    core.commands();
    core.send(settings_api::Event::Settings(Arc::new(
        hidden.with(SettingChange::Appearance(Appearance::Dark)),
    )));
    cx.run_until_parked();
    let asks_rows = |commands: Vec<Command>| {
        commands
            .iter()
            .any(|command| matches!(command, Command::Rows { .. }))
    };
    assert!(!asks_rows(core.commands()));

    core.send(settings_api::Event::Settings(Arc::default()));
    cx.run_until_parked();
    assert!(asks_rows(core.commands()));
    core.send(thumbnail(id, 2));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert!(has_thumbnail(view, 2, cx)));
}

#[gpui::test]
fn hiding_and_showing_before_a_frame_still_asks_for_thumbnails_anew(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = shown_with_details(cx, ENTRIES);
    core.send(thumbnail(id, 1));
    cx.run_until_parked();
    core.thumbnail_requests();
    let hidden = Settings::default().with(SettingChange::Thumbnails(Thumbnails::Hidden));
    core.send(settings_api::Event::Settings(Arc::new(hidden)));
    core.send(settings_api::Event::Settings(Arc::default()));
    cx.run_until_parked();
    let requests = core.thumbnail_requests();
    let forgot = requests.iter().position(|&request| request == (0, 0));
    let asked = requests.iter().rposition(|&(_, count)| count > 0);
    assert!(forgot < asked && forgot.is_some(), "{requests:?}");
    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
}

#[gpui::test]
fn a_thumbnail_shrunk_after_hiding_is_not_kept(cx: &mut TestAppContext) {
    let (view, cx, core, id) = shown_with_details(cx, ENTRIES);
    let hidden = Settings::default().with(SettingChange::Thumbnails(Thumbnails::Hidden));
    core.send(thumbnail(id, 1));
    core.send(settings_api::Event::Settings(Arc::new(hidden)));
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert!(!has_thumbnail(view, 1, cx)));
}

fn listing_asked(core: &mut Core) -> (ListingId, PathBuf, Order) {
    let mut asked = Vec::new();
    while let Some(message) = core.try_recv() {
        if let Some(Command::ListFolder {
            id, path, order, ..
        }) = message.into_command::<Command>()
        {
            asked.push((id, path, order));
        }
    }
    assert_eq!(asked.len(), 1, "{asked:?}");
    asked.remove(0)
}

#[gpui::test]
fn a_new_order_reads_again_the_folder_asked_for_last(cx: &mut TestAppContext) {
    let (view, cx, mut core) = window(cx);
    cx.run_until_parked();
    let shown = PathBuf::from(SHOWN);
    let by_size = Order {
        key: SortKey::Size,
        descending: true,
    };
    let by_modified = Order {
        key: SortKey::Modified,
        descending: true,
    };
    let (_, path, order) = listing_asked(&mut core);
    assert_eq!((path, order), (shown.clone(), Order::default()));
    view.update(cx, |view, _| view.sort_by(SortKey::Size));
    let (id, path, order) = listing_asked(&mut core);
    assert_eq!((&path, order), (&shown, by_size));
    core.send(Event::FolderListed(Listing {
        id,
        path,
        entries: Arc::from([]),
        folders: None,
    }));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.shown_order(), by_size));
    view.update(cx, |view, _| view.sort_by(SortKey::Name));
    let (_, path, order) = listing_asked(&mut core);
    assert_eq!((&path, order), (&shown, Order::default()));
    view.update(cx, |view, _| view.open(Path::new(MISSING)));
    let (id, path, _) = listing_asked(&mut core);
    core.refuse(id, &path);
    cx.run_until_parked();
    let (_, path, _) = listing_asked(&mut core);
    assert_eq!(path, shown);
    view.update(cx, |view, _| view.sort_by(SortKey::Modified));
    let (_, path, order) = listing_asked(&mut core);
    assert_eq!((&path, order), (&shown, by_modified));
    view.update(cx, |view, _| view.open(Path::new(OTHER)));
    let (_, path, order) = listing_asked(&mut core);
    assert_eq!((path, order), (PathBuf::from(OTHER), by_modified));
    view.read_with(cx, |view, _| {
        assert_eq!(view.shown_order(), by_size);
        assert_eq!(view.back_target(), None);
    });
}

#[gpui::test]
fn a_finished_job_reads_again_only_the_folder_it_changed(cx: &mut TestAppContext) {
    let (_view, cx, mut core) = window(cx);
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    let finished = |changed: &str| Event::JobFinished {
        job: nova_files_api::JobId(9),
        outcome: nova_files_api::Outcome::Done,
        changed: vec![PathBuf::from(changed)],
        tally: nova_files_api::Tally::default(),
    };

    core.send(finished(OTHER));
    cx.run_until_parked();
    assert_eq!(core.next_listing(), None);

    core.send(finished(SHOWN));
    cx.run_until_parked();
    assert_eq!(
        core.next_listing().map(|(_, path)| path),
        Some(PathBuf::from(SHOWN))
    );
}

fn tree_part(view: &MainWindow) -> Entity<TreePart> {
    view.part::<TreePart>().unwrap()
}
