use std::iter;
use std::path::Path;

use gpui::{App, Context, SharedString};
use nova_files_network_api::{Connected, Scheme, Share};
use nova_files_shell::assets::Icon;
use nova_files_shell::{Location, Look, RowItem, Scene, SidebarRow};

use crate::NetworkPart;
use crate::connecting::From;

const ROW_PREFIX: &str = "network-";
const OPEN: &str = "Open";
const NEW_TAB: &str = "Open in new tab";
const ALWAYS_SHOW: &str = "Always show";
const DISCONNECT: &str = "Disconnect";
const OFFLINE: &str = "offline";
const SFTP: &str = "SFTP";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownShare {
    pub share: Share,
    pub connected: Option<Connected>,
    pub kept: bool,
}

impl NetworkPart {
    pub fn shown(&self) -> Vec<ShownShare> {
        let kept = self.list.kept.iter().map(|share| ShownShare {
            share: share.clone(),
            connected: self.connected_as(share).cloned(),
            kept: true,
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

    fn keeps(&self, share: &Share) -> bool {
        self.list.kept.iter().any(|kept| kept.same_folder(share))
    }

    fn item(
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

    fn open_item(&self, shown: &ShownShare, from: From) -> RowItem {
        let (icon, label) = if from == From::RowInNewTab {
            (Icon::Plus, NEW_TAB)
        } else {
            (Icon::Open, OPEN)
        };
        let shown = shown.clone();
        self.item(icon, label, move |part, cx| part.open(&shown, from, cx))
    }

    fn disconnect_item(&self, share: &Share) -> RowItem {
        let share = share.clone();
        self.item(Icon::Eject, DISCONNECT, move |part, cx| {
            part.disconnect(share.clone(), false, cx);
        })
    }

    pub fn open(&mut self, shown: &ShownShare, from: From, cx: &mut Context<Self>) {
        match shown.connected.as_ref().map(|connected| &connected.start) {
            Some(_) if self.is_gone(&shown.share) => self.ask_about(shown.share.clone(), cx),
            Some(folder) if from == From::RowInNewTab => {
                let place = Location::Folder(folder.clone());
                self.host
                    .nav
                    .update(cx, |nav, cx| nav.open_in_new_tab(place, cx));
            }
            Some(folder) => self.go(folder.clone(), cx),
            None => self.open_share(shown.share.clone(), from, cx),
        }
    }
}

pub fn rows(part: &NetworkPart, scene: &Scene, _: &App) -> Vec<SidebarRow> {
    let here = scene.location.as_ref().and_then(Location::folder);
    part.shown()
        .into_iter()
        .enumerate()
        .filter(|(_, shown)| !scene.picker || shown.connected.is_some())
        .map(|(index, shown)| row(part, (index, &shown), (here, scene.picker)))
        .collect()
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
    let (number, look) = if gone {
        (OFFLINE.into(), Look::Danger)
    } else {
        let from = match shown.share.scheme {
            Scheme::Smb => shown.share.server.clone().into(),
            Scheme::Sftp => SFTP.into(),
        };
        (from, Look::Plain)
    };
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
        .map(|_| part.disconnect_item(&shown.share));
    row
}

pub fn row_menu(part: &NetworkPart, row: &str, _: &App) -> Vec<Vec<RowItem>> {
    let shown = row
        .strip_prefix(ROW_PREFIX)
        .and_then(|index| index.parse().ok())
        .and_then(|index: usize| part.shown().into_iter().nth(index));
    let Some(shown) = shown else {
        return Vec::new();
    };
    let (share, keep) = (shown.share.clone(), !shown.kept);
    let (icon, look) = if shown.kept {
        (Icon::Check, Look::On)
    } else {
        (Icon::Drive, Look::Plain)
    };
    let always = part
        .item(icon, ALWAYS_SHOW, move |part, _| {
            part.keep(share.clone(), keep);
        })
        .with_look(look);
    let disconnect = shown
        .connected
        .is_some()
        .then(|| part.disconnect_item(&shown.share));
    vec![
        vec![
            part.open_item(&shown, From::Row),
            part.open_item(&shown, From::RowInNewTab),
        ],
        iter::once(always).chain(disconnect).collect(),
    ]
}
