use gpui::{Bounds, Modifiers, MouseButton, Pixels};
use nova_files_preview_api::markdown::{Block, Inline, Look, Span};
use nova_files_preview_api::{
    Command as PreviewCommand, Event as PreviewEvent, Preview, PreviewContent,
};

use super::*;

const LINKED: &str = "https://example.com/";

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.run_until_parked();
    cx.debug_bounds(selector).unwrap()
}

fn following(
    cx: &mut TestAppContext,
) -> (Entity<MainWindow>, &mut VisualTestContext, Core, ListingId) {
    cx.update(|cx| {
        nova_files_window::bind_text_keys(cx);
        nova_files_window::bind_window_keys(cx);
    });
    shown_with_details(cx, ENTRIES)
}

fn changed(cx: &VisualTestContext, core: &mut Core, id: ListingId) -> usize {
    core.send(Event::FolderChanged(id));
    cx.run_until_parked();
    asks(core)
}

fn asks(core: &mut Core) -> usize {
    std::iter::from_fn(|| core.next_listing()).count()
}

fn hold(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for _ in 0..2 {
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.run_until_parked();
    }
}

fn let_go(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn a_change_is_read_once_and_only_for_the_folder_on_screen(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = following(cx);
    assert_eq!(changed(cx, &mut core, ListingId(id.0 + 1)), 0);
    assert_eq!(changed(cx, &mut core, id), 1);
    assert!(!view.read_with(cx, |view, _| view.waiting()));
}

#[gpui::test]
fn a_change_during_a_rename_is_read_once_it_is_done(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = following(cx);
    cx.simulate_keystrokes("down f2");
    cx.run_until_parked();
    assert!(view.read_with(cx, MainWindow::renaming));

    assert_eq!(changed(cx, &mut core, id), 0);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(asks(&mut core), 1);
}

#[gpui::test]
fn a_change_between_press_and_release_leaves_the_click_alone(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = following(cx);
    let at = bounds(cx, "name-1").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    assert_eq!(changed(cx, &mut core, id), 0);
    let_go(cx, at);
    assert_eq!(asks(&mut core), 1);
    assert_eq!(view.read_with(cx, |view, _| view.selected_names()), ["1"]);
}

#[gpui::test]
fn a_change_while_a_box_is_drawn_is_read_once_it_is_done(cx: &mut TestAppContext) {
    let (_view, cx, mut core, id) = following(cx);
    let from = bounds(cx, "modified-0").center();
    let to = bounds(cx, "modified-2").center() + point(px(40.0), px(0.0));
    hold(cx, from, to);
    assert!(cx.debug_bounds("band").is_some());

    assert_eq!(changed(cx, &mut core, id), 0);
    let_go(cx, to);
    assert_eq!(asks(&mut core), 1);
}

#[gpui::test]
fn a_change_read_before_a_box_was_drawn_waits_for_it(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = following(cx);
    core.send(Event::FolderChanged(id));
    cx.run_until_parked();
    let from = bounds(cx, "modified-0").center();
    let to = bounds(cx, "modified-2").center() + point(px(40.0), px(0.0));
    hold(cx, from, to);

    for _ in 0..2 {
        let late = Listing {
            id: ListingId(id.0 + 1),
            path: PathBuf::from(SHOWN),
            entries: Arc::from([]),
            folders: None,
        };
        core.send(Event::FolderListed(late));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.listing_id()), Some(id));
    }
    assert_eq!(asks(&mut core), 1);
    let_go(cx, to);
    assert_eq!(asks(&mut core), 1);
    assert_eq!(view.read_with(cx, |view, _| view.selected_names().len()), 3);
}

#[gpui::test]
fn a_change_while_a_file_is_dragged_is_read_once_it_is_dropped(cx: &mut TestAppContext) {
    let (_view, cx, mut core, id) = following(cx);
    let from = bounds(cx, "name-0").center();
    let to = bounds(cx, "name-2").center();
    hold(cx, from, to);
    assert!(cx.debug_bounds("drag-chip").is_some());

    assert_eq!(changed(cx, &mut core, id), 0);
    let_go(cx, to);
    assert_eq!(asks(&mut core), 1);
}

#[gpui::test]
fn sizes_and_dates_stay_while_a_changed_folder_is_read(cx: &mut TestAppContext) {
    let (view, cx, mut core, id) = following(cx);
    core.send(Event::FolderChanged(id));
    cx.run_until_parked();
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_ne!(view.listing_id(), Some(id));
        assert_eq!(view.columns(0).unwrap().size, "1 B");
    });
}

fn note_with_a_link() -> PreviewContent {
    let words: Arc<str> = Arc::from("a link to click");
    let span = Span {
        bytes: u32::try_from(words.len()).unwrap(),
        look: Look::PLAIN,
        link: Some(Arc::from(LINKED)),
    };
    let line = Inline {
        text: Arc::clone(&words),
        spans: Arc::from([span]),
    };
    PreviewContent::Markdown {
        text: words,
        cut: false,
        runs: Arc::from([]),
        blocks: Arc::from([Block::Paragraph(line)]),
    }
}

fn answer_preview(cx: &VisualTestContext, core: &mut Core) {
    let asked = core.sent::<PreviewCommand>();
    let (id, path) = asked
        .into_iter()
        .find_map(|command| match command {
            PreviewCommand::Preview { id, path, .. } => Some((id, path)),
            _ => None,
        })
        .unwrap();
    let preview = Arc::new(Preview {
        path,
        kind_name: None,
        bytes: 1,
        content: note_with_a_link(),
    });
    core.send(PreviewEvent::Previewed { id, preview });
    cx.run_until_parked();
}

#[gpui::test]
fn a_note_read_again_unchanged_leaves_the_click_on_its_link_alone(cx: &mut TestAppContext) {
    let (_view, cx, mut core, id) = following(cx);
    cx.simulate_keystrokes("down space");
    cx.run_until_parked();
    answer_preview(cx, &mut core);
    core.send(Event::FolderChanged(id));
    cx.run_until_parked();
    answer_listing(&mut core, ENTRIES);
    cx.run_until_parked();

    let at = bounds(cx, "preview-markdown").origin + point(px(48.0), px(32.0));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    answer_preview(cx, &mut core);
    let_go(cx, at);
    assert_eq!(cx.opened_url().as_deref(), Some(LINKED));
}
