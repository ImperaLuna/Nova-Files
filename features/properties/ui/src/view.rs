mod access;
mod opens_with;

use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use nova_files_api::{EntryKind, IconKind};
use nova_files_drives_api::KnownDrives;
use nova_files_properties_api::{PathKind, Properties, Size};
use nova_files_shell::Published;
use nova_files_shell::assets::Icon;
use nova_files_shell::format::{self, ITEM, ITEMS};
use nova_files_shell::kind::{built_in, glyph_of, icon_kind};
use nova_files_shell::paths::{HOME, name_of, name_os, where_is};
use nova_files_shell::theme::{Colors, radius, size, start, text};
use nova_files_shell::widgets::{FAN_ENTRIES, fan, icon, space_bar as bar, titles};
use nova_files_start_api::Peeked;

use crate::PropertiesPart;

const MODIFIED_LABEL: &str = "Modified";
const CREATED_LABEL: &str = "Created";
const OPENED_LABEL: &str = "Opened";
const LINK_LABEL: &str = "Link";
const SPECIAL_LABEL: &str = "Special file";
const FILE_LABEL: &str = "File";
const SEPARATOR: &str = " · ";
const FILE_WORD: &str = "file";
const FILES_WORD: &str = "files";
const FOLDER_WORD: &str = "folder";
const FOLDERS_WORD: &str = "folders";
const GROUP: usize = 3;
const LIST_GAP: &str = ", ";

pub fn page(part: &PropertiesPart, cx: &Context<PropertiesPart>) -> AnyElement {
    let colors = Colors::of(cx);
    let read = part.page().map(crate::Page::read).unwrap_or_default();
    div()
        .id("properties")
        .debug_selector(|| "properties".to_owned())
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .rounded_tl(radius::SHEET)
        .child(
            div()
                .mx_auto()
                .w_full()
                .max_w(start::MAX_WIDTH)
                .pt(start::PAD_TOP)
                .px(start::PAD_SIDE)
                .flex()
                .flex_col()
                .gap(start::GROUP_GAP)
                .when(!read.is_empty(), |column| {
                    column.child(about(part, &read, &colors, cx))
                })
                .children(match &read[..] {
                    [one] => opens_with::card(part, one, cx),
                    _ => None,
                })
                .when(!read.is_empty(), |column| {
                    column.child(access::card(part, &read, cx))
                }),
        )
        .into_any_element()
}

fn about(part: &PropertiesPart, read: &[Arc<Properties>], colors: &Colors, cx: &App) -> AnyElement {
    let head = match read {
        [one] => icon(lone_glyph(one), start::HERO_ICON, lone_tint(one, colors)).into_any_element(),
        many => div()
            .flex_none()
            .w(fan_width())
            .child(fan(peeked(many).iter().map(|peeked| peeked.kind), colors))
            .into_any_element(),
    };
    let top = top_card(head, part.top_of(read, cx), colors);
    let dates = match read {
        [one] => date_cards(one, colors),
        _ => None,
    };
    div()
        .flex()
        .flex_col()
        .gap(size::GAP)
        .child(top)
        .children(dates)
        .into_any_element()
}

impl PropertiesPart {
    pub fn top(&self, cx: &App) -> Option<TopFacts> {
        let read = self.page()?.read();
        (!read.is_empty()).then(|| self.top_of(&read, cx))
    }

    pub fn titles(&self, cx: &App) -> Option<(String, String)> {
        self.top(cx).map(|top| (top.name, top.line))
    }

    fn top_of(&self, read: &[Arc<Properties>], cx: &App) -> TopFacts {
        let home = &self.host.home;
        let measured = self.measured().map(|measure| measure.shown());
        let amount = measured.map(|size| format::size(size.bytes));
        match read {
            [one] if one.kind == PathKind::Folder => TopFacts {
                name: name_of(&one.path),
                line: folder_line(&where_is(&one.path, home), measured),
                amount,
                has_bar: true,
                share: measured.and_then(|size| share_of_drive(&one.path, size, cx)),
            },
            [one] => TopFacts {
                name: name_of(&one.path),
                line: lone_line(one, home),
                amount: Some(format::size(one.bytes)),
                has_bar: false,
                share: None,
            },
            many => TopFacts {
                name: format::count(many.len(), ITEM, ITEMS),
                line: self.several_line(many),
                amount,
                has_bar: false,
                share: None,
            },
        }
    }

    fn several_line(&self, read: &[Arc<Properties>]) -> String {
        let folders = read
            .iter()
            .filter(|one| one.kind == PathKind::Folder)
            .count();
        let count = quiet_count(folders, read.len() - folders);
        match self.shown_page().and_then(crate::PropertiesPage::folder) {
            Some(folder) => format!("{count}{SEPARATOR}{}", short_path(folder, &self.host.home)),
            None => count,
        }
    }

    pub fn icon(&self) -> Option<Icon> {
        match &self.page()?.read()[..] {
            [one] if one.kind != PathKind::Folder => Some(lone_glyph(one)),
            _ => None,
        }
    }
}

fn share_of_drive(path: &Path, size: Size, cx: &App) -> Option<f32> {
    let space = Published::<KnownDrives>::get(cx)?.space_holding(path)?;
    share(size.on_disk, space.total)
}

fn quiet_count(folders: usize, files: usize) -> String {
    let mut parts = Vec::new();
    if folders > 0 {
        parts.push(format::count(folders, FOLDER_WORD, FOLDERS_WORD));
    }
    if files > 0 {
        parts.push(format::count(files, FILE_WORD, FILES_WORD));
    }
    parts.join(LIST_GAP)
}

fn short_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => HOME.to_owned(),
        Ok(rest) => format!("{HOME}/{}", rest.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopFacts {
    pub name: String,
    pub line: String,
    pub amount: Option<String>,
    pub has_bar: bool,
    pub share: Option<f32>,
}

fn top_card(head: AnyElement, top: TopFacts, colors: &Colors) -> AnyElement {
    let row = div()
        .flex()
        .items_center()
        .gap(start::HERO_HEAD_GAP)
        .min_w_0()
        .child(head)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(titles(top.name, top.line, text::HERO_NAME, colors)),
        )
        .when_some(top.amount, |head, amount| {
            head.child(
                div()
                    .flex_none()
                    .text_size(text::PERCENT)
                    .font_weight(text::STRONG_WEIGHT)
                    .text_color(colors.text)
                    .child(amount),
            )
        });
    div()
        .debug_selector(|| "properties-top".to_owned())
        .flex()
        .flex_col()
        .gap(start::HERO_GAP)
        .min_w_0()
        .p(start::HERO_PAD)
        .rounded(radius::CARD)
        .bg(colors.raised)
        .child(row)
        .when(top.has_bar, |card| {
            card.child(bar(top.share, colors.folder, colors))
        })
        .into_any_element()
}

fn folder_line(place: &str, measured: Option<Size>) -> String {
    let Some(size) = measured else {
        return place.to_owned();
    };
    let held = format!(
        "{}, {}",
        counted(size.files, FILE_WORD, FILES_WORD),
        counted(size.folders.saturating_sub(1), FOLDER_WORD, FOLDERS_WORD),
    );
    if place.is_empty() {
        held
    } else {
        format!("{place}{SEPARATOR}{held}")
    }
}

fn counted(number: u64, one: &str, many: &str) -> String {
    let word = if number == 1 { one } else { many };
    format!("{} {word}", grouped(number))
}

fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(GROUP) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn share(part: u64, total: u64) -> Option<f32> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a bar's share needs no more than f32 holds"
    )]
    let ratio = (total > 0).then(|| (part as f32 / total as f32).min(1.0));
    ratio
}

fn date_cards(one: &Properties, colors: &Colors) -> Option<AnyElement> {
    let cards: Vec<AnyElement> = dates(one)
        .into_iter()
        .enumerate()
        .map(|(index, (date, label))| {
            div()
                .debug_selector(move || format!("properties-date-{index}"))
                .flex_1()
                .min_w_0()
                .p(start::CARD_PAD)
                .rounded(radius::CARD)
                .bg(colors.raised)
                .child(titles(date, label.to_owned(), text::CARD_NAME, colors))
                .into_any_element()
        })
        .collect();
    (!cards.is_empty()).then(|| {
        div()
            .flex()
            .gap(size::GAP)
            .children(cards)
            .into_any_element()
    })
}

fn dates(one: &Properties) -> Vec<(String, &'static str)> {
    [
        (one.modified, MODIFIED_LABEL),
        (one.created, CREATED_LABEL),
        (one.accessed, OPENED_LABEL),
    ]
    .into_iter()
    .filter_map(|(time, label)| shown_date(time).map(|date| (date, label)))
    .collect()
}

fn shown_date(time: Option<SystemTime>) -> Option<String> {
    time.map(format::modified).filter(|date| !date.is_empty())
}

fn lone_kind(one: &Properties) -> IconKind {
    match one.kind {
        PathKind::Folder => IconKind::Folder,
        PathKind::File => icon_kind(name_os(&one.path), EntryKind::File),
        PathKind::Link { .. } | PathKind::Special => IconKind::File,
    }
}

pub fn lone_glyph(one: &Properties) -> Icon {
    glyph_of(lone_kind(one))
}

fn lone_tint(one: &Properties, colors: &Colors) -> gpui::Rgba {
    built_in(lone_kind(one), colors).1
}

fn lone_line(one: &Properties, home: &Path) -> String {
    let place = where_is(&one.path, home);
    let what = match one.kind {
        PathKind::Folder => return place,
        PathKind::File => file_kind(name_os(&one.path)),
        PathKind::Link { .. } => LINK_LABEL.to_owned(),
        PathKind::Special => SPECIAL_LABEL.to_owned(),
    };
    if place.is_empty() {
        what
    } else {
        format!("{what}{SEPARATOR}{place}")
    }
}

fn file_kind(name: &OsStr) -> String {
    let word = match icon_kind(name, EntryKind::File) {
        IconKind::Picture => "image",
        IconKind::Text => "document",
        IconKind::Video => "video",
        IconKind::Audio => "audio",
        IconKind::Archive => "archive",
        IconKind::Folder | IconKind::File | IconKind::Program => "file",
    };
    Path::new(name).extension().map_or_else(
        || FILE_LABEL.to_owned(),
        |extension| format!("{} {word}", extension.to_string_lossy().to_uppercase()),
    )
}

fn fan_width() -> gpui::Pixels {
    #[expect(clippy::cast_precision_loss, reason = "a fan holds three icons")]
    let entries = FAN_ENTRIES as f32;
    start::FAN_ICON * entries - start::FAN_OVERLAP * (entries - 1.0)
}

fn peeked(read: &[Arc<Properties>]) -> Vec<Peeked> {
    read.iter()
        .map(|one| Peeked {
            name: name_os(&one.path).to_owned(),
            kind: if one.kind == PathKind::Folder {
                EntryKind::Folder
            } else {
                EntryKind::File
            },
            amount: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    use nova_files_properties_api::Account;

    use super::*;

    #[test]
    fn a_full_fan_is_its_icons_less_each_tuck() {
        let icon = start::FAN_ICON;
        let shown = icon + (icon - start::FAN_OVERLAP) + (icon - start::FAN_OVERLAP);
        assert_eq!(FAN_ENTRIES, 3);
        assert!((fan_width() - shown).abs() < gpui::px(f32::EPSILON));
    }

    #[test]
    fn a_lone_item_is_tinted_as_its_rows_are() {
        let colors = Colors::default();
        let folder = read("/a", PathKind::Folder, 0);
        let notes = read("/a/notes.txt", PathKind::File, 0);
        assert_eq!(lone_tint(&folder, &colors), colors.folder);
        assert_eq!(lone_tint(&notes, &colors), colors.text_soft);
    }

    fn read(path: &str, kind: PathKind, bytes: u64) -> Properties {
        let nobody = Account { id: 0, name: None };
        Properties {
            path: PathBuf::from(path),
            kind,
            bytes,
            on_disk: bytes,
            modified: None,
            accessed: None,
            changed: None,
            created: None,
            mode: 0o644,
            owner: nobody.clone(),
            group: nobody,
            may_change: true,
            may_add: false,
            groups: Vec::new(),
            read_only: Some(false),
        }
    }

    #[test]
    fn a_file_says_what_it_is_by_its_name_then_where_it_is() {
        let home = Path::new("/home/me");
        let png = read("/home/me/Downloads/wall.png", PathKind::File, 6_100_000);
        assert_eq!(lone_line(&png, home), "PNG image · ~/Downloads");
        let bare = read("/etc/hostname", PathKind::File, 9);
        assert_eq!(lone_line(&bare, home), "File · /etc");
        let folder = read("/home/me/Projects", PathKind::Folder, 4096);
        assert_eq!(lone_line(&folder, home), "~");
        let link = PathKind::Link {
            target: PathBuf::from("x"),
        };
        assert_eq!(lone_line(&read("/tmp/l", link, 1), home), "Link · /tmp");
        assert_eq!(
            lone_line(&read("/dev/null", PathKind::Special, 0), home),
            "Special file · /dev"
        );
        assert_eq!(lone_line(&read("/", PathKind::Folder, 0), home), "");
    }

    #[test]
    fn each_kind_of_file_has_its_word() {
        for (name, kind) in [
            ("a.JPG", "JPG image"),
            ("a.pdf", "PDF document"),
            ("a.txt", "TXT file"),
            ("a.mkv", "MKV video"),
            ("a.flac", "FLAC audio"),
            ("a.zip", "ZIP archive"),
            ("a.xyz", "XYZ file"),
        ] {
            assert_eq!(file_kind(OsStr::new(name)), kind);
        }
    }

    #[test]
    fn only_known_dates_have_a_card_in_order() {
        let mut one = read("/a", PathKind::File, 0);
        assert_eq!(dates(&one).len(), 0);
        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        one.accessed = Some(time);
        one.modified = Some(time);
        let shown = format::modified(time);
        assert_eq!(
            dates(&one),
            [(shown.clone(), MODIFIED_LABEL), (shown, OPENED_LABEL)]
        );
        one.created = Some(UNIX_EPOCH + Duration::from_secs(1 << 62));
        assert_eq!(dates(&one).len(), 2);
    }

    #[test]
    fn a_fan_shows_each_item_as_a_folder_or_a_file() {
        let read = [
            Arc::new(read("/a", PathKind::File, 1_500)),
            Arc::new(read("/c", PathKind::Folder, 4096)),
        ];
        let fanned = peeked(&read);
        assert_eq!(fanned[0].kind, EntryKind::File);
        assert_eq!(fanned[1].kind, EntryKind::Folder);
        assert_eq!(fanned[1].name, "c");
    }

    #[test]
    fn a_folder_says_what_it_holds_once_measured_leaving_itself_out() {
        let size = |files, folders| Size {
            files,
            folders,
            ..Size::default()
        };
        assert_eq!(folder_line("~/Projects", None), "~/Projects");
        assert_eq!(
            folder_line("~/Projects", Some(size(18_240, 1_313))),
            "~/Projects · 18,240 files, 1,312 folders"
        );
        assert_eq!(folder_line("", Some(size(1, 2))), "1 file, 1 folder");
        assert_eq!(folder_line("~", Some(size(0, 1))), "~ · 0 files, 0 folders");
    }

    #[test]
    fn large_counts_get_a_comma_every_three_digits() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn a_share_of_the_drive_runs_from_nothing_to_all_of_it() {
        assert_eq!(share(0, 100), Some(0.0));
        assert_eq!(share(25, 100), Some(0.25));
        assert_eq!(share(300, 100), Some(1.0));
        assert_eq!(share(1, 0), None);
    }
}
