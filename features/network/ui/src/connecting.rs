use std::io::{self, Write as _};
use std::path::PathBuf;

use gpui::Context;
use nova_files_network_api::{
    Address, Command, ConnectId, LoginAsked, NetworkFailure, NotAnAddress, Share, address,
};
use nova_files_shell::{Location, Navigator};

use crate::island::Said;
use crate::login::Card;
use crate::{NetworkPart, Showing};

const ADDRESS: &str = "Address";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    AddressBar,
    Row,
    RowInNewTab,
}

pub struct Connecting {
    pub id: ConnectId,
    pub address: Address,
    pub from: From,
    pub card: Option<Card>,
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
            Err(NotAnAddress::NoShare { server }) => {
                self.failed(server, (Said::NoShareTyped, None), cx);
                self.type_again(cx);
            }
            Err(NotAnAddress::Unreadable) => {
                self.failed(ADDRESS.to_owned(), (Said::Unreadable, None), cx);
                self.type_again(cx);
            }
        }
        true
    }

    pub(crate) fn open_share(&mut self, share: Share, from: From, cx: &mut Context<Self>) {
        let address = Address {
            share,
            inside: PathBuf::new(),
        };
        self.connect(address, from, cx);
    }

    pub(crate) fn connect(&mut self, address: Address, from: From, cx: &mut Context<Self>) {
        if let Some(Showing::Connecting(before)) = &mut self.showing {
            if before.address == address {
                before.from = from;
                return;
            }
            let before = before.id;
            self.send(Command::Cancel(before));
        }
        let id = ConnectId(self.host.asks.next());
        let share = address.share.clone();
        self.send(Command::Connect { id, share });
        let connecting = Connecting {
            id,
            address,
            from,
            card: None,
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
        let before = connecting.card.take();
        let card = Card::new(asked, (again, before), cx);
        let field = card.first_empty(cx);
        connecting.card = Some(card);
        self.host.nav.update(cx, |nav, cx| nav.focus(field, cx));
    }

    pub(crate) fn connected(
        &mut self,
        id: ConnectId,
        result: Result<PathBuf, NetworkFailure>,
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
            Ok(folder) => {
                let folder = folder.join(&connecting.address.inside);
                if from == From::RowInNewTab {
                    let place = Location::Folder(folder);
                    self.host
                        .nav
                        .update(cx, |nav, cx| nav.open_in_new_tab(place, cx));
                } else {
                    self.arriving = (from == From::AddressBar).then(|| folder.clone());
                    self.go(folder, cx);
                }
            }
            Err(failure) => {
                if let NetworkFailure::Failed(words) = &failure {
                    writeln!(io::stderr(), "nova-files: the share stays closed: {words}").ok();
                }
                let share = connecting.address.share.clone();
                let (said, retries) = Said::of(&failure, share.name);
                if let Some(said) = said {
                    let retry = retries.then_some(connecting);
                    self.failed(share.server, (said, retry), cx);
                }
                if from == From::AddressBar {
                    self.type_again(cx);
                }
            }
        }
    }

    fn failed(
        &mut self,
        name: String,
        (said, retry): (Said, Option<Connecting>),
        cx: &mut Context<Self>,
    ) {
        let name = name.into();
        self.show(Some(Showing::Failed { name, said, retry }), cx);
    }

    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(Showing::Failed {
            retry: Some(before),
            ..
        }) = self.showing.take()
        {
            self.connect(before.address, before.from, cx);
        }
    }

    pub(crate) fn give_up(&mut self, cx: &mut Context<Self>) -> Option<From> {
        let from = match &self.showing {
            Some(Showing::Connecting(connecting)) => {
                self.send(Command::Cancel(connecting.id));
                Some(connecting.from)
            }
            _ => None,
        };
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
