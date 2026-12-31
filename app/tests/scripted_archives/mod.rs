use nova_files_archives_api as archives_api;
use nova_files_open_api as open_api;

use super::*;

fn holding<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
    seven: bool,
) -> (Entity<MainWindow>, &'a mut VisualTestContext, Core) {
    cx.update(nova_files_window::bind_window_keys);
    let (view, cx, mut core) = window(cx);
    list(&mut core, names);
    core.send(archives_api::Event::Formats { seven });
    cx.run_until_parked();
    (view, cx, core)
}

fn list(core: &mut Core, names: &[&str]) {
    let (id, path) = core.next_listing().unwrap();
    let entries = names
        .iter()
        .zip(0..)
        .map(|(name, index)| Entry {
            id: EntryId(index),
            name: name.into(),
            kind: EntryKind::File,
        })
        .collect();
    core.send(Event::FolderListed(Listing {
        id,
        path,
        entries,
        folders: None,
    }));
}

fn handed_to_apps(core: &mut Core) -> Vec<PathBuf> {
    core.sent::<open_api::Command>()
        .into_iter()
        .filter_map(|command| match command {
            open_api::Command::OpenFile { path, .. } => Some(path),
            open_api::Command::OpenWith(_) | open_api::Command::OpenTerminal { .. } => None,
        })
        .collect()
}

#[gpui::test]
fn a_7z_opens_inside_only_with_7_zip_installed(cx: &mut TestAppContext) {
    let archive = Path::new(SHOWN).join("a.7z");
    let (_view, cx, mut core) = holding(cx, &["a.7z"], false);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(handed_to_apps(&mut core), std::slice::from_ref(&archive));

    core.send(archives_api::Event::Formats { seven: true });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(core.next_listing().map(|(_, path)| path), Some(archive));
}

#[gpui::test]
fn an_archive_that_cannot_be_listed_goes_to_its_app(cx: &mut TestAppContext) {
    let archive = Path::new(SHOWN).join("a.zip");
    let (view, cx, mut core) = holding(cx, &["a.zip"], false);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    let (id, path) = core.next_listing().unwrap();
    assert_eq!(path, archive);

    core.refuse(id, &path);
    cx.run_until_parked();
    assert_eq!(handed_to_apps(&mut core), [archive]);
    view.read_with(cx, |view, _| {
        assert_eq!(view.folder(), Some(Path::new(SHOWN)));
    });
}

#[gpui::test]
fn an_archive_inside_an_archive_goes_to_its_app(cx: &mut TestAppContext) {
    let archive = Path::new(SHOWN).join("a.zip");
    let (_view, cx, mut core) = holding(cx, &["a.zip"], false);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    list(&mut core, &["inner.zip"]);
    core.send(archives_api::Event::ArchiveOf {
        folder: archive.clone(),
        archive: Some(archive.clone()),
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(handed_to_apps(&mut core), [archive.join("inner.zip")]);
}

#[gpui::test]
fn several_archives_open_in_tabs_of_their_own(cx: &mut TestAppContext) {
    let (view, cx, mut core) = holding(cx, &["a.zip", "b.zip"], false);
    cx.simulate_keystrokes("down shift-down enter");
    cx.run_until_parked();

    assert_eq!(handed_to_apps(&mut core), Vec::<PathBuf>::new());
    assert_eq!(view.read_with(cx, |view, _| view.tab_count()), 3);
}

#[gpui::test]
fn going_inside_an_archive_leaves_what_was_opening(cx: &mut TestAppContext) {
    let (view, cx, _core) = holding(cx, &["a.zip"], false);
    let (left, _hearing) = times_left(&view, cx);

    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(left.get(), 1);
}
