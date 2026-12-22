use gpui::Pixels;
use nova_files_api::SortKey;
pub use nova_files_shell::format::{modified, size};

use crate::theme::size::{COLUMN_GAP, NAME_NARROWEST};

const GIVE_WAY: [SortKey; 3] = [SortKey::Kind, SortKey::Size, SortKey::Modified];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnText {
    pub kind: String,
    pub modified: String,
    pub size: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnWidths {
    pub part: Option<Pixels>,
    pub folder: Option<Pixels>,
    pub kind: Option<Pixels>,
    pub modified: Option<Pixels>,
    pub size: Option<Pixels>,
}

impl ColumnWidths {
    #[must_use]
    pub fn fitted(mut self, room: Pixels, sorted: Option<SortKey>) -> Self {
        for key in GIVE_WAY {
            if self.name_room(room) >= NAME_NARROWEST {
                break;
            }
            if sorted != Some(key) {
                self.give_way(key);
            }
        }
        self
    }

    pub fn spare(
        mut self,
        dragged: Option<SortKey>,
        room: Pixels,
        sorted: Option<SortKey>,
    ) -> Pixels {
        for key in GIVE_WAY {
            if dragged == Some(key) {
                break;
            }
            if sorted != Some(key) {
                self.give_way(key);
            }
        }
        self.name_room(room) - NAME_NARROWEST
    }

    fn name_room(&self, room: Pixels) -> Pixels {
        [self.part, self.folder, self.kind, self.modified, self.size]
            .into_iter()
            .flatten()
            .fold(room, |left, width| left - width - COLUMN_GAP)
    }

    const fn give_way(&mut self, key: SortKey) {
        match key {
            SortKey::Kind => self.kind = None,
            SortKey::Modified => self.modified = None,
            SortKey::Size => self.size = None,
            SortKey::Name => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    fn widths(folder: Option<f32>) -> ColumnWidths {
        ColumnWidths {
            part: None,
            folder: folder.map(px),
            kind: Some(px(140.0)),
            modified: Some(px(150.0)),
            size: Some(px(92.0)),
        }
    }

    fn shown(widths: ColumnWidths) -> (bool, bool, bool) {
        (
            widths.kind.is_some(),
            widths.modified.is_some(),
            widths.size.is_some(),
        )
    }

    #[test]
    fn every_column_shows_where_names_have_room() {
        assert_eq!(widths(None).fitted(px(816.0), None), widths(None));
    }

    #[test]
    fn the_type_goes_first_then_the_size_then_the_date() {
        let fitted = |room, folder| shown(widths(folder).fitted(px(room), None));
        assert_eq!(fitted(616.0, None), (false, true, true));
        assert_eq!(fitted(616.0, Some(200.0)), (false, true, false));
        assert_eq!(fitted(440.0, Some(200.0)), (false, false, false));
    }

    #[test]
    fn a_column_may_push_out_those_that_give_way_before_it() {
        let room = px(616.0);
        let spare = |dragged| widths(None).spare(dragged, room, None);
        assert_eq!(spare(Some(SortKey::Kind)), px(-28.0));
        assert_eq!(spare(Some(SortKey::Size)), px(126.0));
        assert_eq!(spare(Some(SortKey::Modified)), px(232.0));
        assert_eq!(widths(Some(200.0)).spare(None, room, None), px(182.0));
    }

    #[test]
    fn a_column_as_wide_as_it_may_get_still_shows() {
        let room = px(616.0);
        let mut wide = widths(None);
        let spare = wide.spare(Some(SortKey::Modified), room, None);
        wide.modified = wide.modified.map(|width| width + spare);
        assert_eq!(shown(wide.fitted(room, None)), (false, true, false));
    }

    #[test]
    fn the_column_sorted_by_stays() {
        let fitted = widths(Some(200.0)).fitted(px(616.0), Some(SortKey::Size));
        assert_eq!(shown(fitted), (false, false, true));
    }

    #[test]
    fn names_keep_their_room_beside_a_searchs_folders() {
        let fitted = widths(Some(200.0)).fitted(px(616.0), None);
        assert!(fitted.name_room(px(616.0)) >= NAME_NARROWEST);
    }
}
