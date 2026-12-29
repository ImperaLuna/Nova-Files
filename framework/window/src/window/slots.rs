use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Entity, Subscription, Window};
use nova_files_api::{Command, FolderSizes, HiddenFiles, ListingId};
use nova_files_shell::path_bar::{PathBar, PathBarEvent};
use nova_files_shell::{
    self as shell, CloseWhen, EntriesAsked, FolderName, Host, IslandAsk, IslandAsked, NavAsk,
    NavEvent, Opening, PageRef, Part, Scene, Showing, Shown, TabId, Turn,
};
use nova_files_shell::{KnownFolders, Published, ThumbnailsShown};

use super::search::FocusTo;
use super::{MainWindow, Went};
use crate::island::Confirm;
use crate::selection::Selection;
use nova_files_shell::Location;

impl MainWindow {
    pub(super) fn watch_slots(&self, cx: &mut Context<Self>) -> Vec<Subscription> {
        let window = cx.entity().downgrade();
        let mut watching = self.parts.observe(
            move |cx| {
                window.update(cx, |_, cx| cx.notify()).ok();
            },
            cx,
        );
        watching.extend([
            cx.observe_self(Self::publish),
            cx.observe(&self.host.nav, |this, _, cx| {
                if this.closing(cx) {
                    this.close_parts(cx);
                }
                cx.notify();
            }),
            cx.observe(&self.path_bar, |_, _, cx| cx.notify()),
            cx.subscribe(&self.path_bar, |this, _, event: &PathBarEvent, cx| {
                this.path_bar_said(event, cx);
            }),
            cx.subscribe(&self.host.nav, |this, _, event: &NavEvent, cx| {
                if *event == NavEvent::Asked {
                    this.take_nav_asks(cx);
                }
            }),
            cx.subscribe(&self.host.island, |this, _, _: &IslandAsked, cx| {
                this.take_island_asks(cx);
            }),
            cx.subscribe(&self.host.entries, |this, _, _: &EntriesAsked, cx| {
                this.take_entries_asks(cx);
            }),
            cx.on_release(|this, cx| {
                if !this.closing(cx) {
                    this.close_parts(cx);
                }
            }),
            cx.observe_global::<Published<HiddenFiles>>(Self::hidden_published),
            cx.observe_global::<Published<FolderSizes>>(Self::folder_sizes_published),
            cx.observe_global::<Published<ThumbnailsShown>>(Self::thumbnails_published),
            cx.observe_global::<Published<KnownFolders>>(Self::known_published),
        ]);
        watching
    }

    pub fn watch_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.parts
            .resized(window.window_bounds().get_bounds().size, cx);
        self.bounds_watch = Some(cx.observe_window_bounds(window, |this, window, cx| {
            this.parts
                .resized(window.window_bounds().get_bounds().size, cx);
        }));
    }

    fn close_parts(&self, cx: &mut App) {
        self.parts.closing(cx);
        let changed = self.host.kept.update(cx, |kept, _| kept.take_changed());
        if let (Some(bytes), Some(connection)) = (changed, &self.connection) {
            connection.send(Command::SaveWindowState(bytes)).ok();
        }
    }

    fn path_bar_said(&mut self, event: &PathBarEvent, cx: &mut Context<Self>) {
        match event {
            PathBarEvent::Typed(target) => {
                let before = self.asked;
                self.open(target);
                let asked = self.asked.filter(|_| self.asked != before);
                self.path_bar.update(cx, |bar, cx| bar.going(asked, cx));
            }
            PathBarEvent::Addressed(address) => {
                let taken = self.parts.addressed(Some(address), cx);
                self.path_bar
                    .update(cx, |bar, cx| bar.address_taken(taken, cx));
            }
            PathBarEvent::GaveUp => {
                self.parts.addressed(None, cx);
            }
            PathBarEvent::Left => self.focus_later(FocusTo::List, cx),
        }
    }

    pub const fn host(&self) -> &Host {
        &self.host
    }

    pub fn named_here(&self) -> Option<FolderName> {
        self.host.rules.named(self.folder()?)
    }

    pub fn part<P: Part>(&self) -> Option<Entity<P>> {
        self.parts.part::<P>()
    }

    pub fn scene(&self, cx: &App) -> Scene {
        Scene {
            location: self.shell_location(),
            rules: self.folder_rules(),
            selected: self.selected_len(),
            picker: self.host.opening.is_some(),
            searching: self.searching(),
            showing: self.showing(cx),
        }
    }

    fn showing(&self, cx: &App) -> Showing {
        if self.showing_gallery(cx) {
            Showing::Gallery
        } else {
            Showing::List
        }
    }

    fn selected_len(&self) -> usize {
        let shown = self.listing.as_ref().map(|listing| listing.id);
        self.selection
            .as_ref()
            .filter(|selection| Some(selection.listing) == shown)
            .map_or(0, |selection| selection.ids().len())
    }

    fn shell_location(&self) -> Option<Location> {
        if let Some(folder) = self.folder() {
            return Some(Location::Folder(folder.to_path_buf()));
        }
        self.location().cloned()
    }

    pub fn open_as(&mut self, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        self.parts.started(&opening, window, cx);
        if !self.picker() {
            self.host.opening = opening;
        }
        self.watch_size(window, cx);
    }

    pub fn settle<R>(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> R {
        self.publish(cx);
        let done = then(self, cx);
        self.take_nav_asks(cx);
        done
    }

    pub fn listing_id(&self) -> Option<ListingId> {
        self.listing.as_ref().map(|listing| listing.id)
    }

    pub fn opened_as(&self, when: &CloseWhen) -> bool {
        when(&self.host.opening)
    }

    pub fn dismiss(&self, cx: &mut App) {
        self.parts.dismissed(cx);
    }

    pub const fn picker(&self) -> bool {
        self.host.opening.is_some()
    }

    pub(crate) fn closing(&self, cx: &App) -> bool {
        self.host.nav.read(cx).closing()
    }

    pub fn dims(&self, index: usize, cx: &App) -> bool {
        self.listing
            .as_ref()
            .and_then(|listing| listing.entries.get(index))
            .is_some_and(|entry| self.parts.dims(entry, cx))
    }

    pub(super) fn tell_parts_listed(&mut self, reordered: bool, cx: &mut Context<Self>) {
        self.publish(cx);
        if let Some(listing) = self.listing.clone() {
            self.parts.listed(&listing, reordered, cx);
        }
    }

    fn take_entries_asks(&mut self, cx: &mut Context<Self>) {
        let (now, later, failed) = self.host.entries.update(cx, |entries, _| {
            (
                entries.take_select(),
                entries.take_select_later(),
                entries.take_failed(),
            )
        });
        if let Some(id) = failed {
            if self.search.asked == Some(id) {
                self.find_failed(id, cx);
            } else {
                self.listing_failed(id, cx);
            }
        }
        let over = self
            .host
            .entries
            .update(cx, |entries, _| entries.take_over_want());
        if let Some(want) = over {
            self.over_wanted(want, cx);
        }
        let (moved, opened, reveal) = self.host.entries.update(cx, |entries, _| {
            (
                entries.take_move(),
                entries.take_open(),
                entries.take_reveal(),
            )
        });
        if reveal && let Some(cursor) = self.cursor() {
            self.scroll_to_entry(cursor, cx);
            cx.notify();
        }
        if let Some((from, step)) = moved {
            self.move_cursor_from(from, step, cx);
        }
        if let Some(id) = opened {
            self.open_entries(&[id], cx);
        }
        if let Some((folder, names)) = later {
            self.select_when_listed(folder, names, cx);
        }
        let Some(names) = now else {
            return;
        };
        let Some(listing) = &self.listing else {
            return;
        };
        let names: HashSet<&OsStr> = names.iter().map(OsString::as_os_str).collect();
        let (id, entries) = (listing.id, Arc::clone(&listing.entries));
        self.reselect(|_, _| Selection::named_all(id, &entries, &names), cx);
    }

    fn select_when_listed(
        &mut self,
        folder: PathBuf,
        names: Vec<OsString>,
        cx: &mut Context<Self>,
    ) {
        let listed = self
            .listing
            .as_ref()
            .filter(|listing| listing.path == folder);
        if let Some(listing) = listed {
            let wanted: HashSet<&OsStr> = names.iter().map(OsString::as_os_str).collect();
            if let Some(selection) = Selection::named_all(listing.id, &listing.entries, &wanted) {
                self.reselect(|_, _| Some(selection), cx);
                return;
            }
        }
        self.select_on_arrival(folder, names);
    }

    pub(crate) fn publish(&mut self, cx: &mut Context<Self>) {
        let listing = self.listing.clone();
        let selected = self
            .selection()
            .filter(|(id, _)| listing.as_ref().is_some_and(|listing| listing.id == *id))
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        let shown = Shown {
            location: self.shell_location(),
            listing,
            selected,
            picker: self.host.opening.is_some(),
            asked: self.asked.filter(|_| self.waiting()),
            going: self.requested.clone().filter(|_| self.waiting()),
            laid: self.laid(),
            details_only: self.details_only(),
            cursor: self.cursor(),
            showing: self.showing(cx),
        };
        let page = match &shown.location {
            Some(Location::Page(page)) => Some(page.clone()),
            _ => None,
        };
        self.host
            .entries
            .update(cx, |entries, cx| entries.show(shown, cx));
        self.publish_undo(cx);
        let (tab, tabs) = (self.tab_id(), self.tab_ids());
        self.turn_pages(page.map(|page| (tab, page)), cx);
        self.host.nav.update(cx, |nav, cx| nav.show(tab, tabs, cx));
        self.tell_left(cx);
    }

    pub(super) fn tell_left(&mut self, cx: &mut Context<Self>) -> bool {
        let left = std::mem::take(&mut self.went) == Went::Elsewhere;
        if left {
            self.host.nav.update(cx, |_, cx| cx.emit(NavEvent::Left));
        }
        left
    }

    fn turn_pages(&mut self, now: Option<(TabId, PageRef)>, cx: &mut Context<Self>) {
        if now == self.shown_page {
            return;
        }
        if let Some((tab, page)) = self.shown_page.take() {
            self.parts.page_turned(&page, tab, Turn::Left, cx);
        }
        if let Some((tab, page)) = &now {
            self.parts.page_turned(page, *tab, Turn::Shown, cx);
        }
        self.shown_page = now;
    }

    pub(crate) fn take_nav_asks(&mut self, cx: &mut Context<Self>) {
        let asks = self.host.nav.update(cx, |nav, _| nav.take_asks());
        let went = std::mem::take(&mut self.went);
        for ask in asks {
            match ask {
                NavAsk::Go(place) => self.go_to_place(&place, cx),
                NavAsk::Replace(place) => self.replace_with(&place, cx),
                NavAsk::Focus(handle) => self.focus_later(FocusTo::Handle(handle), cx),
                NavAsk::NewTab(place) => self.new_tab(&place, cx),
                NavAsk::Reload => self.reload(),
                NavAsk::Reveal(path) => self.show_in_folder(&path),
                NavAsk::FocusList => self.focus_later(FocusTo::List, cx),
                NavAsk::FocusResults => self.focus_later(FocusTo::Results, cx),
                NavAsk::TypeAgain => self.type_address_again(cx),
                NavAsk::Stay => self.stay(cx),
                NavAsk::PopUp(pop_up) => self.open_part_menu(pop_up.at, pop_up.groups, cx),
                NavAsk::PickFolder(pick) => {
                    let folder = self.folder().map(Path::to_path_buf);
                    self.parts.pick_folder(&pick, folder.as_deref(), cx);
                }
            }
        }
        self.went = went;
    }

    fn type_address_again(&mut self, cx: &mut Context<Self>) {
        let field = self.path_bar.update(cx, PathBar::type_again);
        self.focus_later(field.map_or(FocusTo::List, FocusTo::Handle), cx);
    }

    fn stay(&mut self, cx: &mut Context<Self>) {
        if !self.waiting() {
            return;
        }
        self.asked = None;
        if let Some(refused) = self.requested.take() {
            self.history.refused(&refused);
        }
        self.path_bar.update(cx, |bar, cx| bar.going(None, cx));
        cx.notify();
    }

    pub(crate) fn go_to_place(&mut self, place: &Location, cx: &mut Context<Self>) {
        match place {
            Location::Page(page) if page.is_start() => self.open_start(cx),
            Location::Folder(folder) => {
                self.open(folder);
                cx.notify();
            }
            Location::Page(page) => self.open_page(page.clone(), cx),
        }
    }

    fn take_island_asks(&mut self, cx: &mut Context<Self>) {
        let asks = self.host.island.update(cx, |island, _| island.take_asks());
        for ask in asks {
            match ask {
                IslandAsk::StartJob(operation) => {
                    self.start_job(operation);
                }
                IslandAsk::Note { id, label, undo } => {
                    self.show_note(label, undo, cx);
                    self.island.note_owner = Some(id);
                }
                IslandAsk::Ask {
                    question,
                    yes,
                    on_yes,
                } => {
                    self.island.confirm = Some(Confirm {
                        label: question,
                        yes,
                        on_yes,
                    });
                    cx.notify();
                }
                IslandAsk::DismissNote => self.dismiss_note(cx),
            }
        }
    }

    fn publish_undo(&self, cx: &mut Context<Self>) {
        let noted = self.island.note.as_ref().and_then(|note| note.undo.clone());
        let undo = noted.or_else(|| self.jobs.last_undoable().map(shell::Undo::Job));
        let busy = self.renaming(cx);
        self.host
            .island
            .update(cx, |island, _| island.set_undoable(undo, busy));
    }

    pub fn open_page(&mut self, page: PageRef, cx: &mut Context<Self>) {
        self.history.leave();
        if self.parts.lists(&page) {
            self.went_elsewhere();
            self.request_listed(page);
            cx.notify();
        } else {
            self.arrive_at_page(page, cx);
        }
    }

    pub(super) fn request_listed(&mut self, page: PageRef) -> bool {
        let id = ListingId(self.next_listing);
        let command = self.parts.list_page(&page, id, self.order);
        command.is_some() && self.send_listing(Location::Page(page), id, command)
    }

    pub const fn listed_page(&self) -> Option<&PageRef> {
        self.listed_page.as_ref()
    }

    pub(super) fn arrive_at_page(&mut self, page: PageRef, cx: &mut Context<Self>) {
        self.let_go_of_folder(cx);
        self.history.arrived(&Location::Page(page));
        cx.notify();
    }

    pub fn page_shown(&self) -> Option<&PageRef> {
        match self.location()? {
            Location::Page(page) if !self.parts.lists(page) => Some(page),
            _ => None,
        }
    }

    pub(super) fn show_typed(&mut self, path: &Path) {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.select_once(folder.to_path_buf(), name.to_os_string());
        self.open(folder);
    }

    fn show_in_folder(&mut self, path: &Path) {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.select_on_arrival(folder.to_path_buf(), vec![name.to_os_string()]);
        self.open(folder);
    }

    fn reload(&mut self) {
        if self.waiting() {
            if let Some(Location::Page(page)) = self.requested.clone() {
                self.request_listed(page);
            }
            return;
        }
        if let Some(folder) = self.folder().map(Path::to_path_buf) {
            self.request(&folder);
        } else if let Some(page) = self.listed_page.clone() {
            self.request_listed(page);
        }
    }

    fn tab_id(&self) -> TabId {
        self.tabs.ids[self.tabs.current]
    }

    fn tab_ids(&self) -> Vec<TabId> {
        self.tabs.ids.clone()
    }
}
