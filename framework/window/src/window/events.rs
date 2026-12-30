use std::collections::HashMap;
use std::ffi::OsStr;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, UniformListScrollHandle};
use nova_files_api::{Event, FolderSizes, HiddenFiles, Listing, ListingId, Unreadable};
use nova_files_shell::{Entries, KnownFolders, Published, ThumbnailsShown};

use super::{CoreStatus, MainWindow, RowRead, WindowEvent};
use crate::island;
use crate::jump::TypeJump;
use crate::selection::{Selection, entry_at};
use nova_files_shell::Location;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Kept,
    Top,
}

impl MainWindow {
    fn listing_arrived(&mut self, listing: Listing, cx: &mut Context<Self>) {
        self.asked = None;
        self.search_left(cx);
        let arrived = match &self.requested {
            Some(Location::Page(page)) => Location::Page(page.clone()),
            _ => Location::from(listing.path.as_path()),
        };
        let same_folder =
            !self.showing_found() && self.place_on_screen_now().as_ref() == Some(&arrived);
        if !same_folder {
            self.menu = None;
            let fell_back = mem::take(&mut self.falling_back);
            if let (Location::Folder(folder), false) = (&arrived, fell_back) {
                self.used(folder, cx);
            }
        }
        self.listed_page = match &arrived {
            Location::Page(page) if !page.is_start() => Some(page.clone()),
            Location::Page(_) | Location::Folder(_) => None,
        };
        self.history.arrived(&arrived);
        let reordered = same_folder && self.shown_order != self.asked_order;
        self.shown_order = self.asked_order;
        let shows_here = self.picker() && self.shows_in(&listing.path);
        let shown = self
            .shown_selection(&listing)
            .filter(|shown| self.may_select(shown, &listing, cx));
        let picks_shown = shown.is_some() && self.picker();
        let first = self.first_match(&listing);
        let wanted = shown.or(first);
        let listing_path = listing.path.clone();
        let made = wanted.is_some();
        self.selection = wanted.or_else(|| self.selection_for(&listing, same_folder));
        self.search.reveal = None;
        let place = if same_folder { Place::Kept } else { Place::Top };
        self.listing_replaced(listing, place);
        if self.picker() && !picks_shown && (shows_here || !same_folder) {
            self.selection = None;
        }
        self.path_bar
            .update(cx, |bar, cx| bar.arrived(same_folder, cx));
        if (!same_folder || reordered || made)
            && let Some(cursor) = self.cursor()
        {
            self.scroll_to_entry(cursor, cx);
        }
        self.tell_parts_listed(reordered, cx);
        if shows_here {
            self.host.entries.update(cx, Entries::selection_made);
        }
        cx.emit(WindowEvent::Opened(listing_path));
        cx.notify();
    }

    fn may_select(&self, shown: &Selection, listing: &Listing, cx: &App) -> bool {
        shown
            .ids()
            .iter()
            .filter_map(|&id| entry_at(&listing.entries, id))
            .all(|entry| self.parts.selectable(entry, cx))
    }

    pub(super) fn place_on_screen_now(&self) -> Option<Location> {
        self.listing.as_ref()?;
        self.listed_page
            .clone()
            .map(Location::Page)
            .or_else(|| self.folder().map(Location::from))
    }

    fn details_carried(&mut self, next: &Listing) -> HashMap<usize, RowRead> {
        let details = mem::take(&mut self.details);
        let Some(shown) = self.listing.as_ref() else {
            return HashMap::new();
        };
        if shown.folders.is_some() || next.folders.is_some() {
            return HashMap::new();
        }
        let mut by_name: HashMap<&OsStr, RowRead> = details
            .into_iter()
            .filter_map(|(index, read)| Some((shown.entries.get(index)?.name.as_os_str(), read)))
            .collect();
        next.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| Some((index, by_name.remove(entry.name.as_os_str())?)))
            .collect()
    }

    pub(super) fn listing_replaced(&mut self, listing: Listing, place: Place) {
        self.counted = island::count_of(&listing.entries).into();
        self.details = if place == Place::Kept {
            self.details_carried(&listing)
        } else {
            HashMap::new()
        };
        self.listing = Some(listing);
        self.core_moved = false;
        self.shares.forget(place == Place::Top);
        self.rows_wanted = 0..0;
        if place == Place::Top {
            self.scroll = UniformListScrollHandle::new();
            self.jump = TypeJump::default();
            self.band = None;
            self.island.confirm = None;
        }
    }

    pub(super) fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        self.parts.watch(&event, cx);
        match event {
            Event::Pong => self.set_status(CoreStatus::Connected, cx),
            Event::FolderListed(Listing { id, .. }) | Event::FolderUnreadable { id, .. }
                if self.refresh == Some(id) && self.asked == Some(id) && self.hands_full(cx) =>
            {
                self.asked = None;
                self.held_refresh = self.listing_id();
            }
            Event::FolderListed(listing) if self.asked == Some(listing.id) => {
                self.listing_arrived(listing, cx);
            }
            Event::FolderListed(listing) if self.sorted_again(&listing) => {
                self.listing_arrived(listing, cx);
            }
            Event::FolderListed(listing) if self.search.asked == Some(listing.id) => {
                self.found_arrived(listing, cx);
            }
            Event::FolderUnreadable { id, path, reason } if self.asked == Some(id) => {
                self.folder_refused(id, path, reason, cx);
            }
            Event::DetailsRead {
                id,
                first,
                details,
                icons,
                kinds,
            } if self
                .listing
                .as_ref()
                .is_some_and(|listing| listing.id == id) =>
            {
                self.details_arrived(first, &details, (&icons, &kinds), cx);
            }
            Event::FoldersMeasured { id, sizes }
                if self
                    .listing
                    .as_ref()
                    .is_some_and(|listing| listing.id == id) =>
            {
                self.folders_measured(&sizes, cx);
            }
            Event::FolderListed(stale) => self.dropped_listing(stale.id),
            Event::FolderChanged(id) => self.folder_changed(id, cx),
            Event::WindowState(bytes) => {
                self.host
                    .kept
                    .update(cx, |kept, cx| kept.arrived(&bytes, cx));
            }
            event @ (Event::JobProgress { .. }
            | Event::ConflictAnswered { .. }
            | Event::JobPaused(_)
            | Event::JobResumed(_)) => self.job_moved(&event, cx),
            event @ (Event::JobStarted { .. }
            | Event::JobFinished { .. }
            | Event::JobConflict { .. }
            | Event::Undoable { .. }
            | Event::UndoGone(_)) => self.job_event(event, cx),
            Event::FolderUnreadable { .. }
            | Event::DetailsRead { .. }
            | Event::FoldersMeasured { .. }
            | Event::JobRunning { .. }
            | Event::JobInterrupted { .. } => {}
        }
    }

    pub(super) fn listing_failed(&mut self, id: ListingId, cx: &mut Context<Self>) {
        if self.asked != Some(id) {
            return;
        }
        let path = self
            .requested
            .as_ref()
            .and_then(Location::folder)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let empty = Listing {
            id,
            path,
            entries: Arc::from([]),
            folders: None,
        };
        self.listing_arrived(empty, cx);
    }

    fn missing_named(&self, id: ListingId, path: &Path) -> Option<Listing> {
        let named = self.host.rules.named(path);
        let empty = named.is_some_and(|named| named.empty_when_missing);
        (empty || self.reads_shown_again(id)).then(|| Listing {
            id,
            path: path.to_path_buf(),
            entries: Arc::from([]),
            folders: None,
        })
    }

    fn reads_shown_again(&self, id: ListingId) -> bool {
        self.refresh == Some(id)
            || (self.listing.is_some()
                && self.asked == Some(id)
                && !self.tab_starts_if_refused(id)
                && !self.showing_found()
                && self.requested == self.place_on_screen_now())
    }

    fn folder_refused(
        &mut self,
        id: ListingId,
        path: PathBuf,
        reason: Unreadable,
        cx: &mut Context<Self>,
    ) {
        if reason == Unreadable::Missing
            && let Some(empty) = self.missing_named(id, &path)
        {
            self.listing_arrived(empty, cx);
            return;
        }
        if self.refresh == Some(id) {
            self.asked = None;
            return;
        }
        if self.tab_folder_refused(id, cx) {
            cx.emit(WindowEvent::Refused(path));
            return;
        }
        self.asked = None;
        let refused = self
            .requested
            .clone()
            .unwrap_or_else(|| Location::from(path.as_path()));
        self.history.refused(&refused);
        if reason == Unreadable::NotAFolder && self.path_bar.read(cx).waits_for(id) {
            self.show_typed(&path);
            let asked = self.asked;
            self.path_bar.update(cx, |bar, cx| bar.going(asked, cx));
            cx.notify();
            return;
        }
        if self.listing.is_none() {
            self.fall_back();
        } else if self.place_on_screen_now() != Some(refused) {
            if mem::take(&mut self.core_moved) {
                self.read_again();
            } else {
                self.refresh_shown();
            }
        }
        self.parts.refused(id, &path, cx);
        self.path_bar.update(cx, |bar, cx| bar.refused(id, cx));
        cx.emit(WindowEvent::Refused(path));
        cx.notify();
    }

    pub(super) fn hidden_published(&mut self, cx: &mut Context<Self>) {
        if let Some(hidden) = Published::<HiddenFiles>::get(cx).copied() {
            self.hidden_arrived(hidden);
            cx.emit(WindowEvent::Settings);
            cx.notify();
        }
    }

    pub(super) fn folder_sizes_published(&mut self, cx: &mut Context<Self>) {
        if let Some(sizes) = Published::<FolderSizes>::get(cx).copied() {
            self.folder_sizes_arrived(sizes);
            cx.emit(WindowEvent::Settings);
            cx.notify();
        }
    }

    pub(super) fn known_published(&mut self, cx: &mut Context<Self>) {
        if let Some(known) = Published::<KnownFolders>::get(cx) {
            self.known = known.clone();
            cx.notify();
        }
    }

    pub(super) fn thumbnails_published(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = Published::<ThumbnailsShown>::get(cx).copied() else {
            return;
        };
        if shown == self.thumbnails_shown {
            return;
        }
        self.thumbnails_shown = shown;
        self.forget_rows(cx);
        cx.emit(WindowEvent::Settings);
        cx.notify();
    }

    pub fn folder_changed(&mut self, id: ListingId, cx: &App) {
        if self.listing_id() != Some(id) {
            return;
        }
        if self.hands_full(cx) {
            self.held_refresh = Some(id);
        } else {
            self.refresh_shown();
        }
    }

    pub(crate) fn settle_refresh(&mut self, cx: &App) {
        if self.held_refresh.is_some() && !self.hands_full(cx) {
            let held = self.held_refresh.take();
            if held == self.listing_id() {
                self.refresh_shown();
            }
        }
    }

    pub(crate) const fn refresh_held(&self) -> bool {
        self.held_refresh.is_some()
    }

    fn hands_full(&self, cx: &App) -> bool {
        self.renaming(cx) || self.lift.is_some() || self.band.is_some()
    }

    pub(super) fn stay(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.asked.filter(|_| self.waiting()) else {
            return;
        };
        if self.listing.is_none() && self.tab_folder_refused(id, cx) {
            return;
        }
        self.asked = None;
        if let Some(refused) = self.requested.take() {
            self.history.refused(&refused);
        }
        self.path_bar.update(cx, |bar, cx| bar.going(None, cx));
        if self.listing.is_some() {
            self.refresh_shown();
        } else {
            self.fall_back();
        }
        cx.notify();
    }

    fn fall_back(&mut self) {
        if self.history.here().is_none()
            && let Some(fallback) = self.fallbacks.pop()
        {
            self.falling_back = self.request(&fallback);
        }
    }

    fn refresh_shown(&mut self) {
        if self.asked.is_some() || self.searching() {
            return;
        }
        let asks_seen = self.asks_sent;
        self.read_again();
        self.asks_sent = asks_seen;
        self.refresh = self.asked;
    }

    fn dropped_listing(&mut self, id: ListingId) {
        let Some(listing) = &self.listing else { return };
        if id <= listing.id || self.held_refresh == Some(listing.id) {
            return;
        }
        self.core_moved = true;
        if self.asked.is_none() && self.search.asked.is_none() {
            self.read_again();
        }
    }

    fn read_again(&mut self) {
        if self.searching() && self.showing_found() {
            self.find();
        } else if let Some(place) = self.place_on_screen_now() {
            self.request_place(&place);
        }
    }

    pub(super) fn set_status(&mut self, status: CoreStatus, cx: &mut Context<Self>) {
        if self.status != status {
            self.status = status;
            if matches!(status, CoreStatus::Gone) {
                self.jobs = super::jobs::Jobs::default();
            }
            cx.emit(WindowEvent::Status(status));
            cx.notify();
        }
    }
}
