use super::*;

impl Core {
    pub fn tree_listing(&mut self) -> (ListingId, PathBuf) {
        while self.try_recv().is_some() {}
        assert!(!self.tree_listings.is_empty(), "the tree asked for nothing");
        self.tree_listings.remove(0)
    }

    fn send_to_tree(&self, event: Event) {
        let (_, events) = self.tree.as_ref().unwrap();
        events.deliver(event).unwrap();
    }
}

pub fn folders(names: &[&str]) -> Arc<[Entry]> {
    names
        .iter()
        .zip(0..)
        .map(|(name, index)| Entry {
            id: EntryId(index),
            name: (*name).into(),
            kind: EntryKind::Folder,
        })
        .collect()
}

fn tree_opened(cx: &mut TestAppContext) -> (Entity<MainWindow>, &mut VisualTestContext, Core) {
    let (view, cx, mut core) = window(cx);
    let (id, path) = core.next_listing().unwrap();
    core.send(Event::FolderListed(Listing {
        id,
        path,
        entries: folders(&["a", "b"]),
        folders: None,
    }));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        tree_part(view).update(cx, |tree, cx| tree.toggle(Path::new(SHOWN), cx));
    });
    cx.run_until_parked();
    (view, cx, core)
}

fn shows(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(selector).is_some()
}

#[gpui::test]
fn the_tree_takes_only_the_listing_it_asked_for(cx: &mut TestAppContext) {
    let (view, cx, mut core) = tree_opened(cx);
    let (id, path) = core.tree_listing();
    assert_eq!(path, Path::new(SHOWN));
    assert!(shows(cx, "tree-2"), "a and b under the root");
    let settled = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| tree_part(view).read(cx).settled())
    };
    assert!(!settled(cx), "the tree waits on its listing");

    core.send_to_tree(Event::FolderListed(Listing {
        id: ListingId(id.0 + 1),
        path: path.clone(),
        entries: folders(&["c"]),
        folders: None,
    }));
    assert!(shows(cx, "tree-2"), "an answer to another ask is dropped");
    assert!(!settled(cx));

    core.send_to_tree(Event::FolderListed(Listing {
        id,
        path,
        entries: folders(&["c"]),
        folders: None,
    }));
    assert!(shows(cx, "tree-1"));
    assert!(!shows(cx, "tree-2"), "c alone under the root");
    assert!(settled(cx));
}

#[gpui::test]
fn a_folder_the_tree_couldnt_read_loses_its_arrow(cx: &mut TestAppContext) {
    let (view, cx, mut core) = tree_opened(cx);
    let (root_id, path) = core.tree_listing();
    core.send_to_tree(Event::FolderListed(Listing {
        id: root_id,
        path,
        entries: folders(&["a", "b"]),
        folders: None,
    }));
    cx.run_until_parked();
    let a = Path::new(SHOWN).join("a");
    view.update(cx, |view, cx| {
        tree_part(view).update(cx, |tree, cx| tree.toggle(&a, cx));
    });
    let (id, path) = core.tree_listing();
    assert_eq!(path, a);
    assert_ne!(id, root_id, "each ask has an id of its own");

    core.send_to_tree(Event::FolderUnreadable {
        id: ListingId(id.0 + 1),
        path: path.clone(),
        reason: Unreadable::Missing,
    });
    assert!(
        shows(cx, "tree-1-expander"),
        "a refusal of another ask is dropped"
    );

    core.send_to_tree(Event::FolderUnreadable {
        id,
        path,
        reason: Unreadable::Missing,
    });
    assert!(!shows(cx, "tree-1-expander"));
}

#[gpui::test]
fn a_click_just_right_of_the_arrow_still_opens_the_branch(cx: &mut TestAppContext) {
    let (_view, cx, mut core) = tree_opened(cx);
    let (root_id, path) = core.tree_listing();
    core.send_to_tree(Event::FolderListed(Listing {
        id: root_id,
        path,
        entries: folders(&["a", "b"]),
        folders: None,
    }));
    cx.run_until_parked();
    let arrow = cx.debug_bounds("tree-1-expander").unwrap();
    let past_old_arrow = point(arrow.left() + px(25.0), arrow.center().y);
    cx.simulate_click(past_old_arrow, gpui::Modifiers::none());
    cx.run_until_parked();
    let (_, asked) = core.tree_listing();
    assert_eq!(asked, Path::new(SHOWN).join("a"));
}

#[gpui::test]
fn a_folder_narrowed_to_a_name_keeps_the_others_in_the_tree(cx: &mut TestAppContext) {
    let (_view, cx, mut core) = tree_opened(cx);
    let (id, path) = core.tree_listing();
    core.send_to_tree(Event::FolderListed(Listing {
        id,
        path,
        entries: folders(&["a", "b"]),
        folders: None,
    }));
    cx.run_until_parked();
    cx.simulate_input("b");
    cx.run_until_parked();
    let (id, path) = core.next_listing().unwrap();
    core.send(Event::FolderListed(Listing {
        id,
        path,
        entries: folders(&["b"]),
        folders: None,
    }));
    assert!(shows(cx, "tree-2"), "a and b are both still there");
}
