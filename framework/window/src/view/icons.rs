use std::ops::Range;

use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    StyledText, div, prelude::FluentBuilder as _, transparent_black, uniform_list,
};
use nova_files_api::{EntryId, Listing, ListingId};

use super::full_name::full_name_on_hover;
use super::row::{cursor_ring, detail, drags, entry_icon_sized, folder_aim, opens_file_menu};
use super::sheet::rename_box;
use crate::theme::{Colors, opacity, radius, size, text};
use crate::window::{DraggedRow, MainWindow};
use nova_files_shell::{Grid, NAME_LINES};

impl MainWindow {
    pub(super) fn icons(&self, grid: Grid, cx: &Context<Self>) -> impl IntoElement {
        let len = self
            .listing
            .as_ref()
            .map_or(0, |listing| listing.entries.len());
        uniform_list(
            "entries",
            grid.lines(len),
            cx.processor(move |this, lines: Range<usize>, window, cx| {
                this.rows_drawn((lines.clone(), grid), window, cx);
                let Some(listing) = &this.listing else {
                    return Vec::new();
                };
                let len = listing.entries.len();
                lines
                    .map(|line| {
                        div()
                            .flex()
                            .w_full()
                            .h(grid.cell.height)
                            .children(
                                grid.entries_of(&(line..line + 1), len)
                                    .map(|index| this.icon_cell(listing, index, grid, cx)),
                            )
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .pb(size::ISLAND_CLEARANCE)
    }

    pub(super) fn icon_cell(
        &self,
        listing: &Listing,
        index: usize,
        grid: Grid,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(entry) = listing.entries.get(index) else {
            return div().into_any_element();
        };
        let colors = Colors::of(cx);
        let at = (listing.id, entry.id);
        let row = self.entry_drag(at, entry, cx);
        let name = entry.name.to_string_lossy().into_owned();
        let hidden = entry.is_hidden();
        let folder_at = folder_aim(listing, entry, &name);
        let picture = div()
            .debug_selector(move || format!("icon-{index}"))
            .flex_none()
            .when(hidden, |slot| slot.opacity(opacity::HIDDEN))
            .child(
                self.parts
                    .row_icon(entry, grid.icon, cx)
                    .unwrap_or_else(|| {
                        entry_icon_sized(self.row_icon(index, entry.kind), grid.icon, &colors)
                            .into_any_element()
                    }),
            );
        let picture = opens_file_menu(div().flex_none(), at, cx)
            .when(grid.names && grid.beside, |slot| slot.pr(size::NAME_GAP))
            .when(grid.names && !grid.beside, |slot| {
                slot.pb(size::ICON_NAME_GAP)
            })
            .child(picture);
        let label = grid.names.then(|| {
            if let Some(cell) = self.parts.name_cell(entry, cx) {
                return opens_file_menu(div(), at, cx)
                    .when(!grid.beside, |slot| slot.flex_none().w_full())
                    .child(cell)
                    .into_any_element();
            }
            self.parts.name_field(entry, cx).map_or_else(
                || {
                    self.cell_name((index, at), name, grid, cx)
                        .into_any_element()
                },
                |field| {
                    rename_box(field, &colors)
                        .when(!grid.beside, |field| field.flex_none().w_full().ml_0())
                        .into_any_element()
                },
            )
        });
        cell(index, at, grid, cx)
            .when(hidden, |cell| cell.text_color(colors.text_dim))
            .when_some(folder_at, |cell, at| self.folder_target(cell, at, cx))
            .when(self.selects(at), |cell| {
                cell.bg(colors.selected).text_color(colors.text)
            })
            .when(self.selects(at) || !grid.names, |cell| {
                opens_file_menu(cell, at, cx)
            })
            .child(
                item(index, at, grid, row, cx)
                    .child(picture)
                    .children(label),
            )
            .when(self.cursor() == Some(index), |cell| {
                cell.child(cursor_ring(&colors))
            })
            .when(self.dims(index, cx), |cell| cell.opacity(opacity::DIMMED))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.row_clicked(at, event, window, cx);
            }))
            .on_aux_click(cx.listener(move |this, event, _, cx| {
                this.entry_aux_clicked(at, event, cx);
            }))
            .into_any_element()
    }

    fn cell_name(
        &self,
        (index, at): (usize, (ListingId, EntryId)),
        name: String,
        grid: Grid,
        cx: &Context<Self>,
    ) -> Div {
        let handle = opens_file_menu(div(), at, cx)
            .debug_selector(move || format!("name-{index}"))
            .min_w_0()
            .max_w_full()
            .text_size(text::BODY);
        if grid.beside {
            let size_text = self
                .columns(index)
                .map(|columns| columns.size)
                .unwrap_or_default();
            return div()
                .flex()
                .flex_col()
                .items_start()
                .flex_1()
                .min_w_0()
                .child(handle.truncate().child(cut_name(index, name)))
                .child(detail(size_text, &Colors::of(cx)));
        }
        div().flex().justify_center().w_full().child(
            handle
                .px(size::ICON_NAME_OVERRUN)
                .text_center()
                .line_height(size::ICON_NAME_LINE)
                .line_clamp(NAME_LINES)
                .text_ellipsis()
                .child(cut_name(index, name)),
        )
    }
}

fn cut_name(index: usize, name: String) -> impl IntoElement {
    let name = SharedString::from(name);
    full_name_on_hover(("name", index), StyledText::new(name.clone()), name)
}

fn item(
    index: usize,
    at: (ListingId, EntryId),
    grid: Grid,
    row: Option<DraggedRow>,
    cx: &Context<MainWindow>,
) -> Stateful<Div> {
    drags(div().id(("item", index)), at, row, cx)
        .flex()
        .w_full()
        .items_center()
        .when(!grid.beside, |item| item.flex_col().justify_start())
}

fn cell(
    index: usize,
    at: (ListingId, EntryId),
    grid: Grid,
    cx: &Context<MainWindow>,
) -> Stateful<Div> {
    let colors = Colors::of(cx);
    div()
        .id(("entry", index))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.entry_pressed(at, event.modifiers, cx);
            }),
        )
        .debug_selector(move || format!("entry-{index}"))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .when(!grid.beside, |cell| cell.flex_col().justify_start())
        .m(size::ICON_CELL_APART)
        .w(grid.cell.width - size::ICON_CELL_APART - size::ICON_CELL_APART)
        .h(grid.cell.height - size::ICON_CELL_APART - size::ICON_CELL_APART)
        .p(size::ICON_CELL_PAD - size::DROP_EDGE - size::ICON_CELL_APART)
        .border(size::DROP_EDGE)
        .border_color(transparent_black())
        .rounded(radius::ROW)
        .hover(|cell| cell.bg(colors.hover))
}
