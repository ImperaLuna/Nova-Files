use std::path::Path;
use std::time::Duration;

use gpui::Context;
use nova_files_api::ListingId;
use nova_files_network_api::{Command, Server, Share, Target};
use nova_files_shell::{Location, Navigator};

use crate::connecting::From;
use crate::island::Said;
use crate::page::{SharesPage, server_at};
use crate::{NetworkPart, Showing, Timer};

pub const SHOWS_AFTER: Duration = Duration::from_secs(1);

pub struct Waiting {
    listing: ListingId,
    _timer: Timer,
}

fn wants_a_list(wanted: Option<&Location>) -> bool {
    wanted.is_some_and(|wanted| wanted.page::<SharesPage>().is_some())
}

impl NetworkPart {
    pub(crate) fn look_out(&mut self, cx: &mut Context<Self>) {
        let entries = self.host.entries.read(cx);
        let going = entries
            .asked()
            .zip(entries.going().and_then(|going| self.waits_on(going)));
        let Some((listing, (server, share))) = going else {
            self.waiting = None;
            if matches!(self.showing, Some(Showing::Waiting { .. })) {
                self.show(None, cx);
            }
            return;
        };
        if self
            .waiting
            .as_ref()
            .is_some_and(|waiting| waiting.listing == listing)
        {
            return;
        }
        let timer = cx.spawn(async move |part, cx| {
            cx.background_executor().timer(SHOWS_AFTER).await;
            part.update(cx, |part, cx| part.still_waiting(server, share, cx))
                .ok();
        });
        self.waiting = Some(Waiting {
            listing,
            _timer: timer,
        });
    }

    fn waits_on(&self, going: &Location) -> Option<(String, Option<Share>)> {
        if let Some(page) = going.page::<SharesPage>() {
            return Some((page.server.name.clone(), None));
        }
        let share = self.share_holding(going.folder()?)?;
        Some((share.server.clone(), Some(share.clone())))
    }

    fn still_waiting(&mut self, server: String, share: Option<Share>, cx: &mut Context<Self>) {
        if !matches!(self.showing, Some(Showing::Connecting(_))) {
            if let Some(share) = share.clone() {
                self.send(Command::Check(share));
            }
            self.show(Some(Showing::Waiting { server, share }), cx);
        }
    }

    pub(crate) fn stay(&mut self, cx: &mut Context<Self>) {
        self.several = None;
        self.show(None, cx);
        self.host.nav.update(cx, Navigator::stay);
    }

    pub(crate) fn unreadable(&mut self, path: &Path, cx: &mut Context<Self>) {
        let arrived = self.arriving.take_if(|(at, _)| at == path);
        if arrived
            .as_ref()
            .is_some_and(|(_, from)| *from == From::AddressBar)
        {
            self.type_again(cx);
        }
        if let Some(server) = server_at(path) {
            if !self.wants_list(&server, cx) {
                return;
            }
            if arrived.is_some() {
                self.failed(server.name, (Said::Failed, None), cx);
            } else if self.connecting().is_none() {
                self.open_server(server, cx);
            }
            return;
        }
        if let Some(share) = self.share_holding(path) {
            self.send(Command::Check(share.clone()));
        }
        self.arrived_in_tab(cx);
    }

    pub(crate) fn checked(&mut self, share: &Share, answers: bool, cx: &mut Context<Self>) {
        if self.connected_as(share).is_none() {
            return;
        }
        if answers {
            let wanted = match &mut self.showing {
                Some(Showing::Gone {
                    share: gone,
                    row,
                    checking,
                    wanted,
                }) if gone.same_folder(share)
                    || (*checking && wants_a_list(wanted.as_ref()) && row.holds(share)) =>
                {
                    Some(wanted.take())
                }
                _ => None,
            };
            if wanted.is_some() {
                self.show(None, cx);
            }
            self.answers(share, cx);
            match wanted {
                Some(Some(place)) => self.go(place, cx),
                Some(None) => self.host.nav.update(cx, Navigator::reload),
                None => {}
            }
            return;
        }
        if !self.is_gone(share) {
            let server = share.on();
            let first = !self.gone.iter().any(|gone| gone.same_server(share));
            self.gone.push(share.clone());
            self.branch_gone(share, cx);
            if first {
                self.check_others_on(&server);
            }
        }
        self.show_gone(share, cx);
    }

    fn check_others_on(&self, server: &Server) {
        let others = self
            .connected_on(server)
            .map(|connected| &connected.share)
            .filter(|share| !self.is_gone(share));
        for other in others {
            self.send(Command::Check(other.clone()));
        }
    }

    fn show_gone(&mut self, share: &Share, cx: &mut Context<Self>) {
        let entries = self.host.entries.read(cx);
        let going = entries
            .going()
            .filter(|going| {
                let folder = going.folder();
                let on = folder.and_then(|folder| self.share_holding(folder));
                on.is_some_and(|on| on == share)
            })
            .cloned();
        let here = self
            .here(cx)
            .is_some_and(|here| self.share_holding(&here).is_some_and(|on| on == share));
        let shown = matches!(
            &self.showing,
            Some(
                Showing::Gone { share: gone, .. }
                | Showing::Waiting { share: Some(gone), .. },
            ) if gone == share
        );
        if !(here || shown || going.is_some()) {
            return;
        }
        if going.is_some() {
            self.host.nav.update(cx, Navigator::stay);
        }
        if self.connecting().is_some() {
            return;
        }
        let (kept, row) = match &self.showing {
            Some(Showing::Gone {
                share: gone,
                wanted,
                row,
                ..
            }) => (wanted.clone(), (gone == share).then(|| row.clone())),
            _ => (None, None),
        };
        let gone = Showing::Gone {
            share: share.clone(),
            row: row.unwrap_or_else(|| self.row_of(share)),
            checking: false,
            wanted: going.or(kept),
        };
        self.show(Some(gone), cx);
    }

    pub(crate) fn ask_about(
        &mut self,
        share: Share,
        (row, wanted): (Target, Option<Location>),
        cx: &mut Context<Self>,
    ) {
        let gone = Showing::Gone {
            share,
            row,
            checking: false,
            wanted,
        };
        self.show(Some(gone), cx);
    }

    pub(crate) fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(Showing::Gone {
            share,
            checking,
            wanted,
            ..
        }) = &mut self.showing
        {
            *checking = true;
            let share = share.clone();
            if wants_a_list(wanted.as_ref()) {
                self.check_gone_on(&share.on());
            } else {
                self.send(Command::Check(share));
            }
            cx.notify();
        }
    }

    pub(crate) fn answers(&mut self, share: &Share, cx: &mut Context<Self>) {
        self.branch_answers(share);
        let was_gone = self.is_gone(share);
        self.gone.retain(|gone| !gone.same_folder(share));
        if was_gone {
            self.check_gone_on(&share.on());
        }
        self.broken.retain(|broken| !broken.same_folder(share));
        let about = matches!(
            &self.showing,
            Some(Showing::Gone { share: gone, .. }) if gone.same_folder(share)
        );
        if about {
            self.show(None, cx);
        }
    }
}
