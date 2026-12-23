use super::*;

fn searched(view: &Entity<MainWindow>, cx: &VisualTestContext) -> String {
    let search = view
        .read_with(cx, |view, _| {
            view.part::<nova_files_search_ui::SearchPart>()
        })
        .unwrap();
    search.read_with(cx, nova_files_search_ui::SearchPart::query)
}

fn deep_tree() -> TempFolder {
    let tree = picker_tree();
    fs::write(tree.path().join("Projects/nova/deep.txt"), "").unwrap();
    tree
}

async fn search_for(view: &Entity<MainWindow>, cx: &mut VisualTestContext, query: &str) {
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input(query);
    view.condition::<WindowEvent>(cx, |view, _| {
        view.searching() && view.entry_names().len() == 1
    })
    .await;
}

#[gpui::test]
async fn ctrl_f_searches_and_a_found_file_is_picked_where_it_is(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    search_for(&view, cx, "deep").await;
    assert_eq!(name(&view, cx).as_deref(), Some(""));

    click(cx, "entry-0");
    assert_eq!(name(&view, cx).as_deref(), Some("deep.txt"));
    click(cx, "pick-accept");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().join("Projects/nova/deep.txt")))
    );
}

#[gpui::test]
async fn a_click_puts_the_caret_in_the_search_box(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "search-open");
    cx.simulate_input("deep");
    view.condition::<WindowEvent>(cx, |view, _| {
        view.searching() && view.entry_names() == ["deep.txt"]
    })
    .await;
    assert_eq!(name(&view, cx).as_deref(), Some(""));
}

fn search_open(cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    assert_ne!(
        cx.debug_bounds("search-box").is_some(),
        cx.debug_bounds("search-open").is_some()
    );
    cx.debug_bounds("search-box").is_some()
}

#[gpui::test]
async fn search_gives_its_room_to_the_path_until_it_is_used(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    assert!(!search_open(cx));
    let wide = cx.debug_bounds("path").unwrap().size.width;

    click(cx, "search-open");
    assert!(search_open(cx));
    assert!(cx.debug_bounds("path").unwrap().size.width < wide);
    cx.simulate_keystrokes("escape");
    assert!(!search_open(cx));

    click(cx, "search-open");
    assert!(search_open(cx));
    click(cx, "entry-1");
    assert!(!search_open(cx));

    click(cx, "search-open");
    cx.simulate_input("deep");
    view.condition::<WindowEvent>(cx, |view, _| view.entry_names() == ["deep.txt"])
        .await;
    click(cx, "entry-0");
    assert!(search_open(cx));
}

#[gpui::test]
async fn a_press_on_the_path_works_while_the_empty_search_is_open(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let nova = tree.path().join("Projects/nova");
    let (view, cx, _answers) = picker(cx, &tree, &nova, FILES).await;
    cx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(600.0)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("crumb-more").is_none());

    click(cx, "search-open");
    cx.run_until_parked();
    click(cx, "crumb-more");
    cx.run_until_parked();
    assert!(cx.debug_bounds("path-menu").is_some());
    assert!(!search_open(cx));
    click(cx, "crumb-more");
    cx.run_until_parked();
    assert!(cx.debug_bounds("path-menu").is_none());

    click(cx, "search-open");
    click(cx, "path-fill");
    cx.run_until_parked();
    let field = view.read_with(cx, MainWindow::path_field).unwrap();
    cx.simulate_input("typed");
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "typed"
    );
}

#[gpui::test]
async fn leaving_a_search_for_a_folder_closes_its_box(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let nova = tree.path().join("Projects/nova");
    let (view, cx, _answers) = picker(cx, &tree, &nova, FILES).await;
    search_for(&view, cx, "deep").await;
    assert!(search_open(cx));
    view.update(cx, |view, _| view.open(tree.path()));
    wait_for_folder(&view, cx, tree.path()).await;
    assert!(!search_open(cx));
}

#[gpui::test]
async fn a_double_click_on_a_found_file_picks_it(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FILES).await;
    search_for(&view, cx, "deep").await;

    double_click(cx, "entry-0");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().join("Projects/nova/deep.txt")))
    );
}

#[gpui::test]
async fn saving_over_a_found_file_goes_to_its_folder_first(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    search_for(&view, cx, "deep").await;

    click(cx, "entry-0");
    click(cx, "pick-accept");
    let folder = tree.path().join("Projects/nova");
    wait_for_folder(&view, cx, &folder).await;
    wait_for_name(&view, cx, "deep.txt").await;
    assert!(!view.read_with(cx, |view, _| view.searching()));
    assert!(answers.try_recv().is_err());

    click(cx, "pick-accept");
    assert_eq!(asked(&view, cx).await, Some(OsString::from("deep (2).txt")));
}

#[gpui::test]
async fn a_name_typed_while_searching_saves_in_the_folder_searched_from(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    search_for(&view, cx, "deep").await;

    click(cx, "pick-accept");
    view.condition::<WindowEvent>(cx, |view, _| !view.searching())
        .await;
    wait_for_folder(&view, cx, tree.path()).await;
    wait_for_name(&view, cx, "report.txt").await;
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn saving_over_a_found_file_keeps_its_name_byte_for_byte(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let found = OsString::from_vec(b"deep\xe9.txt".to_vec());
    let folder = tree.path().join("Projects/nova");
    fs::write(folder.join(&found), "").unwrap();
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    search_for(&view, cx, "deep").await;

    click(cx, "entry-0");
    click(cx, "pick-accept");
    wait_for_folder(&view, cx, &folder).await;
    view.condition::<WindowEvent>(cx, |view, _| !view.searching())
        .await;
    click(cx, "pick-accept");
    assert!(asked(&view, cx).await.is_some());
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn typing_in_an_open_picker_searches(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    cx.simulate_input("deep");
    view.condition::<WindowEvent>(cx, |view, _| {
        view.searching() && view.entry_names() == ["deep.txt"]
    })
    .await;
    assert_eq!(name(&view, cx).as_deref(), Some(""));
}

#[gpui::test]
async fn typing_after_a_click_on_a_file_searches(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FILES).await;
    click(cx, "entry-1");
    assert_eq!(name(&view, cx).as_deref(), Some("notes (2).txt"));
    cx.simulate_input("deep");
    view.condition::<WindowEvent>(cx, |view, _| view.searching())
        .await;
}

#[gpui::test]
async fn a_typed_path_still_goes_to_the_name_box(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    cx.simulate_input("~/Projects");
    assert_eq!(name(&view, cx).as_deref(), Some("~/Projects"));
    assert!(!view.read_with(cx, |view, _| view.searching()));
}

#[gpui::test]
async fn typing_in_a_save_picker_names_the_file(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, _answers) = picker(cx, &tree, tree.path(), save("report.txt")).await;
    cx.simulate_input("plan");
    assert_eq!(name(&view, cx).as_deref(), Some("plan.txt"));
    assert!(!view.read_with(cx, |view, _| view.searching()));
}

#[gpui::test]
async fn a_typed_name_that_matches_nothing_still_lets_a_folder_be_picked(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (_view, cx, answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    click(cx, "pick-name");
    cx.simulate_input("nothing here");
    click(cx, "entry-0");
    click(cx, "pick-accept");
    assert_eq!(
        answers.try_recv().ok(),
        Some(picked(tree.path().join("Projects")))
    );
}

#[gpui::test]
async fn a_typed_name_that_matches_nothing_picks_nothing_on_its_own(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (_view, cx, answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    click(cx, "pick-name");
    cx.simulate_input("Projcts");
    cx.simulate_keystrokes("enter");
    assert!(answers.try_recv().is_err());
}

#[gpui::test]
async fn escape_leaves_the_search_before_the_picker(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = deep_tree();
    let (view, cx, answers) = picker(cx, &tree, &tree.path().join("Projects"), FILES).await;
    cx.simulate_input("deep");
    view.condition::<WindowEvent>(cx, |view, _| view.entry_names() == ["deep.txt"])
        .await;
    cx.simulate_keystrokes("enter");
    wait_for_name(&view, cx, "deep.txt").await;

    cx.simulate_keystrokes("escape");
    view.condition::<WindowEvent>(cx, |view, _| !view.searching() && !view.waiting())
        .await;
    wait_for_name(&view, cx, "").await;
    assert_eq!(searched(&view, cx), "");
    assert!(answers.try_recv().is_err());

    cx.simulate_keystrokes("escape");
    assert_eq!(answers.try_recv(), Ok(PickAnswer::Cancelled));
}

#[gpui::test]
async fn a_click_anywhere_on_a_found_folder_selects_it(cx: &mut TestAppContext) {
    let _watchdog = Watchdog::start();
    let tree = picker_tree();
    let invoices = tree.path().join("Projects/invoices");
    fs::create_dir(&invoices).unwrap();
    let (view, cx, answers) = picker(cx, &tree, tree.path(), FOLDERS).await;
    cx.simulate_input("invoices");
    view.condition::<WindowEvent>(cx, |view, _| view.entry_names() == ["invoices"])
        .await;
    assert!(cx.debug_bounds("folder-0").is_none());
    click(cx, "entry-0");
    click(cx, "pick-accept");
    assert_eq!(answers.try_recv().ok(), Some(picked(invoices)));
}
