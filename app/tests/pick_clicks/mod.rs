use gpui::{px, size};

use super::*;

const PICKER_WIDTH: f32 = 900.0;
const PICKER_HEIGHT: f32 = 600.0;
const READABLE_NAME: f32 = 150.0;

fn folder(view: &Entity<MainWindow>, cx: &VisualTestContext) -> Option<PathBuf> {
    view.read_with(cx, |view, _| view.folder().map(Path::to_path_buf))
}

fn selected(view: &Entity<MainWindow>, cx: &VisualTestContext) -> Option<Vec<EntryId>> {
    view.read_with(cx, |view, _| view.selection().map(|(_, ids)| ids))
}

fn tree_with_a_file_first_in_projects() -> TempFolder {
    let tree = picker_tree();
    fs::remove_dir_all(tree.path().join("Projects")).unwrap();
    fs::create_dir(tree.path().join("Projects")).unwrap();
    fs::write(tree.path().join("Projects/private.txt"), "").unwrap();
    tree
}

fn type_in_the_path_bar(cx: &mut VisualTestContext, path: &Path) {
    click(cx, "path-fill");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(&path.to_string_lossy());
    cx.simulate_keystrokes("enter");
}

#[gpui::test]
async fn a_click_on_a_folder_selects_it(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    for kind in [FILES, save("report.txt")] {
        let (view, cx, answers) = picker(cx, &tree, tree.path(), kind).await;
        click(cx, "entry-0");
        cx.run_until_parked();
        assert_eq!(folder(&view, cx).as_deref(), Some(tree.path()));
        assert_eq!(selected(&view, cx), Some(vec![EntryId(0)]));
        assert!(answers.try_recv().is_err());
    }
}

#[gpui::test]
async fn a_double_click_on_a_folder_opens_it_and_picks_nothing_inside(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = tree_with_a_file_first_in_projects();
    let projects = tree.path().join("Projects");
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    double_click(cx, "entry-0");
    wait_for_folder(&view, cx, &projects).await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), None);
    assert_eq!(name(&view, cx).as_deref(), Some(""));
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn a_double_click_on_a_folder_keeps_the_name_being_saved(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = tree_with_a_file_first_in_projects();
    let projects = tree.path().join("Projects");
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    double_click(cx, "entry-0");
    wait_for_folder(&view, cx, &projects).await;
    cx.run_until_parked();
    assert_eq!(name(&view, cx).as_deref(), Some("report.txt"));

    cx.simulate_keystrokes("enter");
    assert_eq!(
        answer(&view, cx, &answers).await,
        Some(picked(projects.join("report.txt")))
    );
}

#[gpui::test]
async fn save_goes_into_the_folder_selected_before_it_saves(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = tree_with_a_file_first_in_projects();
    let projects = tree.path().join("Projects");
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    click(cx, "entry-0");
    click(cx, "pick-accept");
    wait_for_folder(&view, cx, &projects).await;
    assert_eq!(name(&view, cx).as_deref(), Some("report.txt"));
    assert!(answers.try_recv().is_err());

    click(cx, "pick-accept");
    assert_eq!(
        answer(&view, cx, &answers).await,
        Some(picked(projects.join("report.txt")))
    );
}

#[gpui::test]
async fn a_folder_clicked_after_a_file_is_what_open_opens(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-2");
    click(cx, "entry-0");
    assert_eq!(name(&view, cx).as_deref(), Some(""));
    click(cx, "pick-accept");
    wait_for_folder(&view, cx, &tree.path().join("Projects")).await;
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn a_picked_name_stays_behind_in_its_folder(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-2");
    assert_eq!(name(&view, cx).as_deref(), Some("notes.txt"));
    double_click(cx, "entry-0");
    wait_for_folder(&view, cx, &tree.path().join("Projects")).await;
    wait_for_name(&view, cx, "").await;
}

#[gpui::test]
async fn a_file_typed_in_the_path_bar_is_selected_in_its_folder(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, &tree.path().join("Projects"), FILES).await;
    type_in_the_path_bar(cx, &tree.path().join("notes.txt"));
    wait_for_folder(&view, cx, tree.path()).await;
    wait_for_name(&view, cx, "notes.txt").await;
    assert_eq!(selected(&view, cx), Some(vec![EntryId(2)]));
    assert!(view.read_with(cx, |view, cx| view.path_field(cx).is_none()));
    assert!(answers.try_recv().is_err());

    cx.simulate_keystrokes("enter");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().join("notes.txt")))
    );
}

#[gpui::test]
async fn a_file_on_screen_typed_in_the_path_bar_is_selected(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    type_in_the_path_bar(cx, &tree.path().join("notes.txt"));
    wait_for_name(&view, cx, "notes.txt").await;
    assert_eq!(selected(&view, cx), Some(vec![EntryId(2)]));
}

#[gpui::test]
async fn a_folder_picker_goes_to_the_folder_of_a_file_typed_in_the_path_bar(
    cx: &mut TestAppContext,
) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, &tree.path().join("Projects"), FOLDERS).await;
    type_in_the_path_bar(cx, &tree.path().join("notes.txt"));
    wait_for_folder(&view, cx, tree.path()).await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), None);
    click(cx, "pick-accept");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().to_owned()))
    );
}

#[gpui::test]
async fn found_files_show_their_names_at_the_pickers_size(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let found = "a long enough name to need its room.txt";
    fs::write(tree.path().join("Projects").join(found), "").unwrap();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    cx.simulate_resize(size(px(PICKER_WIDTH), px(PICKER_HEIGHT)));
    cx.simulate_input("enough");
    view.condition::<WindowEvent>(cx, |view, _| view.entry_names() == [found])
        .await;
    cx.run_until_parked();
    let shown = cx.debug_bounds("name-0").unwrap();
    assert!(shown.size.width >= px(READABLE_NAME), "{shown:?}");
}

#[gpui::test]
async fn a_folder_clicked_at_the_question_drops_it_and_opens(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("notes.txt")).await;
    cx.simulate_keystrokes("enter");
    asked(&view, cx).await;
    click(cx, "entry-0");
    assert_eq!(view.read_with(cx, MainWindow::pick_conflict), None);
    click(cx, "pick-accept");
    wait_for_folder(&view, cx, &tree.path().join("Projects")).await;
    assert_eq!(name(&view, cx).as_deref(), Some("notes.txt"));
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn reading_the_folder_again_keeps_the_file_picked(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-2");
    view.update(cx, |view, _| view.open(tree.path()));
    view.condition::<WindowEvent>(cx, |view, _| !view.waiting())
        .await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), Some(vec![EntryId(2)]));
    assert_eq!(name(&view, cx).as_deref(), Some("notes.txt"));
    click(cx, "pick-accept");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().join("notes.txt")))
    );
}

#[gpui::test]
async fn a_typed_folder_already_on_screen_is_the_one_picked(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    click(cx, "entry-0");
    click(cx, "pick-name");
    cx.simulate_input("~/");
    cx.simulate_keystrokes("enter");
    view.condition::<WindowEvent>(cx, |view, _| !view.waiting())
        .await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), None);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().to_owned()))
    );
}

#[gpui::test]
async fn a_typed_file_on_screen_is_the_one_selected(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-1");
    click(cx, "pick-name");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("~/notes.txt");
    cx.simulate_keystrokes("enter");
    wait_for_name(&view, cx, "notes.txt").await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), Some(vec![EntryId(2)]));
}

#[gpui::test]
async fn a_name_marked_to_be_typed_over_stays_marked_when_the_list_changes(
    cx: &mut TestAppContext,
) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    let count = view.read_with(cx, |view, _| view.entry_names().len());
    click(cx, "entry-1");
    click(cx, "pick-name");
    cx.simulate_keystrokes("ctrl-a");
    fs::write(tree.path().join("one more.txt"), "").unwrap();
    view.condition::<WindowEvent>(cx, move |view, _| view.entry_names().len() > count)
        .await;
    cx.run_until_parked();
    cx.simulate_input("typed");
    assert_eq!(name(&view, cx).as_deref(), Some("typed"));
}

#[gpui::test]
async fn a_folder_picker_lets_go_of_a_folder_when_a_file_beside_it_is_typed(
    cx: &mut TestAppContext,
) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    click(cx, "entry-0");
    type_in_the_path_bar(cx, &tree.path().join("notes.txt"));
    view.condition::<WindowEvent>(cx, |view, cx| {
        !view.waiting() && view.path_field(cx).is_none()
    })
    .await;
    cx.run_until_parked();
    assert_eq!(selected(&view, cx), None);
    click(cx, "pick-accept");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().to_owned()))
    );
}

#[gpui::test]
async fn a_click_on_a_selected_folders_name_selects_it_again(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    click(cx, "name-0");
    cx.simulate_input("plan.txt");
    click(cx, "name-0");
    click(cx, "pick-accept");
    wait_for_folder(&view, cx, &tree.path().join("Projects")).await;
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn a_hidden_file_typed_in_the_path_bar_takes_no_later_selection(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    fs::write(tree.path().join(".hidden.txt"), "").unwrap();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, _answers) = picker(cx, &tree, &tree.path().join("Projects"), FILES).await;
    type_in_the_path_bar(cx, &tree.path().join(".hidden.txt"));
    wait_for_folder(&view, cx, tree.path()).await;
    cx.run_until_parked();
    click(cx, "entry-2");
    cx.simulate_keystrokes("ctrl-h");
    view.condition::<WindowEvent>(cx, |view, _| {
        view.entry_names().contains(&".hidden.txt".to_owned())
    })
    .await;
    cx.run_until_parked();
    assert_eq!(name(&view, cx).as_deref(), Some("notes.txt"));
}

#[gpui::test]
async fn a_picked_file_that_goes_is_no_longer_picked(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-2");
    assert_eq!(name(&view, cx).as_deref(), Some("notes.txt"));
    fs::remove_file(tree.path().join("notes.txt")).unwrap();
    wait_for_name(&view, cx, "").await;
    click(cx, "pick-accept");
    assert!(answers.try_recv().is_err());
}
