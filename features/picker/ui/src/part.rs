use std::ffi::{OsStr, OsString};
use std::mem;
use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Pixels, Size,
    Subscription,
};
use nova_files_api::numbered::stem;
use nova_files_api::{Entry, EntryId, EntryKind, Listing, ListingId};
use nova_files_picker_api::{PickAnswer, PickId, PickKind, PickRequest};
use nova_files_properties_api::{Event as PropertiesEvent, PropertiesId};
use nova_files_shell::text::{TextField, TextFieldEvent};
use nova_files_shell::typed;
use nova_files_shell::{Click, ClickAnswer, Host, Location, Navigator, Part, SelectionMade, Slots};

use crate::problem::Problem;
use crate::size::{PICKER, PickerState};
use crate::{Mode, filter, is_plain_name, names_text};

pub struct PickerPart {
    pub(crate) host: Host,
    pub(crate) pick: Option<Picking>,
    size: Option<Size<Pixels>>,
    _selections: Subscription,
}

pub struct Picking {
    pub(crate) request: Box<PickRequest>,
    pub(crate) mode: Mode,
    pub(crate) name: Entity<TextField>,
    pub(crate) conflict: Option<Conflict>,
    pub(crate) problem: Option<Problem>,
    pub(crate) jump: Option<Jump>,
    pub(crate) copied: Option<(Vec<EntryId>, String)>,
    pub(crate) placed: Option<OsString>,
    pub(crate) recheck: Option<Recheck>,
    pub(crate) filter: Option<usize>,
    pub(crate) filter_menu: bool,
    pub(crate) quiet: bool,
    pub(crate) naming: bool,
    pub(crate) enters: Option<PathBuf>,
    pub(crate) folder: Option<PathBuf>,
    _name_events: Subscription,
}

pub struct Conflict {
    pub path: PathBuf,
    pub keep_both: OsString,
}

pub struct Jump {
    pub(crate) fallback: bool,
    pub(crate) name: OsString,
    pub(crate) folder: PathBuf,
}

pub struct Recheck {
    pub(crate) folder: PathBuf,
    pub(crate) name: OsString,
    pub(crate) beside: Option<OsString>,
    pub(crate) probe: Option<Probe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub(crate) id: PropertiesId,
    pub(crate) of: Probed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probed {
    Name,
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clicked {
    Open,
    Select,
    Pick,
    Nothing,
}

impl PickerPart {
    pub fn start(&mut self, request: Box<PickRequest>, cx: &mut Context<Self>) {
        let mode = Mode::of(&request.kind);
        let first_filter = filter::first(&request);
        let name = cx.new(TextField::new);
        if let PickKind::Save { name: suggested } = &request.kind {
            let text = suggested.to_string_lossy();
            name.update(cx, |field, cx| {
                field.set_text(&text, cx);
                field.select_range(0..stem(OsStr::new(&*text)).len(), cx);
            });
        }
        let name_events = cx.subscribe(&name, |this, _, event, cx| {
            match event {
                TextFieldEvent::Submitted => this.accept(cx),
                TextFieldEvent::Cancelled => this.step_back(cx),
                TextFieldEvent::Changed => {
                    if let Some(pick) = &mut this.pick {
                        pick.conflict = None;
                        pick.problem = None;
                        pick.recheck = None;
                        pick.jump = None;
                        pick.placed = None;
                        pick.copied = None;
                        pick.enters = None;
                    }
                }
            }
            cx.notify();
        });
        let placed = match &request.kind {
            PickKind::Save { name } if is_plain_name(name) => Some(name.clone()),
            _ => None,
        };
        self.pick = Some(Picking {
            request,
            mode,
            name,
            conflict: None,
            problem: None,
            jump: None,
            copied: None,
            placed,
            recheck: None,
            filter: first_filter,
            filter_menu: false,
            quiet: false,
            naming: false,
            enters: None,
            folder: self.folder_of(cx),
            _name_events: name_events,
        });
        cx.notify();
    }

    pub fn id(&self) -> Option<PickId> {
        self.pick.as_ref().map(|pick| pick.request.id)
    }

    pub fn name(&self, cx: &App) -> Option<String> {
        let pick = self.pick.as_ref()?;
        Some(pick.name.read(cx).text().to_owned())
    }

    pub fn name_focus(&self, cx: &App) -> Option<FocusHandle> {
        let pick = self.pick.as_ref()?;
        Some(pick.name.read(cx).focus_handle(cx))
    }

    pub(crate) fn typed_to_search(&self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(pick) = &self.pick else { return false };
        let held = event.keystroke.modifiers;
        if pick.mode == Mode::Save || held.control || held.alt || held.platform || held.function {
            return false;
        }
        let Some(typed) = event.keystroke.key_char.clone() else {
            return false;
        };
        let text = pick.name.read(cx).text();
        let resting = !pick.naming
            && (text.is_empty()
                || pick
                    .copied
                    .as_ref()
                    .is_some_and(|(_, copied)| copied == text));
        let plain = !typed
            .chars()
            .any(|letter| letter.is_control() || letter.is_whitespace());
        if !resting || !plain || typed::starts_path(&typed) {
            return false;
        }
        self.host
            .nav
            .update(cx, |nav, cx| nav.search_typed(typed, cx));
        true
    }

    pub fn conflict(&self) -> Option<&Conflict> {
        self.pick.as_ref()?.conflict.as_ref()
    }

    pub fn problem(&self) -> Option<Problem> {
        self.pick.as_ref()?.problem
    }

    pub(crate) fn fails(&mut self, problem: Problem, cx: &mut Context<Self>) {
        if let Some(pick) = &mut self.pick {
            pick.problem = Some(problem);
            cx.notify();
        }
    }

    pub fn filter(&self) -> Option<usize> {
        self.pick.as_ref()?.filter
    }

    pub fn wanted(&self) -> Option<EntryKind> {
        Some(match self.pick.as_ref()?.mode {
            Mode::Folders => EntryKind::Folder,
            Mode::Files | Mode::Save => EntryKind::File,
        })
    }

    pub fn several(&self) -> bool {
        self.pick
            .as_ref()
            .is_none_or(|pick| matches!(pick.request.kind, PickKind::Open { multiple: true, .. }))
    }

    pub fn dims(&self, entry: &Entry) -> bool {
        self.pick
            .as_ref()
            .is_some_and(|pick| filter::dims(&pick.request, pick.mode, pick.filter, entry))
    }

    const fn clicked(&self, kind: EntryKind, only: bool, double: bool) -> Clicked {
        let Some(pick) = &self.pick else {
            return Clicked::Nothing;
        };
        match (kind, pick.mode, only) {
            (EntryKind::Folder, _, true) if double => Clicked::Open,
            (EntryKind::Folder, Mode::Folders, _) | (EntryKind::Folder, _, true) => Clicked::Select,
            (EntryKind::Folder, _, false) | (EntryKind::File, Mode::Folders, _) => Clicked::Nothing,
            (EntryKind::File, Mode::Files, true) if double => Clicked::Pick,
            (EntryKind::File, Mode::Files | Mode::Save, _) => Clicked::Select,
        }
    }

    pub fn pick_entry(&mut self, listing: ListingId, id: EntryId, cx: &mut Context<Self>) -> bool {
        if self.waiting(cx) || self.pick.as_ref().map(|pick| pick.mode) != Some(Mode::Files) {
            return false;
        }
        let path = {
            let entries = self.host.entries.read(cx);
            entries
                .listing()
                .filter(|shown| shown.id == listing)
                .and_then(|shown| {
                    let entry = entry_at(&shown.entries, id)
                        .filter(|entry| entry.kind == EntryKind::File)?;
                    match shown.folders {
                        Some(_) => Some(shown.path_of(entry)),
                        None => Some(self.folder_of(cx)?.join(&entry.name)),
                    }
                })
        };
        path.is_some_and(|path| self.answer_all(vec![path], cx))
    }

    fn step_back(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = &mut self.pick else { return };
        if mem::take(&mut pick.filter_menu) || pick.conflict.take().is_some() {
            return;
        }
        if self.host.entries.read(cx).searching() {
            self.host.entries.update(cx, |entries, cx| {
                entries.over_left(cx);
                entries.take_back(cx);
            });
        } else {
            self.cancel(cx);
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        drop(self.pick.take());
        self.host.nav.update(cx, Navigator::close);
    }

    pub fn answer(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        self.answer_all(vec![path], cx)
    }

    pub(crate) fn answer_all(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) -> bool {
        let Some(pick) = self.pick.take() else {
            return false;
        };
        let filter = pick.filter;
        pick.request
            .reply
            .answer(PickAnswer::Picked { paths, filter });
        self.host.nav.update(cx, Navigator::close);
        true
    }

    pub(crate) fn entering(&self, cx: &App) -> Option<PathBuf> {
        let wanted = self.pick.as_ref()?.enters.as_ref()?;
        let entries = self.host.entries.read(cx);
        let selected = lone_path(entries.listing()?, entries.selected_ids())?;
        (selected == *wanted).then_some(selected)
    }

    pub(crate) fn drop_greyed(&self, cx: &mut Context<Self>) {
        let greyed = {
            let entries = self.host.entries.read(cx);
            entries.selected().iter().any(|entry| self.dims(entry))
        };
        if greyed {
            self.host
                .entries
                .update(cx, |entries, cx| entries.select(Vec::new(), cx));
        }
    }

    pub(crate) fn waiting(&self, cx: &App) -> bool {
        self.host.entries.read(cx).asked().is_some()
    }

    pub(crate) fn folder_of(&self, cx: &App) -> Option<PathBuf> {
        let entries = self.host.entries.read(cx);
        entries
            .location()
            .and_then(Location::folder)
            .map(Path::to_path_buf)
    }

    pub(crate) fn go(&self, path: PathBuf, cx: &mut Context<Self>) {
        self.host
            .nav
            .update(cx, |nav, cx| nav.go(Location::Folder(path), cx));
    }

    fn selected_files(&self, cx: &App) -> Vec<(EntryId, String)> {
        let entries = self.host.entries.read(cx);
        entries
            .selected()
            .into_iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| (entry.id, entry.name.to_string_lossy().into_owned()))
            .collect()
    }

    pub(crate) fn selection_read_again(&mut self, cx: &mut Context<Self>) {
        let (ids, names): (Vec<EntryId>, Vec<String>) = self.selected_files(cx).into_iter().unzip();
        let text = names_text(&names);
        let Some(pick) = &mut self.pick else { return };
        if !ids.is_empty() && pick.name.read(cx).text() == text {
            pick.copied = Some((ids, text));
            return;
        }
        let naming = pick.naming;
        self.selection_changed(cx);
        if let Some(pick) = &mut self.pick {
            pick.naming = naming;
        }
    }

    pub(crate) fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let files = self.selected_files(cx);
        let (listing, ids) = {
            let entries = self.host.entries.read(cx);
            let ids: Vec<EntryId> = entries.selected().iter().map(|entry| entry.id).collect();
            (entries.listing().cloned(), ids)
        };
        let Some(pick) = &mut self.pick else { return };
        pick.naming = false;
        pick.problem = None;
        if mem::take(&mut pick.quiet) || pick.mode == Mode::Folders {
            cx.notify();
            return;
        }
        pick.conflict = None;
        pick.recheck = None;
        pick.jump = None;
        if files.is_empty() && !ids.is_empty() && pick.mode == Mode::Save {
            pick.enters = listing.as_ref().and_then(|shown| lone_path(shown, &ids));
            cx.notify();
            return;
        }
        pick.enters = None;
        let keeps_name = files.is_empty() && {
            let text = pick.name.read(cx).text();
            let copied = pick.copied.take().filter(|(_, copied)| copied == text);
            copied.is_none() || pick.mode == Mode::Save
        };
        if !keeps_name {
            let names: Vec<String> = files.iter().map(|(_, name)| name.clone()).collect();
            let text = names_text(&names);
            pick.name.update(cx, |field, cx| field.set_text(&text, cx));
            pick.copied =
                (!files.is_empty()).then(|| (files.into_iter().map(|(id, _)| id).collect(), text));
        }
        cx.notify();
    }

    fn selectable(&self, entry: &Entry, _: &App) -> bool {
        self.wanted()
            .is_none_or(|wanted| entry.kind == wanted && !self.dims(entry))
    }

    fn several_slot(&self, _: &App) -> bool {
        self.several()
    }

    fn dims_slot(&self, entry: &Entry, _: &App) -> bool {
        self.dims(entry)
    }

    fn focus(&self, cx: &App) -> Option<FocusHandle> {
        self.name_focus(cx)
    }

    fn listed(&mut self, listing: &Listing, reordered: bool, cx: &mut Context<Self>) {
        self.folder_opened(listing, reordered, cx);
    }

    fn refused(&mut self, _: ListingId, path: &Path, cx: &mut Context<Self>) {
        self.folder_refused(path, cx);
    }

    fn entry_clicked(
        &mut self,
        listing: ListingId,
        entry: &Entry,
        click: Click,
        cx: &mut Context<Self>,
    ) -> Option<ClickAnswer> {
        self.pick.as_ref()?;
        if self.dims(entry) {
            return Some(ClickAnswer::Done);
        }
        Some(match self.clicked(entry.kind, click.only, click.double) {
            Clicked::Open => ClickAnswer::Open,
            Clicked::Select => ClickAnswer::Select,
            Clicked::Pick => {
                self.pick_entry(listing, entry.id, cx);
                ClickAnswer::Done
            }
            Clicked::Nothing => ClickAnswer::Done,
        })
    }

    fn peeked(&mut self, event: &PropertiesEvent, cx: &mut Context<Self>) {
        match event {
            PropertiesEvent::Properties { id, properties } => {
                self.probed(*id, Ok(properties.may_add), cx);
            }
            PropertiesEvent::PropertiesUnreadable { id, reason, .. } => {
                self.probed(*id, Err(*reason), cx);
            }
            PropertiesEvent::SizeMeasured { .. }
            | PropertiesEvent::SpaceMeasured { .. }
            | PropertiesEvent::SpaceUnreadable { .. } => {}
        }
    }

    const fn resized(&mut self, size: Size<Pixels>, _: &mut Context<Self>) {
        if self.pick.is_some() {
            self.size = Some(size);
        }
    }

    fn closing(&mut self, cx: &mut Context<Self>) {
        let Some(value) = self
            .size
            .take()
            .and_then(|size| PickerState::default().with_picker(size).value())
        else {
            return;
        };
        self.host
            .kept
            .update(cx, |kept, _| kept.set(PICKER, &value));
    }
}

pub fn entry_at(entries: &[Entry], id: EntryId) -> Option<&Entry> {
    usize::try_from(id.0)
        .ok()
        .and_then(|index| entries.get(index))
}

fn lone_path(listing: &Listing, ids: &[EntryId]) -> Option<PathBuf> {
    let [id] = ids else { return None };
    Some(listing.path_of(entry_at(&listing.entries, *id)?))
}

impl Part for PickerPart {
    fn open(host: &Host, cx: &mut Context<Self>) -> Self {
        let selections = cx.subscribe(&host.entries, |this, _, _: &SelectionMade, cx| {
            this.selection_changed(cx);
        });
        Self {
            host: host.clone(),
            pick: None,
            size: None,
            _selections: selections,
        }
    }

    fn slots(slots: &mut Slots<Self>) {
        slots.selectable(Self::selectable);
        slots.several(Self::several_slot);
        slots.dims(Self::dims_slot);
        slots.focus(Self::focus);
        slots.listed(Self::listed);
        slots.refused(Self::refused);
        slots.clicked(Self::entry_clicked);
        slots.peek(Self::peeked);
        slots.resized(Self::resized);
        slots.closing(Self::closing);
        slots.started(Self::started);
        slots.dismissed(Self::cancel);
        slots.folder_picks(Self::pick_folder);
        slots.footer(Self::footer);
    }
}
