use std::path::Path;
use std::time::Duration;

use gpui::Context;
use nova_files_api::ListingId;
use nova_files_network_api::{Command, Share};
use nova_files_shell::{Location, Navigator};

use crate::{NetworkPart, Showing, Timer};

pub const SHOWS_AFTER: Duration = Duration::from_secs(1);

pub struct Waiting {
    listing: ListingId,
    _timer: Timer,
}

impl NetworkPart {
    pub(crate) fn look_out(&mut self, cx: &mut Context<Self>) {
        let entries = self.host.entries.read(cx);
        let going = entries
            .asked()
            .zip(entries.going().and_then(Location::folder))
            .and_then(|(asked, folder)| Some((asked, self.share_holding(folder)?.clone())));
        let Some((listing, share)) = going else {
            self.waiting = None;
            if matches!(self.showing, Some(Showing::Waiting(_))) {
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
            part.update(cx, |part, cx| part.still_waiting(share, cx))
                .ok();
        });
        self.waiting = Some(Waiting {
            listing,
            _timer: timer,
        });
    }

    fn still_waiting(&mut self, share: Share, cx: &mut Context<Self>) {
        if !matches!(self.showing, Some(Showing::Connecting(_))) {
            self.send(Command::Check(share.clone()));
            self.show(Some(Showing::Waiting(share)), cx);
        }
    }

    pub(crate) fn stay(&mut self, cx: &mut Context<Self>) {
        self.show(None, cx);
        self.host.nav.update(cx, Navigator::stay);
    }

    pub(crate) fn unreadable(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.arriving.as_deref() == Some(path) {
            self.arriving = None;
            self.type_again(cx);
        }
        if let Some(share) = self.share_holding(path) {
            self.send(Command::Check(share.clone()));
        }
    }

    pub(crate) fn checked(&mut self, share: &Share, answers: bool, cx: &mut Context<Self>) {
        if self.folder_of(share).is_none() {
            return;
        }
        if answers {
            let wanted = match &mut self.showing {
                Some(Showing::Gone {
                    share: gone,
                    wanted,
                    ..
                }) if gone.same_folder(share) => Some(wanted.take()),
                _ => None,
            };
            self.answers(share, cx);
            match wanted {
                Some(Some(folder)) => self.go(folder, cx),
                Some(None) => self.host.nav.update(cx, Navigator::reload),
                None => {}
            }
            return;
        }
        if !self.is_gone(share) {
            self.gone.push(share.clone());
        }
        self.show_gone(share, cx);
    }

    fn show_gone(&mut self, share: &Share, cx: &mut Context<Self>) {
        let entries = self.host.entries.read(cx);
        let going = entries
            .going()
            .and_then(Location::folder)
            .filter(|folder| self.share_holding(folder).is_some_and(|on| on == share))
            .map(Path::to_path_buf);
        let here = self
            .here(cx)
            .is_some_and(|here| self.share_holding(&here).is_some_and(|on| on == share));
        let shown = matches!(
            &self.showing,
            Some(Showing::Gone { share: gone, .. } | Showing::Waiting(gone)) if gone == share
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
        let kept = match &self.showing {
            Some(Showing::Gone { wanted, .. }) => wanted.clone(),
            _ => None,
        };
        let gone = Showing::Gone {
            share: share.clone(),
            checking: false,
            wanted: going.or(kept),
        };
        self.show(Some(gone), cx);
    }

    pub(crate) fn ask_about(&mut self, share: Share, cx: &mut Context<Self>) {
        let wanted = self.folder_of(&share).map(Path::to_path_buf);
        let gone = Showing::Gone {
            share,
            checking: false,
            wanted,
        };
        self.show(Some(gone), cx);
    }

    pub(crate) fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(Showing::Gone {
            share, checking, ..
        }) = &mut self.showing
        {
            *checking = true;
            let share = share.clone();
            self.send(Command::Check(share));
            cx.notify();
        }
    }

    pub(crate) fn answers(&mut self, share: &Share, cx: &mut Context<Self>) {
        self.gone.retain(|gone| !gone.same_folder(share));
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
