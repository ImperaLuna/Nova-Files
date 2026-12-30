use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use gpui::{Pixels, SharedString};

use crate::assets::Icon;
use crate::location::{Location, PageRef};
use crate::published::KnownFolders;
use crate::rules::{FolderName, FolderRoot};

const ROOT_FOLDER: &str = "/";
const HOME_LABEL: &str = "Home";
const COMPUTER_LABEL: &str = "Computer";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub opens: Option<Location>,
    pub label: SharedString,
    pub icon: Icon,
    pub shows_icon: bool,
    pub here: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCrumbs {
    pub folder: PathBuf,
    pub icon: Icon,
    pub item: bool,
}

impl Crumb {
    const fn new(path: PathBuf, label: SharedString, icon: Icon) -> Self {
        Self {
            opens: Some(Location::Folder(path)),
            label,
            icon,
            shows_icon: false,
            here: false,
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.opens.as_ref().and_then(Location::folder)
    }
}

pub fn under_home<'a>(folder: &'a Path, home: &Path) -> Option<&'a Path> {
    if !home.has_root() || home.parent().is_none() {
        return None;
    }
    folder.strip_prefix(home).ok()
}

pub fn crumbs(folder: &Path, home: &Path, known: &KnownFolders) -> Vec<Crumb> {
    let (root, crumbs) = if under_home(folder, home).is_some() {
        let crumb = Crumb::new(home.to_path_buf(), HOME_LABEL.into(), Icon::Home);
        (home, vec![crumb])
    } else {
        let root = Path::new(ROOT_FOLDER);
        let crumb = Crumb::new(root.to_path_buf(), COMPUTER_LABEL.into(), Icon::Drive);
        (root, vec![crumb])
    };
    down_to(folder, root, crumbs, known)
}

pub fn rooted(folder: &Path, root: FolderRoot, known: &KnownFolders) -> Vec<Crumb> {
    let within = root.within.map(|(label, opens)| Crumb {
        opens,
        label,
        icon: root.icon,
        shows_icon: false,
        here: false,
    });
    let at = Crumb::new(root.at.clone(), root.label, root.icon);
    let crumbs = within.into_iter().chain([at]).collect();
    down_to(folder, &root.at, crumbs, known)
}

fn down_to(folder: &Path, root: &Path, mut crumbs: Vec<Crumb>, known: &KnownFolders) -> Vec<Crumb> {
    let mut path = root.to_path_buf();
    let below = folder.strip_prefix(root).unwrap_or(folder);
    for part in below.components() {
        let Component::Normal(name) = part else {
            continue;
        };
        path.push(name);
        let icon = known.icon_at(&path);
        let label = name.to_string_lossy().into_owned().into();
        crumbs.push(Crumb::new(path.clone(), label, icon));
    }
    if let Some(root) = crumbs.first_mut() {
        root.shows_icon = true;
    }
    if let Some(here) = crumbs.last_mut() {
        here.shows_icon = true;
        here.here = true;
    }
    crumbs
}

pub fn named(folder: &Path, named: FolderName) -> Vec<Crumb> {
    vec![Crumb {
        opens: Some(Location::Folder(folder.to_path_buf())),
        label: named.label,
        icon: named.icon,
        shows_icon: true,
        here: true,
    }]
}

pub fn page_crumbs(page: &PageRef, home: &Path, known: &KnownFolders) -> Vec<Crumb> {
    let Some(shown) = page.crumbs() else {
        return Vec::new();
    };
    let mut crumbs = crumbs(&shown.folder, home, known);
    if let Some(last) = crumbs.last_mut() {
        last.icon = shown.icon;
        if shown.item {
            last.opens = None;
        }
    }
    crumbs
}

fn folded(widths: &[Pixels], more: Pixels, room: Pixels) -> Range<usize> {
    let all: Pixels = widths.iter().copied().sum();
    let last = widths.len().saturating_sub(1);
    if all <= room || last == 0 {
        return 0..0;
    }
    let mut left = all + more;
    for (index, width) in widths.iter().enumerate().take(last).skip(1) {
        left -= *width;
        if left <= room {
            return 1..index + 1;
        }
    }
    0..last
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Space {
    pub(super) width: Pixels,
    pub(super) gap: Pixels,
    pub(super) least_gap: Pixels,
    pub(super) here_min: Pixels,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fitted {
    pub(super) hidden: Range<usize>,
    pub(super) shows_more: bool,
    pub(super) end: Pixels,
}

pub(super) fn fitted(
    widths: &[Pixels],
    more: Pixels,
    space: Space,
    held: Option<Range<usize>>,
) -> Fitted {
    let end = space.width - space.gap;
    let hidden = held
        .filter(|held| folded_width(widths, more, held) <= end)
        .unwrap_or_else(|| folded(widths, more, end));
    let shows_more = !hidden.is_empty();
    let here = widths.last().copied().unwrap_or_default();
    let wanted = here.min(space.here_min);
    let before = if shows_more { more } else { Pixels::ZERO };
    let alone = hidden.start == 0 && hidden.end + 1 == widths.len();
    if !alone || end - before >= wanted {
        return Fitted {
            hidden,
            shows_more,
            end,
        };
    }
    let end = space.width - space.least_gap;
    Fitted {
        hidden,
        shows_more: shows_more && end - before >= wanted,
        end,
    }
}

fn folded_width(widths: &[Pixels], more: Pixels, hidden: &Range<usize>) -> Pixels {
    let shown = widths
        .iter()
        .enumerate()
        .filter(|(index, _)| !hidden.contains(index))
        .map(|(_, width)| *width)
        .sum::<Pixels>();
    shown + more
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;
    use crate::published::KnownFolder;

    const HOME: &str = "/home/me";

    fn of(folder: &Path) -> Vec<Crumb> {
        crumbs(folder, Path::new(HOME), &KnownFolders::default())
    }

    fn labels(crumbs: &[Crumb]) -> Vec<&str> {
        crumbs.iter().map(|crumb| crumb.label.as_ref()).collect()
    }

    #[test]
    fn a_folder_under_home_starts_at_home() {
        let found = of(Path::new("/home/me/Projects/nova"));
        assert_eq!(labels(&found), ["Home", "Projects", "nova"]);
        assert_eq!(found[0].icon, Icon::Home);
        assert_eq!(found[0].folder(), Some(Path::new(HOME)));
        assert_eq!(found[2].folder(), Some(Path::new("/home/me/Projects/nova")));
        assert_eq!(found[2].icon, Icon::Folder);
    }

    #[test]
    fn only_the_root_and_the_folder_on_screen_show_their_icons() {
        let found = of(Path::new("/home/me/Projects/nova"));
        let shown: Vec<bool> = found.iter().map(|crumb| crumb.shows_icon).collect();
        assert_eq!(shown, [true, false, true]);
        let here: Vec<bool> = found.iter().map(|crumb| crumb.here).collect();
        assert_eq!(here, [false, false, true]);
    }

    #[test]
    fn home_itself_is_one_crumb_that_is_both_root_and_here() {
        let found = of(Path::new(HOME));
        assert_eq!(labels(&found), ["Home"]);
        assert!(found[0].shows_icon && found[0].here);
    }

    #[test]
    fn a_folder_elsewhere_starts_at_computer() {
        let found = of(Path::new("/etc/nixos"));
        assert_eq!(labels(&found), ["Computer", "etc", "nixos"]);
        assert_eq!(found[0].folder(), Some(Path::new("/")));
        assert_eq!(found[0].icon, Icon::Drive);
        assert_eq!(found[1].folder(), Some(Path::new("/etc")));
        assert_eq!(labels(&of(Path::new("/"))), ["Computer"]);
    }

    #[test]
    fn a_name_only_sharing_homes_start_is_not_under_home() {
        let found = of(Path::new("/home/meg"));
        assert_eq!(labels(&found), ["Computer", "home", "meg"]);
    }

    #[test]
    fn a_home_at_the_root_is_no_home() {
        let found = crumbs(Path::new("/etc"), Path::new("/"), &KnownFolders::default());
        assert_eq!(labels(&found), ["Computer", "etc"]);
        assert_eq!(under_home(Path::new("/etc"), Path::new("/")), None);
        assert_eq!(
            under_home(Path::new("/home/me/a"), Path::new("/home/me")),
            Some(Path::new("a"))
        );
    }

    #[test]
    fn a_relative_home_is_never_a_root() {
        let found = crumbs(Path::new("me/a"), Path::new("me"), &KnownFolders::default());
        assert_eq!(labels(&found), ["Computer", "me", "a"]);
    }

    #[test]
    fn a_known_folder_takes_its_icon() {
        let known = KnownFolders::new([KnownFolder {
            path: PathBuf::from("/home/me/Dokumente"),
            name: "Dokumente".into(),
            icon: Icon::Documents,
        }]);
        let folder = Path::new("/home/me/Dokumente/a");
        let found = crumbs(folder, Path::new(HOME), &known);
        assert_eq!(found[1].icon, Icon::Documents);
        assert_eq!(found[2].icon, Icon::Folder);
    }

    #[test]
    fn a_name_that_is_not_utf8_still_shows() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let folder = Path::new("/tmp").join(OsStr::from_bytes(b"caf\xe9"));
        let found = of(&folder);
        assert_eq!(labels(&found), ["Computer", "tmp", "caf\u{FFFD}"]);
        assert_eq!(found[2].folder(), Some(folder.as_path()));
    }

    #[test]
    fn a_folder_under_a_root_of_its_own_starts_there() {
        let root = FolderRoot {
            at: PathBuf::from("/run/net/media"),
            label: "media".into(),
            icon: Icon::Network,
            within: Some(("nas".into(), Some(Location::start()))),
            address: "smb://nas/media".to_owned(),
        };
        let folder = Path::new("/run/net/media/Films");
        assert_eq!(root.address_of(folder), "smb://nas/media/Films");
        assert_eq!(
            root.address_of(Path::new("/run/net/media/100%")),
            "smb://nas/media/100%25"
        );
        let found = rooted(folder, root, &KnownFolders::default());
        assert_eq!(labels(&found), ["nas", "media", "Films"]);
        assert_eq!(found[0].opens, Some(Location::start()));
        assert_eq!(found[1].folder(), Some(Path::new("/run/net/media")));
        assert_eq!(found[2].folder(), Some(folder));
        let shown: Vec<bool> = found.iter().map(|crumb| crumb.shows_icon).collect();
        assert_eq!(shown, [true, false, true]);
    }

    const WIDTHS: [Pixels; 5] = [px(60.0), px(80.0), px(90.0), px(40.0), px(70.0)];
    const MORE: Pixels = px(30.0);

    #[test]
    fn a_path_with_room_shows_every_folder() {
        assert_eq!(folded(&WIDTHS, MORE, px(340.0)), 0..0);
        assert_eq!(folded(&[], MORE, px(10.0)), 0..0);
        assert_eq!(folded(&[px(60.0)], MORE, px(10.0)), 0..0);
    }

    #[test]
    fn the_folders_after_the_first_fold_one_by_one() {
        assert_eq!(folded(&WIDTHS, MORE, px(339.0)), 1..2);
        assert_eq!(folded(&WIDTHS, MORE, px(290.0)), 1..2);
        assert_eq!(folded(&WIDTHS, MORE, px(289.0)), 1..3);
        assert_eq!(folded(&WIDTHS, MORE, px(160.0)), 1..4);
    }

    fn space(width: f32) -> Space {
        Space {
            width: px(width),
            gap: px(40.0),
            least_gap: px(10.0),
            here_min: px(60.0),
        }
    }

    #[test]
    fn the_last_folder_takes_the_gap_then_the_fold_before_it_shrinks() {
        let shown = |width| {
            let fitted = fitted(&WIDTHS, MORE, space(width), None);
            (fitted.hidden, fitted.shows_more, fitted.end)
        };
        assert_eq!(shown(380.0), (0..0, false, px(340.0)));
        assert_eq!(shown(200.0), (1..4, true, px(160.0)));
        assert_eq!(shown(130.0), (0..4, true, px(90.0)));
        assert_eq!(shown(129.0), (0..4, true, px(119.0)));
        assert_eq!(shown(100.0), (0..4, true, px(90.0)));
        assert_eq!(shown(99.0), (0..4, false, px(89.0)));
    }

    #[test]
    fn an_open_fold_stays_while_it_has_room() {
        let held = |width| fitted(&WIDTHS, MORE, space(width), Some(1..3)).hidden;
        assert_eq!(held(500.0), 1..3);
        assert_eq!(held(240.0), 1..3);
        assert_eq!(held(239.0), 1..4);
    }

    #[test]
    fn the_first_folds_too_when_only_the_last_has_room() {
        assert_eq!(folded(&WIDTHS, MORE, px(159.0)), 0..4);
        assert_eq!(folded(&[px(60.0), px(70.0)], MORE, px(100.0)), 0..1);
    }
}
