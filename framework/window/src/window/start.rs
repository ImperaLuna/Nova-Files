use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, Context, SharedString, UniformListScrollHandle};

use super::{MainWindow, ROOT_FOLDER, WindowEvent};
use crate::jump::TypeJump;
use nova_files_shell::Location;

impl MainWindow {
    pub fn open_start(&mut self, cx: &mut Context<Self>) {
        self.went_elsewhere();
        self.path_bar
            .update(cx, |bar, cx| bar.stop_typing(false, cx));
        self.start_instead(cx);
    }

    pub(super) fn start_instead(&mut self, cx: &mut Context<Self>) {
        self.history.leave();
        self.arrive_at_start(cx);
    }

    pub(super) fn arrive_at_start(&mut self, cx: &mut Context<Self>) {
        self.let_go_of_folder(cx);
        self.history.arrived(&Location::start());
        cx.emit(WindowEvent::StartShown);
        cx.notify();
    }

    pub(super) fn let_go_of_folder(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.asked = None;
        self.requested = None;
        self.forget_rows(cx);
        self.listing = None;
        self.listed_page = None;
        self.details = HashMap::new();
        self.selection = None;
        self.scroll = UniformListScrollHandle::new();
        self.jump = TypeJump::default();
        self.band = None;
        self.counted = SharedString::default();
        self.search_left(cx);
    }

    pub(super) fn used(&self, folder: &Path, cx: &mut App) {
        if self.picker() {
            return;
        }
        self.parts.used(folder, cx);
    }
}

pub(super) fn fallbacks(start: &Location, home: &Path, picker: bool) -> Vec<PathBuf> {
    let above = start
        .folder()
        .filter(|_| picker)
        .into_iter()
        .flat_map(|folder| folder.ancestors().skip(1))
        .take_while(|folder| folder.starts_with(home) && *folder != home);
    let mut tried_last_first: Vec<PathBuf> = above.map(Path::to_path_buf).collect();
    tried_last_first.extend([home.to_path_buf(), PathBuf::from(ROOT_FOLDER)]);
    tried_last_first.reverse();
    tried_last_first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tried(start: &str, picker: bool) -> Vec<PathBuf> {
        let start = Location::Folder(PathBuf::from(start));
        let mut order = fallbacks(&start, Path::new("/home/me"), picker);
        order.reverse();
        order
    }

    #[test]
    fn a_picker_falls_back_to_the_nearest_folder_under_home() {
        let nearest = ["/home/me/a/b", "/home/me/a", "/home/me", "/"];
        assert_eq!(tried("/home/me/a/b/gone", true), nearest.map(PathBuf::from));
        let home = ["/home/me", "/"].map(PathBuf::from);
        assert_eq!(tried("/mnt/usb/docs", true), home);
        assert_eq!(tried("/home/me", true), home);
        assert_eq!(tried("/home/me/a/b/gone", false), home);
    }
}
