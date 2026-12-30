use std::collections::VecDeque;
use std::path::Path;

use gpui::Context;
use nova_files_network_api::Share;

use crate::NetworkPart;
use crate::connecting::From;
use crate::rows::ShownShare;

impl NetworkPart {
    pub(crate) fn open_in_tab(&mut self, share: Share, cx: &mut Context<Self>) {
        let first = self.several.is_none();
        self.several.get_or_insert_default().push_back(share);
        if first {
            self.open_next(cx);
        }
    }

    pub(crate) fn open_next(&mut self, cx: &mut Context<Self>) -> bool {
        let next = self.several.as_mut().and_then(VecDeque::pop_front);
        let Some(share) = next else {
            self.several = None;
            return false;
        };
        let shown = ShownShare {
            folder: self.folder_of(&share).map(Path::to_path_buf),
            kept: false,
            share,
        };
        if self.is_gone(&shown.share) {
            self.several = None;
        }
        self.open(&shown, From::RowInNewTab, cx);
        true
    }

    pub(crate) fn arrived_in_tab(&mut self, cx: &mut Context<Self>) {
        if self.several.is_some() && self.connecting().is_none() {
            self.open_next(cx);
        }
    }
}
