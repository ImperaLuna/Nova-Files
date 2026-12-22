use std::os::unix::fs::{PermissionsExt as _, symlink};

use nova_files_picker_ui::Problem;

use super::*;

const READ_ONLY: u32 = 0o500;
const NO_ACCESS: u32 = 0o000;
const OPEN_AGAIN: u32 = 0o700;
const ONE_TOO_MANY: usize = 256;

fn made_with_mode(folder: &Path, mode: u32) {
    fs::create_dir_all(folder).unwrap();
    fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
}

async fn fails_with(view: &Entity<MainWindow>, cx: &VisualTestContext, problem: Problem) {
    view.condition::<WindowEvent>(cx, |view, cx| view.pick_problem(cx) == Some(problem))
        .await;
}

fn problem_shows(cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.debug_bounds("pick-problem").is_some()
}

#[gpui::test]
async fn a_name_no_disk_takes_is_refused_without_a_question(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("a.txt")).await;
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(&"x".repeat(ONE_TOO_MANY));
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::TooLong).await;
    assert!(problem_shows(cx));
    assert_eq!(view.read_with(cx, MainWindow::pick_conflict), None);
    assert!(answers.try_recv().is_err());

    cx.simulate_keystrokes("backspace");
    assert!(!problem_shows(cx));
    cx.simulate_keystrokes("enter");
    assert_eq!(
        answer(&view, cx, &answers).await,
        Some(picked(tree.path().join("x".repeat(ONE_TOO_MANY - 1))))
    );
}

#[gpui::test]
async fn nothing_is_saved_in_a_folder_that_takes_no_files(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let closed = tree.path().join("closed");
    made_with_mode(&closed, READ_ONLY);
    let (view, cx, answers) = picker(cx, &tree, &closed, save("a.txt")).await;
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::CantSave).await;
    assert!(answers.try_recv().is_err());
    assert_eq!(name(&view, cx).as_deref(), Some("a.txt"));
}

#[gpui::test]
async fn nothing_is_saved_in_the_trash(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let trash = tree.path().join(".local/share/Trash/files");
    fs::create_dir_all(&trash).unwrap();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("a.txt")).await;
    view.update(cx, |view, _| view.open(&trash));
    wait_for_folder(&view, cx, &trash).await;
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::CantSave).await;
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn a_path_that_leads_nowhere_says_so(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    cx.simulate_input("~/nowhere/at/all.txt");
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::CantOpen).await;

    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("~/missing.txt");
    cx.simulate_keystrokes("enter");
    wait_for_name(&view, cx, "missing.txt").await;
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::NoSuchFile).await;
    assert!(answers.try_recv().is_err());

    click(cx, "entry-2");
    assert!(!problem_shows(cx));
}

#[gpui::test]
async fn a_folder_that_cant_be_read_says_so(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let closed = tree.path().join("A closed folder");
    made_with_mode(&closed, NO_ACCESS);
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    double_click(cx, "entry-0");
    fails_with(&view, cx, Problem::CantOpen).await;
    assert_eq!(
        view.read_with(cx, |view, _| view.folder().map(Path::to_path_buf)),
        Some(tree.path().to_path_buf())
    );
    made_with_mode(&closed, OPEN_AGAIN);
}

#[gpui::test]
async fn a_problem_stays_while_the_folder_is_read_again(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let closed = tree.path().join("A closed folder");
    made_with_mode(&closed, NO_ACCESS);
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    let count = view.read_with(cx, |view, _| view.entry_names().len());
    click(cx, "entry-2");
    cx.run_until_parked();
    assert!(name(&view, cx).is_some_and(|name| !name.is_empty()));
    view.update(cx, |view, _| view.open(&closed));
    fails_with(&view, cx, Problem::CantOpen).await;

    fs::write(tree.path().join("one more.txt"), "").unwrap();
    view.condition::<WindowEvent>(cx, move |view, _| view.entry_names().len() > count)
        .await;
    assert!(problem_shows(cx));
    made_with_mode(&closed, OPEN_AGAIN);
}

#[gpui::test]
async fn a_folder_that_is_a_link_takes_a_save(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let link = tree.path().join("link");
    symlink(tree.path().join("Projects"), &link).unwrap();
    let (view, cx, answers) = picker(cx, &tree, &link, save("a.txt")).await;
    cx.simulate_keystrokes("enter");
    assert_eq!(
        answer(&view, cx, &answers).await,
        Some(picked(link.join("a.txt")))
    );
}

#[gpui::test]
async fn a_folder_picker_forgets_a_problem_once_another_folder_is_selected(
    cx: &mut TestAppContext,
) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let closed = tree.path().join("A closed folder");
    made_with_mode(&closed, NO_ACCESS);
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    double_click(cx, "entry-0");
    fails_with(&view, cx, Problem::CantOpen).await;
    click(cx, "entry-1");
    assert!(!problem_shows(cx));
    made_with_mode(&closed, OPEN_AGAIN);
}

#[gpui::test]
async fn nothing_in_the_trash_is_saved_over(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let trash = tree.path().join(".local/share/Trash/files");
    fs::create_dir_all(&trash).unwrap();
    fs::write(trash.join("old.txt"), "").unwrap();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("old.txt")).await;
    view.update(cx, |view, _| view.open(&trash));
    wait_for_folder(&view, cx, &trash).await;
    cx.simulate_keystrokes("enter");
    fails_with(&view, cx, Problem::CantSave).await;
    assert_eq!(view.read_with(cx, MainWindow::pick_conflict), None);
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn reading_the_folder_again_keeps_the_question(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), save("a.txt")).await;
    click(cx, "entry-2");
    cx.simulate_keystrokes("enter");
    asked(&view, cx).await;
    view.update(cx, |view, _| view.open(tree.path()));
    view.condition::<WindowEvent>(cx, |view, _| !view.waiting())
        .await;
    cx.run_until_parked();
    assert!(view.read_with(cx, MainWindow::pick_conflict).is_some());
}
