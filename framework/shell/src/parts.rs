use std::any::{Any, TypeId};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, Div, Entity, FocusHandle, KeyDownEvent, Pixels, RenderImage,
    ScrollEvent, SharedString, Size, Subscription, Window,
};
use nova_files_api::{ConflictKind, Entry, Event, Listing, ListingId, Order, Question};

use crate::assets::Icon;
use crate::jump::Jump;
use crate::layout::Layout;
use nova_files_messages::Envelope;

use crate::command::CommandSpec;
use crate::host::Host;
use crate::location::PageRef;
use crate::menu::{MenuAt, Placed, RowItem, SectionButton, SidebarAt, SidebarRow};
use crate::navigator::FolderPick;
use crate::opening::Opening;
use crate::part::{Applies, Asking, Card, Click, ClickAnswer, DropOver, Part, Slots, Staged};
use crate::path_bar::Crumb;
use crate::per_tab::TabId;
use crate::scene::Scene;
use crate::text::TextField;

mod cards;
mod column;
mod declared;
mod registry;
mod window;

pub use column::ShownColumn;
pub use registry::Parts;
pub use window::WindowParts;

trait OpenPart {
    fn peek(&self, envelope: &Envelope, cx: &mut App);
    fn deliver(&self, envelope: &Envelope, cx: &mut App) -> bool;
    fn bind(&self, root: Div) -> Div;
    fn applies(&self, spec: &CommandSpec, scene: &Scene, cx: &App) -> Option<bool>;
    fn menu(&self, at: MenuAt, scene: &Scene, cx: &App) -> Vec<Placed>;
    fn page(&self, page: &PageRef) -> Option<AnyView>;
    fn crumbs(&self, page: &PageRef, cx: &App) -> Option<Vec<Crumb>>;
    fn folder_look(&self, folder: &Path, cx: &App) -> Option<(SharedString, Icon)>;
    fn layout(&self, folder: &Path, cx: &App) -> Option<Layout>;
    fn column(&self, scene: &Scene, cx: &App) -> Option<ShownColumn>;
    fn sidebar(&self, at: SidebarAt, scene: &Scene, cx: &App) -> Vec<SidebarRow>;
    fn start_cards(&self) -> Vec<(u8, AnyView)>;
    fn bars(&self) -> Vec<(u8, AnyView)>;
    fn footers(&self) -> Vec<AnyView>;
    fn clicked(
        &self,
        listing: ListingId,
        entry: &Entry,
        click: Click,
        cx: &mut App,
    ) -> Option<ClickAnswer>;
    fn resized(&self, size: Size<Pixels>, cx: &mut App);
    fn started(&self, opening: &Opening, window: &mut Window, cx: &mut App);
    fn dismissed(&self, cx: &mut App);
    fn pick_folder(&self, pick: &FolderPick, folder: Option<&Path>, cx: &mut App) -> bool;
    fn overlays(&self) -> Vec<AnyView>;
    fn layers(&self) -> Vec<AnyView>;
    fn path_chips(&self) -> Vec<(u8, AnyView)>;
    fn list_view(&self, scene: &Scene, cx: &App) -> Option<AnyView>;
    fn island(&self, scene: &Scene, cx: &App) -> Option<AnyView>;
    fn asked(&self, asking: Option<Asking<'_>>, window: &mut Window, cx: &mut App);
    fn question(&self, question: &'static Question) -> Option<AnyView>;
    fn row_icon(&self, entry: &Entry, side: Pixels, cx: &App) -> Option<AnyElement>;
    fn marks_shown(&self, scene: &Scene, cx: &App) -> bool;
    fn row_mark(&self, entry: &Entry, cx: &App) -> Option<AnyElement>;
    fn row_picture(&self, entry: &Entry, cx: &App) -> Option<Arc<RenderImage>>;
    fn open_entry(&self, entry: &Entry, path: &Path, cx: &mut App) -> bool;
    fn enters(&self, folder: &Path, new_tab: bool, cx: &mut App) -> bool;
    fn addressed(&self, address: Option<&str>, cx: &mut App) -> bool;
    fn typed(&self, jump: &Jump, scene: &Scene, cx: &mut App) -> bool;
    fn key_down(&self, event: &KeyDownEvent, scene: &Scene, cx: &mut App) -> bool;
    fn wheel(&self, event: &ScrollEvent, cx: &mut App) -> bool;
    fn closing(&self, cx: &mut App);
    fn observe(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Subscription;
    fn watch(&self, event: &Event, cx: &mut App);
    fn empty_note(&self, scene: &Scene, cx: &App) -> Option<(Icon, SharedString)>;
    fn name_cell(&self, entry: &Entry, cx: &App) -> Option<AnyElement>;
    fn name_field(&self, entry: &Entry, cx: &App) -> Option<Entity<TextField>>;
    fn busy(&self, cx: &App) -> bool;
    fn lists(&self, page: &PageRef) -> bool;
    fn list_page(&self, page: &PageRef, id: ListingId, order: Order) -> Option<Envelope>;
    fn stage(
        &self,
        scene: &Scene,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement>;
    fn staged(
        &self,
        scene: &Scene,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Staged>;
    fn listed(&self, listing: &Listing, reordered: bool, cx: &mut App);
    fn takes_drops(&self, page: &PageRef) -> bool;
    fn drop_on(
        &self,
        page: &PageRef,
        paths: Vec<PathBuf>,
        cx: &mut App,
    ) -> Result<(), Vec<PathBuf>>;
    fn row_menu(&self, row: &str, cx: &App) -> Vec<Vec<RowItem>>;
    fn section_buttons(
        &self,
        at: SidebarAt,
        scene: &Scene,
        cx: &App,
    ) -> Vec<(&'static str, SectionButton)>;
    fn drop_label(&self, over: &DropOver<'_>, cx: &App) -> Option<SharedString>;
    fn drop_at(&self, over: &DropOver<'_>, cx: &mut App) -> bool;
    fn as_any(&self) -> &dyn Any;
    fn selectable(&self, entry: &Entry, cx: &App) -> bool;
    fn several(&self, cx: &App) -> bool;
    fn dims(&self, entry: &Entry, cx: &App) -> bool;
    fn focus(&self, cx: &App) -> Option<FocusHandle>;
    fn refused(&self, id: ListingId, path: &Path, cx: &mut App);
    fn used(&self, folder: &Path, cx: &mut App);
    fn rows_drawn(&self, id: ListingId, rows: &Range<usize>, cx: &mut App);
    fn rescaled(&self, scale_factor: f32, cx: &mut App);
    fn thumbnail_side(&self, side: u32, cx: &mut App);
    fn page_turned(&self, page: &PageRef, tab: TabId, turn: Turn, cx: &mut App);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Shown,
    Left,
}

struct Opened<P: Part> {
    entity: Entity<P>,
    host: Host,
    slots: Slots<P>,
    pages: Vec<(TypeId, AnyView)>,
    cards: Vec<(u8, AnyView)>,
    bars: Vec<(u8, AnyView)>,
    footers: Vec<AnyView>,
    overlays: Vec<AnyView>,
    layers: Vec<AnyView>,
    path_chips: Vec<(u8, AnyView)>,
    list_views: Vec<AnyView>,
    islands: Vec<AnyView>,
    questions: Vec<AnyView>,
}

fn first_applying<P: Part>(
    slots: &[(Applies<P>, Card<P>)],
    views: &[AnyView],
    (part, scene): (&P, &Scene),
    cx: &App,
) -> Option<AnyView> {
    slots
        .iter()
        .zip(views)
        .find(|((applies, _), _)| applies(part, scene, cx))
        .map(|(_, view)| view.clone())
}

impl<P: Part> OpenPart for Opened<P> {
    fn peek(&self, envelope: &Envelope, cx: &mut App) {
        let kind = envelope.kind();
        let peeks: Vec<_> = self
            .slots
            .peeks
            .iter()
            .filter(|(peeked, _)| *peeked == kind)
            .collect();
        if peeks.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for (_, see) in peeks {
                see(part, envelope, cx);
            }
        });
    }

    fn deliver(&self, envelope: &Envelope, cx: &mut App) -> bool {
        let Some(slot) = self.slots.events.get(&envelope.kind()) else {
            return false;
        };
        self.entity.update(cx, |part, cx| slot(part, envelope, cx));
        true
    }

    fn bind(&self, root: Div) -> Div {
        let root = self
            .slots
            .befores
            .iter()
            .fold(root, |root, before| before(root, &self.entity, &self.host));
        self.slots.commands.iter().fold(root, |root, command| {
            (command.bind)(root, &self.entity, &self.host)
        })
    }

    fn applies(&self, spec: &CommandSpec, scene: &Scene, cx: &App) -> Option<bool> {
        let command = self
            .slots
            .commands
            .iter()
            .find(|command| command.spec == spec)?;
        Some((command.applies)(self.entity.read(cx), scene, cx))
    }

    fn menu(&self, at: MenuAt, scene: &Scene, cx: &App) -> Vec<Placed> {
        let part = self.entity.read(cx);
        self.slots
            .menus
            .iter()
            .filter(|(place, ..)| *place == at)
            .map(|&(_, group, rank, items)| Placed::new(group, rank, items(part, scene, cx)))
            .collect()
    }

    fn page(&self, page: &PageRef) -> Option<AnyView> {
        self.pages
            .iter()
            .find(|(kind, _)| *kind == page.kind())
            .map(|(_, view)| view.clone())
    }

    fn crumbs(&self, page: &PageRef, cx: &App) -> Option<Vec<Crumb>> {
        let part = self.entity.read(cx);
        self.slots
            .crumbs
            .iter()
            .find_map(|crumbs| crumbs(part, page, cx))
    }

    fn folder_look(&self, folder: &Path, cx: &App) -> Option<(SharedString, Icon)> {
        let part = self.entity.read(cx);
        self.slots
            .folder_looks
            .iter()
            .find_map(|look| look(part, folder, cx))
    }

    fn layout(&self, folder: &Path, cx: &App) -> Option<Layout> {
        let part = self.entity.read(cx);
        self.slots
            .layouts
            .iter()
            .find_map(|layout| layout(part, folder, cx))
    }

    fn column(&self, scene: &Scene, cx: &App) -> Option<ShownColumn> {
        let part = self.entity.read(cx);
        let column = self
            .slots
            .columns
            .iter()
            .find_map(|column| column(part, scene, cx))?;
        let entity = self.entity.clone();
        let cell = column.cell;
        Some(ShownColumn {
            head: column.head,
            selector: column.selector,
            cell: Box::new(move |entry, cx| cell(entity.read(cx), entry, cx)),
        })
    }

    fn sidebar(&self, at: SidebarAt, scene: &Scene, cx: &App) -> Vec<SidebarRow> {
        let part = self.entity.read(cx);
        self.slots
            .sidebar
            .iter()
            .filter(|(place, _)| *place == at)
            .flat_map(|(_, rows)| rows(part, scene, cx))
            .collect()
    }

    fn start_cards(&self) -> Vec<(u8, AnyView)> {
        self.cards.clone()
    }

    fn bars(&self) -> Vec<(u8, AnyView)> {
        self.bars.clone()
    }

    fn footers(&self) -> Vec<AnyView> {
        self.footers.clone()
    }

    fn clicked(
        &self,
        listing: ListingId,
        entry: &Entry,
        click: Click,
        cx: &mut App,
    ) -> Option<ClickAnswer> {
        if self.slots.clicks.is_empty() {
            return None;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .clicks
                .iter()
                .find_map(|clicked| clicked(part, listing, entry, click, cx))
        })
    }

    fn resized(&self, size: Size<Pixels>, cx: &mut App) {
        if self.slots.resized.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for resized in &self.slots.resized {
                resized(part, size, cx);
            }
        });
    }

    fn started(&self, opening: &Opening, window: &mut Window, cx: &mut App) {
        if self.slots.started.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for started in &self.slots.started {
                started(part, opening, window, cx);
            }
        });
    }

    fn dismissed(&self, cx: &mut App) {
        if self.slots.dismissed.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for dismissed in &self.slots.dismissed {
                dismissed(part, cx);
            }
        });
    }

    fn pick_folder(&self, pick: &FolderPick, folder: Option<&Path>, cx: &mut App) -> bool {
        if self.slots.folder_picks.is_empty() {
            return false;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .folder_picks
                .iter()
                .any(|picks| picks(part, pick.clone(), folder.map(Path::to_path_buf), cx))
        })
    }

    fn overlays(&self) -> Vec<AnyView> {
        self.overlays.clone()
    }

    fn layers(&self) -> Vec<AnyView> {
        self.layers.clone()
    }

    fn path_chips(&self) -> Vec<(u8, AnyView)> {
        self.path_chips.clone()
    }

    fn list_view(&self, scene: &Scene, cx: &App) -> Option<AnyView> {
        let part = self.entity.read(cx);
        first_applying(&self.slots.list_views, &self.list_views, (part, scene), cx)
    }

    fn island(&self, scene: &Scene, cx: &App) -> Option<AnyView> {
        let part = self.entity.read(cx);
        first_applying(&self.slots.islands, &self.islands, (part, scene), cx)
    }

    fn asked(&self, asking: Option<Asking<'_>>, window: &mut Window, cx: &mut App) {
        let mine = |question: &'static Question| {
            asking.filter(|asking| asking.conflict.kind == ConflictKind::Asked(question))
        };
        let (shown, gone): (Vec<_>, Vec<_>) = self
            .slots
            .questions
            .iter()
            .partition(|(question, ..)| mine(question).is_some());
        self.entity.update(cx, |part, cx| {
            for (_, asks, _) in gone {
                asks(part, None, window, cx);
            }
            for (question, asks, _) in shown {
                asks(part, mine(question), window, cx);
            }
        });
    }

    fn question(&self, question: &'static Question) -> Option<AnyView> {
        self.slots
            .questions
            .iter()
            .zip(&self.questions)
            .find(|((asked, ..), _)| *asked == question)
            .map(|(_, view)| view.clone())
    }

    fn row_icon(&self, entry: &Entry, side: Pixels, cx: &App) -> Option<AnyElement> {
        let part = self.entity.read(cx);
        self.slots
            .row_icons
            .iter()
            .find_map(|icon| icon(part, entry, side, cx))
    }

    fn marks_shown(&self, scene: &Scene, cx: &App) -> bool {
        let part = self.entity.read(cx);
        self.slots
            .row_marks
            .iter()
            .any(|(shown, _)| shown(part, scene, cx))
    }

    fn row_mark(&self, entry: &Entry, cx: &App) -> Option<AnyElement> {
        let part = self.entity.read(cx);
        self.slots
            .row_marks
            .iter()
            .find_map(|(_, mark)| mark(part, entry, cx))
    }

    fn row_picture(&self, entry: &Entry, cx: &App) -> Option<Arc<RenderImage>> {
        let part = self.entity.read(cx);
        self.slots
            .row_pictures
            .iter()
            .find_map(|picture| picture(part, entry, cx))
    }

    fn closing(&self, cx: &mut App) {
        if self.slots.closing.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for closing in &self.slots.closing {
                closing(part, cx);
            }
        });
    }

    fn open_entry(&self, entry: &Entry, path: &Path, cx: &mut App) -> bool {
        if self.slots.opens.is_empty() {
            return false;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .opens
                .iter()
                .any(|opens| opens(part, entry, path, cx))
        })
    }

    fn enters(&self, folder: &Path, new_tab: bool, cx: &mut App) -> bool {
        self.entity.update(cx, |part, cx| {
            self.slots
                .enters
                .iter()
                .any(|enters| enters(part, folder, new_tab, cx))
        })
    }

    fn addressed(&self, address: Option<&str>, cx: &mut App) -> bool {
        self.entity.update(cx, |part, cx| {
            self.slots
                .addressed
                .iter()
                .any(|addressed| addressed(part, address, cx))
        })
    }

    fn typed(&self, jump: &Jump, scene: &Scene, cx: &mut App) -> bool {
        if self.slots.typed.is_empty() {
            return false;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .typed
                .iter()
                .any(|typed| typed(part, jump, scene, cx))
        })
    }

    fn key_down(&self, event: &KeyDownEvent, scene: &Scene, cx: &mut App) -> bool {
        if self.slots.key_downs.is_empty() {
            return false;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .key_downs
                .iter()
                .any(|key_down| key_down(part, event, scene, cx))
        })
    }

    fn wheel(&self, event: &ScrollEvent, cx: &mut App) -> bool {
        if self.slots.wheels.is_empty() {
            return false;
        }
        self.entity.update(cx, |part, cx| {
            self.slots.wheels.iter().any(|wheel| wheel(part, event, cx))
        })
    }

    fn observe(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Subscription {
        cx.observe(&self.entity, move |_, cx| changed(cx))
    }

    fn watch(&self, event: &Event, cx: &mut App) {
        if self.slots.watches.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for watch in &self.slots.watches {
                watch(part, event, cx);
            }
        });
    }

    fn empty_note(&self, scene: &Scene, cx: &App) -> Option<(Icon, SharedString)> {
        let part = self.entity.read(cx);
        self.slots
            .empty_notes
            .iter()
            .find_map(|note| note(part, scene, cx))
    }

    fn name_cell(&self, entry: &Entry, cx: &App) -> Option<AnyElement> {
        let part = self.entity.read(cx);
        self.slots
            .name_cells
            .iter()
            .find_map(|cell| cell(part, entry, cx))
    }

    fn name_field(&self, entry: &Entry, cx: &App) -> Option<Entity<TextField>> {
        let part = self.entity.read(cx);
        self.slots
            .name_fields
            .iter()
            .find_map(|field| field(part, entry, cx))
    }

    fn busy(&self, cx: &App) -> bool {
        let part = self.entity.read(cx);
        self.slots.busy.iter().any(|busy| busy(part, cx))
    }

    fn lists(&self, page: &PageRef) -> bool {
        self.slots
            .listing_pages
            .iter()
            .any(|(kind, _)| *kind == page.kind())
    }

    fn list_page(&self, page: &PageRef, id: ListingId, order: Order) -> Option<Envelope> {
        self.slots
            .listing_pages
            .iter()
            .find_map(|(_, list)| list(page, id, order))
    }

    fn stage(
        &self,
        scene: &Scene,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.entity.update(cx, |part, cx| {
            self.slots
                .stages
                .iter()
                .find_map(|stage| stage(part, scene, room, window, cx))
        })
    }

    fn staged(
        &self,
        scene: &Scene,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Staged> {
        if self.slots.stagings.is_empty() {
            return None;
        }
        self.entity.update(cx, |part, cx| {
            self.slots
                .stagings
                .iter()
                .find_map(|staged| staged(part, scene, room, window, cx))
        })
    }

    fn listed(&self, listing: &Listing, reordered: bool, cx: &mut App) {
        if self.slots.listed.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for listed in &self.slots.listed {
                listed(part, listing, reordered, cx);
            }
        });
    }

    fn takes_drops(&self, page: &PageRef) -> bool {
        self.slots
            .drops
            .iter()
            .any(|(kind, _)| *kind == page.kind())
    }

    fn drop_on(
        &self,
        page: &PageRef,
        paths: Vec<PathBuf>,
        cx: &mut App,
    ) -> Result<(), Vec<PathBuf>> {
        let Some((_, slot)) = self
            .slots
            .drops
            .iter()
            .find(|(kind, _)| *kind == page.kind())
        else {
            return Err(paths);
        };
        let slot = Rc::clone(slot);
        self.entity
            .update(cx, |part, cx| slot(part, page, paths, cx));
        Ok(())
    }

    fn row_menu(&self, row: &str, cx: &App) -> Vec<Vec<RowItem>> {
        let part = self.entity.read(cx);
        self.slots
            .row_menus
            .iter()
            .flat_map(|items| items(part, row, cx))
            .collect()
    }

    fn section_buttons(
        &self,
        at: SidebarAt,
        scene: &Scene,
        cx: &App,
    ) -> Vec<(&'static str, SectionButton)> {
        let part = self.entity.read(cx);
        self.slots
            .head_buttons
            .iter()
            .filter(|(place, _, _)| *place == at)
            .filter_map(|(_, id, button)| button(part, scene, cx).map(|item| (*id, item)))
            .collect()
    }

    fn drop_label(&self, over: &DropOver<'_>, cx: &App) -> Option<SharedString> {
        let part = self.entity.read(cx);
        self.slots
            .drop_targets
            .iter()
            .find_map(|(aim, _)| aim(part, over, cx))
    }

    fn drop_at(&self, over: &DropOver<'_>, cx: &mut App) -> bool {
        let part = self.entity.read(cx);
        let Some(&(_, take)) = self
            .slots
            .drop_targets
            .iter()
            .find(|(aim, _)| aim(part, over, cx).is_some())
        else {
            return false;
        };
        let (at, sources, modifiers) = (over.at.clone(), over.sources.to_vec(), over.modifiers);
        self.entity
            .update(cx, |part, cx| take(part, at, sources, modifiers, cx));
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn selectable(&self, entry: &Entry, cx: &App) -> bool {
        let part = self.entity.read(cx);
        self.slots
            .selectable
            .iter()
            .all(|selectable| selectable(part, entry, cx))
    }

    fn several(&self, cx: &App) -> bool {
        let part = self.entity.read(cx);
        self.slots.several.iter().all(|several| several(part, cx))
    }

    fn dims(&self, entry: &Entry, cx: &App) -> bool {
        let part = self.entity.read(cx);
        self.slots.dims.iter().any(|dims| dims(part, entry, cx))
    }

    fn focus(&self, cx: &App) -> Option<FocusHandle> {
        let part = self.entity.read(cx);
        self.slots.focus.iter().find_map(|focus| focus(part, cx))
    }

    fn refused(&self, id: ListingId, path: &Path, cx: &mut App) {
        if self.slots.refused.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for refused in &self.slots.refused {
                refused(part, id, path, cx);
            }
        });
    }

    fn used(&self, folder: &Path, cx: &mut App) {
        if self.slots.used.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for used in &self.slots.used {
                used(part, folder, cx);
            }
        });
    }

    fn rows_drawn(&self, id: ListingId, rows: &Range<usize>, cx: &mut App) {
        if self.slots.rows_drawn.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for drawn in &self.slots.rows_drawn {
                drawn(part, id, rows.clone(), cx);
            }
        });
    }

    fn rescaled(&self, scale_factor: f32, cx: &mut App) {
        if self.slots.rescaled.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for rescaled in &self.slots.rescaled {
                rescaled(part, scale_factor, cx);
            }
        });
    }

    fn thumbnail_side(&self, side: u32, cx: &mut App) {
        if self.slots.thumbnail_sides.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for changed in &self.slots.thumbnail_sides {
                changed(part, side, cx);
            }
        });
    }

    fn page_turned(&self, page: &PageRef, tab: TabId, turn: Turn, cx: &mut App) {
        let turns = match turn {
            Turn::Shown => &self.slots.pages_shown,
            Turn::Left => &self.slots.pages_left,
        };
        if turns.is_empty() {
            return;
        }
        self.entity.update(cx, |part, cx| {
            for turned in turns {
                turned(part, page, tab, cx);
            }
        });
    }
}
