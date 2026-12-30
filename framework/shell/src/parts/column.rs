use gpui::{AnyElement, App, SharedString};
use nova_files_api::Entry;

type ShownCell = Box<dyn Fn(&Entry, &App) -> Option<AnyElement>>;

pub struct ShownColumn {
    pub head: SharedString,
    pub selector: &'static str,
    pub(super) cell: ShownCell,
}

impl ShownColumn {
    pub fn cell(&self, entry: &Entry, cx: &App) -> Option<AnyElement> {
        (self.cell)(entry, cx)
    }
}
