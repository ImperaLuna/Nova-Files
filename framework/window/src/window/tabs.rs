use std::cmp::Ordering;
use std::collections::HashMap;
use std::mem;
use std::path::{Path, PathBuf};

use gpui::{App, ClickEvent, Context, SharedString, UniformListScrollHandle, Window};
use nova_files_api::{EntryId, Listing, ListingId, Order, WindowRequest};

use super::MainWindow;
use super::search::Over;
use nova_files_shell::paths::name_of;
use nova_files_shell::{PageRef, TabId};

use crate::FolderWindows;
use crate::assets::Icon;
use crate::filtering::Filter;
use crate::jump::TypeJump;
use crate::places::START_LABEL;
use crate::selection::Selection;
use nova_files_shell::History;
use nova_files_shell::Location;

pub const OPEN_IN_NEW_TAB_LABEL: &str = "Open in new tab";

const LAST: usize = 1;

pub struct Tab {
    history: History<Location>,
    listing: Option<Listing>,
    selection: Option<Selection>,
    order: Order,
    shown_order: Order,
    scroll: UniformListScrollHandle,
    search: Over,
    counted: SharedString,
    filter: Filter,
    listed: Option<PageRef>,
    on_its_way: Option<Location>,
}

impl Tab {
    fn place(&self) -> Option<Location> {
        self.on_its_way
            .clone()
            .or_else(|| self.history.here().cloned())
    }
}

pub struct Tabs {
    list: Vec<Option<Tab>>,
    pub(super) ids: Vec<TabId>,
    next_id: u64,
    pub(super) current: usize,
    changed: bool,
    start_if_refused: Option<ListingId>,
    closed: Vec<Location>,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            list: vec![None],
            ids: vec![TabId(0)],
            next_id: 1,
            current: 0,
            changed: false,
            start_if_refused: None,
            closed: Vec::new(),
        }
    }
}

impl MainWindow {
    pub const fn tab_count(&self) -> usize {
        self.tabs.list.len()
    }

    pub const fn current_tab(&self) -> usize {
        self.tabs.current
    }

    pub fn tab_places(&self) -> Vec<Option<Location>> {
        self.tabs
            .list
            .iter()
            .map(|tab| {
                tab.as_ref()
                    .map_or_else(|| self.place_on_screen(), Tab::place)
            })
            .collect()
    }

    fn place_on_screen(&self) -> Option<Location> {
        self.asked
            .and_then(|_| self.requested.clone())
            .or_else(|| self.location().cloned())
    }

    pub fn new_tab(&mut self, place: &Location, cx: &mut Context<Self>) {
        if self.picker() {
            return;
        }
        let left = self.leave_tab(cx);
        self.tabs.list[self.tabs.current] = Some(left);
        self.tabs.list.push(None);
        self.tabs.ids.push(TabId(self.tabs.next_id));
        self.tabs.next_id += 1;
        self.tabs.current = self.tabs.list.len() - 1;
        match place {
            Location::Page(page) if page.is_start() => self.open_start(cx),
            Location::Folder(folder) => {
                self.open(folder);
                self.tabs.start_if_refused = self.asked;
            }
            Location::Page(page) => self.open_page(page.clone(), cx),
        }
        cx.notify();
    }

    pub fn open_in_new_tab(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.parts.enters(&folder, true, cx) {
            self.new_tab(&Location::Folder(folder), cx);
        }
    }

    pub(crate) fn entry_aux_clicked(
        &mut self,
        entry: (ListingId, EntryId),
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        if event.is_middle_click() && !self.picker() {
            self.open_entry_in_new_tab(entry, cx);
        }
    }

    fn open_entry_in_new_tab(
        &mut self,
        (listing, entry): (ListingId, EntryId),
        cx: &mut Context<Self>,
    ) {
        let shown = self.listing.as_ref().map(|shown| shown.id);
        if shown == Some(listing)
            && let Some(folder) = self.folder_of_entry(entry)
        {
            self.open_in_new_tab(folder, cx);
        }
    }

    pub fn tab_names(&self, cx: &App) -> Vec<SharedString> {
        self.tab_looks(cx)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    pub(crate) fn tab_looks(&self, cx: &App) -> Vec<(SharedString, Icon)> {
        self.tab_places()
            .iter()
            .map(|place| self.tab_look(place.as_ref(), cx))
            .collect()
    }

    fn tab_look(&self, place: Option<&Location>, cx: &App) -> (SharedString, Icon) {
        match place {
            Some(Location::Page(page)) if page.is_start() => (START_LABEL.into(), Icon::Start),
            Some(Location::Page(page)) => (page.title(), page.icon()),
            Some(Location::Folder(folder)) => self.host.rules.named(folder).map_or_else(
                || self.folder_look(folder, cx),
                |named| (named.label, named.icon),
            ),
            None => (SharedString::default(), Icon::Folder),
        }
    }

    fn folder_look(&self, folder: &Path, cx: &App) -> (SharedString, Icon) {
        let root = self.host.rules.root_of(folder);
        self.parts
            .folder_look(folder, cx)
            .or_else(|| {
                root.filter(|root| root.at == folder)
                    .map(|root| (root.label, root.icon))
            })
            .unwrap_or_else(|| (name_of(folder).into(), self.known.icon_at(folder)))
    }

    pub(crate) fn folder_name(&self, folder: &Path, cx: &App) -> SharedString {
        self.tab_look(Some(&Location::Folder(folder.to_path_buf())), cx)
            .0
    }

    pub fn switch_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.tabs.current || index >= self.tabs.list.len() {
            return;
        }
        let left = self.leave_tab(cx);
        self.tabs.list[self.tabs.current] = Some(left);
        self.tabs.current = index;
        self.enter_tab(cx);
    }

    pub(super) fn reorder_tab(&mut self, from: usize, to: usize) {
        let tab = self.tabs.list.remove(from);
        self.tabs.list.insert(to, tab);
        let id = self.tabs.ids.remove(from);
        self.tabs.ids.insert(to, id);
        if let Some(current) = self.tabs.list.iter().position(Option::is_none) {
            self.tabs.current = current;
        }
    }

    pub fn next_tab(&mut self, cx: &mut Context<Self>) {
        let count = self.tab_count();
        self.switch_tab((self.tabs.current + 1) % count, cx);
    }

    pub fn previous_tab(&mut self, cx: &mut Context<Self>) {
        let count = self.tab_count();
        self.switch_tab((self.tabs.current + count - 1) % count, cx);
    }

    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.tab_count() <= LAST || index >= self.tab_count() {
            return;
        }
        if let Some(place) = self.tab_places().swap_remove(index) {
            self.tabs.closed.push(place);
        }
        match index.cmp(&self.tabs.current) {
            Ordering::Equal => {
                drop(self.leave_tab(cx));
                self.tabs.list.remove(index);
                self.tabs.ids.remove(index);
                self.tabs.current = index.min(self.tab_count() - 1);
                self.enter_tab(cx);
            }
            Ordering::Less => {
                self.tabs.list.remove(index);
                self.tabs.ids.remove(index);
                self.tabs.current -= 1;
                cx.notify();
            }
            Ordering::Greater => {
                self.tabs.list.remove(index);
                self.tabs.ids.remove(index);
                cx.notify();
            }
        }
    }

    pub fn close_current_tab(&mut self, cx: &mut Context<Self>) {
        self.close_tab(self.tabs.current, cx);
    }

    pub fn new_window(&self, cx: &mut Context<Self>) {
        if self.picker() {
            return;
        }
        let request = WindowRequest {
            folder: self.folder().map(Path::to_path_buf),
            select: Vec::new(),
        };
        if let Some(windows) = cx.try_global::<FolderWindows>().cloned() {
            cx.defer(move |cx| (windows.0)(request, cx));
        }
    }

    pub fn reopen_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.tabs.closed.pop() {
            self.new_tab(&place, cx);
        }
    }

    pub(super) fn tab_starts_if_refused(&self, id: ListingId) -> bool {
        self.tabs.start_if_refused == Some(id)
    }

    pub(super) fn tab_folder_refused(&mut self, id: ListingId, cx: &mut Context<Self>) -> bool {
        if !self.tab_starts_if_refused(id) {
            return false;
        }
        self.tabs.start_if_refused = None;
        self.start_instead(cx);
        true
    }

    pub(crate) fn settle_tab_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if mem::take(&mut self.tabs.changed) {
            window.focus(&self.keys_home(cx), cx);
        }
    }

    fn leave_tab(&mut self, cx: &mut Context<Self>) -> Tab {
        self.forget_rows(cx);
        let filter = self.drop_filter();
        self.went_elsewhere();
        self.close_menu(cx);
        self.path_bar.update(cx, |bar, cx| {
            bar.close_menu(cx);
            bar.stop_typing(false, cx);
        });
        self.details = HashMap::new();
        self.jump = TypeJump::default();
        self.band = None;
        self.pressed_name = false;
        self.lift = None;
        self.island.confirm = None;
        self.falling_back = false;
        self.search.asked = None;
        self.tabs.changed = true;
        let on_its_way = self.asked.take().and_then(|_| self.requested.take());
        Tab {
            history: mem::take(&mut self.history),
            listing: self.listing.take(),
            selection: self.selection.take(),
            order: mem::take(&mut self.order),
            shown_order: mem::take(&mut self.shown_order),
            scroll: mem::replace(&mut self.scroll, UniformListScrollHandle::new()),
            search: mem::take(&mut self.search),
            counted: mem::take(&mut self.counted),
            filter,
            listed: self.listed_page.take(),
            on_its_way,
        }
    }

    fn enter_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.list[self.tabs.current].take() else {
            return;
        };
        self.history = tab.history;
        self.listing = tab.listing;
        self.selection = tab.selection;
        self.order = tab.order;
        self.asked_order = tab.order;
        self.shown_order = tab.shown_order;
        self.scroll = tab.scroll;
        self.search = tab.search;
        self.counted = tab.counted;
        self.filter = tab.filter;
        self.listed_page = tab.listed;
        self.core_moved = true;
        if let Some(place) = tab.on_its_way {
            self.request_place(&place);
        } else if self.searching() {
            self.find();
        } else if let Some(page) = self.listed_page.clone() {
            self.request_listed(page);
        } else if let Some(listing) = self.listing.clone() {
            self.request(&listing.path);
            self.tabs.start_if_refused = self.asked;
        } else if self.is_on_start() {
            self.arrive_at_start(cx);
        }
        cx.notify();
    }
}
