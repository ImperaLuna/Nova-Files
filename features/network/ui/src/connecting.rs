use std::io::{self, Write as _};
use std::path::PathBuf;

use gpui::{App, Context};
use nova_files_network_api::{
    Address, Command, ConnectId, LoginAsked, NetworkFailure, NotAnAddress, Opened, Server, Share,
    Target, address,
};
use nova_files_shell::{Location, Navigator};

use crate::island::Said;
use crate::login::Card;
use crate::page::place;
use crate::{NetworkPart, Offer, Showing};

const ADDRESS: &str = "Address";
const FIXED_WIDTH_FONTS: [&str; 5] = [
    "JetBrains Mono",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Adwaita Mono",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    AddressBar,
    Row,
    RowInNewTab,
    Tree,
}

pub struct Connecting {
    pub id: ConnectId,
    pub address: Address,
    pub from: From,
    pub card: Option<Card>,
    pub key: Option<Key>,
}

pub struct Key {
    pub fingerprint: String,
    pub font: Option<&'static str>,
}

impl NetworkPart {
    pub(crate) fn addressed(&mut self, typed: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(text) = typed else {
            self.give_up(cx);
            return true;
        };
        if self.host.scene(cx).picker {
            return false;
        }
        match address::read(text) {
            Ok(address) => self.connect(address, From::AddressBar, cx),
            Err(NotAnAddress::OtherText) => return false,
            Err(NotAnAddress::Unreadable) => {
                self.failed(ADDRESS.to_owned(), (Said::Unreadable, None), cx);
                self.type_again(cx);
            }
        }
        true
    }

    pub(crate) fn open_share(&mut self, share: Share, from: From, cx: &mut Context<Self>) {
        self.connect_to(Target::Share(share), from, cx);
    }

    pub(crate) fn open_server(&mut self, server: Server, cx: &mut Context<Self>) {
        self.connect_to(Target::Server(server), From::Row, cx);
    }

    pub(crate) fn connect_for_tree(&mut self, to: Target, cx: &mut Context<Self>) {
        self.connect_to(to, From::Tree, cx);
    }

    fn connect_to(&mut self, to: Target, from: From, cx: &mut Context<Self>) {
        let inside = PathBuf::new();
        self.connect(Address { to, inside }, from, cx);
    }

    pub(crate) fn connect(&mut self, address: Address, from: From, cx: &mut Context<Self>) {
        if from != From::RowInNewTab {
            self.several = None;
        }
        if let Some(Showing::Connecting(before)) = &mut self.showing {
            if before.address == address {
                before.from = from;
                return;
            }
            self.show(None, cx);
        }
        let id = ConnectId(self.host.asks.next());
        let to = address.to.clone();
        self.send(Command::Connect { id, to });
        let connecting = Connecting {
            id,
            address,
            from,
            card: None,
            key: None,
        };
        self.show(Some(Showing::Connecting(connecting)), cx);
    }

    pub(crate) fn login_needed(
        &mut self,
        id: ConnectId,
        asked: LoginAsked,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Showing::Connecting(connecting)) = &mut self.showing else {
            return;
        };
        if connecting.id != id {
            return;
        }
        connecting.key = None;
        let before = connecting.card.take();
        let card = Card::new(asked, (again, before), cx);
        let field = card.first_empty(cx);
        connecting.card = Some(card);
        self.host.nav.update(cx, |nav, cx| nav.focus(field, cx));
    }

    pub(crate) fn key_unknown(&mut self, id: ConnectId, fingerprint: String, cx: &App) {
        if let Some(Showing::Connecting(connecting)) = &mut self.showing
            && connecting.id == id
        {
            let fonts = cx.text_system().all_font_names();
            let font = FIXED_WIDTH_FONTS
                .into_iter()
                .find(|font| fonts.iter().any(|name| name == font));
            connecting.card = None;
            connecting.key = Some(Key { fingerprint, font });
        }
    }

    pub(crate) fn connected(
        &mut self,
        id: ConnectId,
        result: Result<Opened, NetworkFailure>,
        cx: &mut Context<Self>,
    ) {
        let connecting = match self.showing.take() {
            Some(Showing::Connecting(connecting)) if connecting.id == id => connecting,
            other => {
                self.showing = other;
                return;
            }
        };
        let from = connecting.from;
        match result {
            Ok(_) if from == From::Tree => self.opened_for_tree(connecting.address.to, cx),
            Ok(opened) => {
                let (at, place) = match opened {
                    Opened::Share(connected) => {
                        let inside = &connecting.address.inside;
                        let folder = if inside.as_os_str().is_empty() {
                            connected.start
                        } else {
                            connected.folder.join(inside)
                        };
                        (folder.clone(), Location::Folder(folder))
                    }
                    Opened::Shares => {
                        let server = connecting.address.to.server();
                        (server.address().into(), place(server))
                    }
                };
                if from == From::RowInNewTab {
                    self.host
                        .nav
                        .update(cx, |nav, cx| nav.open_in_new_tab(place, cx));
                } else {
                    self.arriving = Some((at, from));
                    self.host.nav.update(cx, |nav, cx| nav.go(place, cx));
                }
            }
            Err(failure) => {
                if let NetworkFailure::Failed(words) = &failure {
                    writeln!(
                        io::stderr(),
                        "nova-files: the address stays closed: {words}"
                    )
                    .ok();
                }
                if from == From::RowInNewTab && self.open_next(cx) {
                    return;
                }
                let server = connecting.address.to.server();
                if let Some((said, offers)) = Said::of(&failure, connecting) {
                    self.failed(server.name, (said, offers), cx);
                }
                if from == From::AddressBar {
                    self.type_again(cx);
                }
            }
        }
    }

    pub(crate) fn failed(
        &mut self,
        name: String,
        (said, offers): (Said, Option<Offer>),
        cx: &mut Context<Self>,
    ) {
        let name = name.into();
        self.show(Some(Showing::Failed { name, said, offers }), cx);
    }

    pub(crate) fn lost(&mut self, share: Share, inside: PathBuf, cx: &mut Context<Self>) {
        let name = share.label().to_owned();
        let to = Target::Share(share);
        let again = Offer::Retry(Address { to, inside }, From::Row);
        self.failed(name, (Said::Gone, Some(again)), cx);
    }

    pub(crate) fn take_offer(&mut self, cx: &mut Context<Self>) {
        if let Some(Showing::Failed {
            offers: Some(offer),
            ..
        }) = self.showing.take()
        {
            match offer {
                Offer::Retry(address, from) => self.connect(address, from, cx),
                Offer::Shares(server) => self.open_server(server, cx),
            }
        }
    }

    pub(crate) fn give_up(&mut self, cx: &mut Context<Self>) -> Option<From> {
        let from = match &self.showing {
            Some(Showing::Connecting(connecting)) => Some(connecting.from),
            _ => None,
        };
        self.several = None;
        self.show(None, cx);
        from
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.give_up(cx) == Some(From::AddressBar) {
            self.type_again(cx);
        } else {
            self.focus_list(cx);
        }
    }

    pub(crate) fn type_again(&self, cx: &mut Context<Self>) {
        self.host.nav.update(cx, Navigator::type_again);
    }

    pub(crate) fn focus_list(&self, cx: &mut Context<Self>) {
        self.host.nav.update(cx, Navigator::focus_list);
    }
}
