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

#[gpui::test]
async fn a_folder_that_goes_shows_empty_and_fills_when_it_comes_back(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = TempFolder::tree("follow-gone");
    let dist = tree.path().join("dist");
    fs::create_dir(&dist).unwrap();
    fs::write(dist.join("old.js"), "").unwrap();
    let (view, cx) = window_on(cx, &dist, tree.path());
    shows(&view, cx, &["old.js"]).await;

    fs::remove_dir_all(&dist).unwrap();
    shows(&view, cx, &[]).await;
    fs::create_dir(&dist).unwrap();
    fs::write(dist.join("new.js"), "").unwrap();
    shows(&view, cx, &["new.js"]).await;
    fs::write(dist.join("newer.js"), "").unwrap();
    shows(&view, cx, &["new.js", "newer.js"]).await;
}

#[gpui::test]
async fn the_folder_kept_after_a_refusal_is_still_followed(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = TempFolder::tree("follow-refused");
    let (view, cx) = window_on(cx, tree.path(), tree.path());
    shows(&view, cx, &["Projects", "notes.txt"]).await;
    view.update(cx, |view, _| view.open(&tree.path().join("nowhere")));
    view.condition::<WindowEvent>(cx, |view, _| !view.waiting())
        .await;

    fs::write(tree.path().join("a new one.txt"), "").unwrap();
    shows(&view, cx, &["Projects", "a new one.txt", "notes.txt"]).await;
}

#[gpui::test]
async fn a_folder_that_is_gone_is_followed_however_often_it_is_asked_for(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = TempFolder::tree("follow-asked");
    let build = tree.path().join("build");
    let debug = build.join("debug");
    fs::create_dir_all(&debug).unwrap();
    fs::write(debug.join("old.o"), "").unwrap();
    let (view, cx) = window_on(cx, &debug, tree.path());
    shows(&view, cx, &["old.o"]).await;

    fs::remove_dir_all(&build).unwrap();
    shows(&view, cx, &[]).await;
    view.update(cx, |view, _| view.open(&debug));
    view.condition::<WindowEvent>(cx, |view, _| !view.waiting())
        .await;
    fs::create_dir(&build).unwrap();
    fs::create_dir(&debug).unwrap();
    fs::write(debug.join("new.o"), "").unwrap();
    shows(&view, cx, &["new.o"]).await;
}
