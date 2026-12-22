use super::*;

async fn shows(view: &Entity<MainWindow>, cx: &VisualTestContext, names: &[&str]) {
    view.condition::<WindowEvent>(cx, |view, _| view.entry_names() == names)
        .await;
}

#[gpui::test]
async fn the_list_follows_what_happens_in_its_folder(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = TempFolder::tree("follow");
    let (view, cx) = window_on(cx, tree.path(), tree.path());
    shows(&view, cx, &["Projects", "notes.txt"]).await;
    click(cx, "entry-1");

    fs::write(tree.path().join("a new one.txt"), "").unwrap();
    shows(&view, cx, &["Projects", "a new one.txt", "notes.txt"]).await;
    cx.run_until_parked();
    let selected = |view: &MainWindow, _: &App| view.selected_names();
    assert_eq!(view.read_with(cx, selected), ["notes.txt"]);

    fs::remove_file(tree.path().join("a new one.txt")).unwrap();
    shows(&view, cx, &["Projects", "notes.txt"]).await;
    fs::rename(
        tree.path().join("notes.txt"),
        tree.path().join("renamed.txt"),
    )
    .unwrap();
    shows(&view, cx, &["Projects", "renamed.txt"]).await;
}
