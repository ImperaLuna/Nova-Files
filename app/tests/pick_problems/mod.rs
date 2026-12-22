use std::os::unix::fs::PermissionsExt as _;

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
