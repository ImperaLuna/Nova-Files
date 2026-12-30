use std::path::Path;

use gpui::{App, Context, SharedString};
use nova_files_network_api::{Connected, Scheme, Server, Share, Target};
use nova_files_shell::assets::Icon;
use nova_files_shell::{Location, Look, RowItem, Scene, SidebarRow};

use crate::NetworkPart;
use crate::connecting::From;
use crate::page::{SharesPage, place};

const ROW_PREFIX: &str = "network-";
pub const OPEN: &str = "Open";
const NEW_TAB: &str = "Open in new tab";
const ALWAYS_SHOW: &str = "Always show";
const ALWAYS_SHOW_SERVER: &str = "Always show server";
const DISCONNECT: &str = "Disconnect";
const OFFLINE: &str = "offline";
const SMB: &str = "SMB";
const SFTP: &str = "SFTP";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownShare {
    pub share: Share,
    pub connected: Option<Connected>,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Share(ShownShare),
    Server(Server),
}

impl NetworkPart {
    pub fn shown(&self) -> Vec<Shown> {
        let folders = self.folders();
        let mut shown = Vec::new();
        for server in self.kept_servers() {
            shown.push(Shown::Server(server.clone()));
            let own = folders
                .iter()
                .filter(|folder| folder.kept && folder.share.on().same_server(server));
            shown.extend(own.cloned().map(Shown::Share));
        }
        let rest = folders
            .into_iter()
            .filter(|folder| !self.keeps_server(&folder.share.on()));
        shown.extend(rest.map(Shown::Share));
        shown
    }

    fn connected_folders(&self) -> Vec<Shown> {
        self.folders()
            .into_iter()
            .filter(|folder| folder.connected.is_some())
            .map(Shown::Share)
            .collect()
    }

    fn folders(&self) -> Vec<ShownShare> {
        let kept = self.list.kept.iter().filter_map(|kept| match kept {
            Target::Share(share) => Some(ShownShare {
                share: share.clone(),
                connected: self.connected_as(share).cloned(),
                kept: true,
            }),
            Target::Server(_) => None,
        });
        let others = self
            .list
            .connected
            .iter()
            .filter(|connected| !self.keeps(&connected.share))
            .map(|connected| ShownShare {
                share: connected.share.clone(),
                connected: Some(connected.clone()),
                kept: false,
            });
        kept.chain(others).collect()
    }

    pub(crate) fn keeps(&self, share: &Share) -> bool {
        let is_it = |kept: &Target| matches!(kept, Target::Share(kept) if kept.same_folder(share));
        self.list.kept.iter().any(is_it)
    }

    fn kept_servers(&self) -> impl Iterator<Item = &Server> {
        self.list.kept.iter().filter_map(|kept| match kept {
            Target::Server(server) => Some(server),
            Target::Share(_) => None,
        })
    }

    pub(crate) fn keeps_server(&self, server: &Server) -> bool {
        self.kept_servers().any(|kept| kept.same_server(server))
    }

    pub(crate) fn item(
        &self,
        icon: Icon,
        label: &'static str,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> RowItem {
        let part = self.this.clone();
        RowItem::new(icon, label, move |cx| {
            part.update(cx, |part, cx| run(part, cx)).ok();
        })
    }

    pub(crate) fn open_item(&self, shown: &ShownShare, from: From) -> RowItem {
        let (icon, label) = open_words(from);
        let shown = shown.clone();
        self.item(icon, label, move |part, cx| part.open(&shown, from, cx))
    }

    pub(crate) fn open_server_item(&self, server: &Server, from: From) -> RowItem {
        let (icon, label) = open_words(from);
        let server = server.clone();
        self.item(icon, label, move |part, cx| {
            part.open_list(&server, from, cx);
        })
    }

    fn disconnect_item(&self, target: Target) -> RowItem {
        self.item(Icon::Eject, DISCONNECT, move |part, cx| {
            part.disconnect(target.clone(), false, cx);
        })
    }

    fn keep_item(&self, target: Target, (icon, label): (Icon, &'static str)) -> RowItem {
        let kept = match &target {
            Target::Share(share) => self.keeps(share),
            Target::Server(server) => self.keeps_server(server),
        };
        let (icon, look) = if kept {
            (Icon::Check, Look::On)
        } else {
            (icon, Look::Plain)
        };
        self.item(icon, label, move |part, _| {
            part.keep(target.clone(), !kept);
        })
        .with_look(look)
    }

    fn open_list(&mut self, server: &Server, from: From, cx: &mut Context<Self>) {
        let list = place(server.clone());
        if let Some(gone) = self.if_all_gone(server).cloned() {
            let row = Target::Server(server.clone());
            self.ask_about(gone, (row, Some(list)), cx);
        } else if from == From::RowInNewTab {
            self.host
                .nav
                .update(cx, |nav, cx| nav.open_in_new_tab(list, cx));
        } else {
            self.go(list, cx);
        }
    }

    pub fn open(&mut self, shown: &ShownShare, from: From, cx: &mut Context<Self>) {
        match shown.connected.as_ref().map(|connected| &connected.start) {
            Some(folder) if self.is_gone(&shown.share) => {
                let wanted = Location::Folder(folder.clone());
                let row = Target::Share(shown.share.clone());
                self.ask_about(shown.share.clone(), (row, Some(wanted)), cx);
            }
            Some(folder) if from == From::RowInNewTab => {
                let place = Location::Folder(folder.clone());
                self.host
                    .nav
                    .update(cx, |nav, cx| nav.open_in_new_tab(place, cx));
            }
            Some(folder) => self.go(Location::Folder(folder.clone()), cx),
            None => self.open_share(shown.share.clone(), from, cx),
        }
    }
}

const fn open_words(from: From) -> (Icon, &'static str) {
    match from {
        From::RowInNewTab => (Icon::Plus, NEW_TAB),
        From::Row | From::AddressBar | From::Tree => (Icon::Open, OPEN),
    }
}

pub fn rows(part: &NetworkPart, scene: &Scene, _: &App) -> Vec<SidebarRow> {
    let shown = if scene.picker {
        part.connected_folders()
    } else {
        part.shown()
    };
    let here = scene.location.as_ref();
    shown
        .into_iter()
        .enumerate()
        .map(|(index, shown)| match shown {
            Shown::Share(shown) => {
                let here = here.and_then(Location::folder);
                row(part, (index, &shown), (here, scene.picker))
            }
            Shown::Server(server) => server_row(part, (index, &server), here),
        })
        .collect()
}

fn server_row(
    part: &NetworkPart,
    (index, server): (usize, &Server),
    here: Option<&Location>,
) -> SidebarRow {
    let id = format!("{ROW_PREFIX}{index}");
    let name = SharedString::from(server.name.clone());
    let gone = part.if_all_gone(server).is_some();
    let row = if gone {
        let open = part.open_server_item(server, From::Row);
        SidebarRow::acting(id, Icon::Network, name, open)
            .on_new_tab(part.open_server_item(server, From::RowInNewTab))
    } else {
        SidebarRow::new(id, Icon::Network, name, place(server.clone()))
    };
    let on_list = here
        .and_then(Location::page::<SharesPage>)
        .is_some_and(|page| page.server.same_server(server));
    let inside = here.and_then(Location::folder).is_some_and(|here| {
        part.connected_on(server)
            .filter(|connected| !part.keeps(&connected.share))
            .any(|connected| here.starts_with(&connected.folder))
    });
    let (number, look) = state(gone, SMB.into());
    let mut row = row
        .rank(SidebarRow::OWN)
        .number(Some(number))
        .number_look(look)
        .here(on_list || inside);
    row.button = part
        .connected_on(server)
        .next()
        .map(|_| part.disconnect_item(Target::Server(server.clone())));
    row
}

fn state(gone: bool, otherwise: SharedString) -> (SharedString, Look) {
    if gone {
        (OFFLINE.into(), Look::Danger)
    } else {
        (otherwise, Look::Plain)
    }
}

fn row(
    part: &NetworkPart,
    (index, shown): (usize, &ShownShare),
    (here, picker): (Option<&Path>, bool),
) -> SidebarRow {
    let id = format!("{ROW_PREFIX}{index}");
    let name = SharedString::from(shown.share.label().to_owned());
    let gone = part.is_gone(&shown.share);
    let row = match &shown.connected {
        Some(connected) if !gone || picker => {
            let start = Location::Folder(connected.start.clone());
            SidebarRow::new(id, Icon::Network, name, start)
        }
        _ => SidebarRow::acting(id, Icon::Network, name, part.open_item(shown, From::Row))
            .on_new_tab(part.open_item(shown, From::RowInNewTab)),
    };
    let from = match shown.share.scheme {
        Scheme::Smb => shown.share.server.clone().into(),
        Scheme::Sftp => SFTP.into(),
    };
    let (number, look) = state(gone, from);
    let inside = shown
        .connected
        .as_ref()
        .zip(here)
        .is_some_and(|(connected, here)| here.starts_with(&connected.folder));
    let mut row = row
        .rank(SidebarRow::OWN)
        .number(Some(number))
        .number_look(look)
        .here(inside);
    row.button = shown
        .connected
        .as_ref()
        .filter(|_| !picker)
        .map(|_| part.disconnect_item(Target::Share(shown.share.clone())));
    row
}

pub fn row_menu(part: &NetworkPart, row: &str, _: &App) -> Vec<Vec<RowItem>> {
    let shown = row
        .strip_prefix(ROW_PREFIX)
        .and_then(|index| index.parse().ok())
        .and_then(|index: usize| part.shown().into_iter().nth(index))
        .or_else(|| part.tree_shown(row));
    let (open, target, connected) = match &shown {
        None => return Vec::new(),
        Some(Shown::Share(shown)) => (
            [From::Row, From::RowInNewTab].map(|from| part.open_item(shown, from)),
            Target::Share(shown.share.clone()),
            shown.connected.is_some(),
        ),
        Some(Shown::Server(server)) => (
            [From::Row, From::RowInNewTab].map(|from| part.open_server_item(server, from)),
            Target::Server(server.clone()),
            part.connected_on(server).next().is_some(),
        ),
    };
    let share = matches!(target, Target::Share(_))
        .then(|| part.keep_item(target.clone(), (Icon::Drive, ALWAYS_SHOW)));
    let server = target.server();
    let server = (server.scheme == Scheme::Smb).then(|| {
        let words = (Icon::Network, ALWAYS_SHOW_SERVER);
        part.keep_item(Target::Server(server), words)
    });
    let disconnect = connected.then(|| part.disconnect_item(target));
    vec![
        open.into(),
        share.into_iter().chain(server).chain(disconnect).collect(),
    ]
}
