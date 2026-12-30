#![forbid(unsafe_code)]

mod connecting;
mod copies;
mod island;
mod login;
mod page;
mod rows;
mod several;
mod trees;
mod waiting;

use std::collections::VecDeque;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, SharedString, Subscription, Task, WeakEntity};
use nova_files_api::{Entry, Event as BaseEvent, Listing};
use nova_files_network_api::{
    Address, Command, ConnectId, Connected, Event, NetworkFailure, NetworkList, Scheme, Server,
    Share, Target,
};
use nova_files_shell::assets::Icon;
use nova_files_shell::{FolderRoot, Host, Location, NavEvent, Part, SidebarAt, Slots};

use connecting::{Connecting, From};
use copies::{Broken, Copies};
use trees::Trees;
use waiting::Waiting;

pub use island::Said;
pub use page::{SharesPage, place};
pub use trees::rows as tree_rows;

const OWNER: &str = "network";

pub struct NetworkPart {
    host: Host,
    this: WeakEntity<Self>,
    list: Arc<NetworkList>,
    showing: Option<Showing>,
    gone: Vec<Share>,
    broken: Vec<Share>,
    copies: Copies,
    waiting: Option<Waiting>,
    arriving: Option<(PathBuf, From)>,
    several: Option<VecDeque<Share>>,
    leaving: Option<Server>,
    trees: Trees,
    _watching: Vec<Subscription>,
}

enum Showing {
    Connecting(Connecting),
    Failed {
        name: SharedString,
        said: Said,
        offers: Option<Offer>,
    },
    Waiting {
        server: String,
        share: Option<Share>,
    },
    Gone {
        share: Share,
        row: Target,
        checking: bool,
        wanted: Option<Location>,
    },
    Copying {
        target: Target,
        items: usize,
    },
}

enum Offer {
    Retry(Address, From),
    Shares(Server),
}

impl Showing {
    const fn connecting(&self) -> Option<ConnectId> {
        match self {
            Self::Connecting(connecting) => Some(connecting.id),
            _ => None,
        }
    }
}

impl NetworkPart {
    fn send(&self, command: Command) {
        self.host.link.send(command).ok();
    }

    fn go(&self, place: Location, cx: &mut Context<Self>) {
        self.host.nav.update(cx, |nav, cx| nav.go(place, cx));
    }

    fn show(&mut self, showing: Option<Showing>, cx: &mut Context<Self>) {
        let next = showing.as_ref().and_then(Showing::connecting);
        let dropped = self.connecting().filter(|id| Some(*id) != next);
        if let Some(id) = dropped {
            self.send(Command::Cancel(id));
        }
        self.showing = showing;
        cx.notify();
    }

    fn connecting(&self) -> Option<ConnectId> {
        self.showing.as_ref().and_then(Showing::connecting)
    }

    fn here(&self, cx: &App) -> Option<PathBuf> {
        let scene = self.host.scene(cx);
        let folder = scene.location.as_ref().and_then(Location::folder)?;
        Some(folder.to_path_buf())
    }

    fn share_holding(&self, folder: &Path) -> Option<&Share> {
        self.holding(folder).map(|connected| &connected.share)
    }

    fn holding(&self, folder: &Path) -> Option<&Connected> {
        self.list
            .connected
            .iter()
            .find(|connected| folder.starts_with(&connected.folder))
    }

    fn connected_as(&self, share: &Share) -> Option<&Connected> {
        self.list
            .connected
            .iter()
            .find(|connected| connected.share.same_folder(share))
    }

    fn is_gone(&self, share: &Share) -> bool {
        self.gone.iter().any(|gone| gone.same_folder(share))
    }

    fn connected_on(&self, server: &Server) -> impl Iterator<Item = &Connected> {
        let on = move |connected: &&Connected| connected.share.on().same_server(server);
        self.list.connected.iter().filter(on)
    }

    fn if_all_gone(&self, server: &Server) -> Option<&Share> {
        let mut shares = self
            .connected_on(server)
            .map(|connected| &connected.share)
            .peekable();
        let first = shares.peek().copied();
        first.filter(|_| shares.all(|share| self.is_gone(share)))
    }

    fn check_gone_on(&self, server: &Server) {
        for gone in &self.gone {
            if gone.on().same_server(server) {
                self.send(Command::Check(gone.clone()));
            }
        }
    }

    fn arrived(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Network(list) => self.list_arrived(list, cx),
            Event::LoginNeeded { id, asked, again } => self.login_needed(id, asked, again, cx),
            Event::KeyUnknown { id, fingerprint } => self.key_unknown(id, fingerprint, cx),
            Event::Connected { id, result } => self.connected(id, result, cx),
            Event::Disconnected { target, result } => match result {
                Ok(()) => {}
                Err(NetworkFailure::Copying { items }) => {
                    self.leaving = None;
                    self.show(Some(Showing::Copying { target, items }), cx);
                }
                Err(failure) => {
                    self.leaving = None;
                    writeln!(io::stderr(), "nova-files: {target:?} stays: {failure:?}").ok();
                    let words = format!("Couldn't disconnect {}", target.label());
                    self.host
                        .island
                        .update(cx, |island, cx| island.note(words, None, cx));
                }
            },
            Event::Checked { share, answers } => self.checked(&share, answers, cx),
        }
        cx.notify();
    }

    fn list_arrived(&mut self, list: Arc<NetworkList>, cx: &mut Context<Self>) {
        let here = self.here(cx);
        let before = here.as_deref().and_then(|here| {
            let connected = self.holding(here)?;
            let inside = here.strip_prefix(&connected.folder).ok()?.to_path_buf();
            Some((connected.share.clone(), inside))
        });
        self.list = list;
        let connected = &self.list.connected;
        let picker = self.host.scene(cx).picker;
        self.gone
            .retain(|gone| connected.iter().any(|now| now.share.same_folder(gone)));
        let roots = connected.iter().map(|connected| FolderRoot {
            at: connected.folder.clone(),
            label: connected.share.label().to_owned().into(),
            icon: Icon::Network,
            within: (connected.share.scheme == Scheme::Smb).then(|| {
                (
                    connected.share.server.clone().into(),
                    (!picker).then(|| place(connected.share.on())),
                )
            }),
            address: connected.share.address(),
        });
        self.host.rules.set_roots(OWNER, roots.collect());
        let left = before.filter(|(share, _)| self.connected_as(share).is_none());
        if let Some((share, inside)) = left {
            if self.list.lost.iter().any(|lost| lost.same_folder(&share)) {
                self.lost(share, inside, cx);
            } else {
                self.show(None, cx);
            }
            self.go_home(cx);
        }
        self.leave_list(cx);
        self.plant_trees(cx);
    }

    fn go_home(&self, cx: &mut Context<Self>) {
        self.go(Location::Folder(self.host.home.clone()), cx);
    }

    fn leave_list(&mut self, cx: &mut Context<Self>) {
        let still = |server: &Server| self.connected_on(server).next().is_some();
        if self.leaving.as_ref().is_none_or(still) {
            return;
        }
        let left = self.leaving.take();
        if let Some(server) = &left {
            self.close_tree(&Target::Server(server.clone()));
        }
        let on_its_list = left.is_some_and(|server| {
            let scene = self.host.scene(cx);
            scene
                .on_page::<SharesPage>()
                .is_some_and(|page| page.server.same_server(&server))
        });
        if on_its_list {
            self.go_home(cx);
        }
    }

    pub fn disconnect(&mut self, target: Target, anyway: bool, cx: &mut Context<Self>) {
        let server = match &target {
            Target::Server(server) => Some(server),
            Target::Share(_) => None,
        };
        let asked_elsewhere = match &self.showing {
            Some(Showing::Connecting(connecting)) => {
                let to = connecting.address.to.server();
                !server.is_some_and(|server| server.same_server(&to))
            }
            _ => false,
        };
        if !asked_elsewhere {
            self.show(None, cx);
        }
        if let Some(server) = server {
            self.leaving = Some(server.clone());
            self.several
                .take_if(|several| several.iter().all(|share| share.on().same_server(server)));
        }
        self.send(Command::Disconnect { target, anyway });
    }

    fn row_of(&self, share: &Share) -> Target {
        let server = share.on();
        if self.keeps_server(&server) && !self.keeps(share) {
            Target::Server(server)
        } else {
            Target::Share(share.clone())
        }
    }

    fn copy_broke(&mut self, broken: &Broken) {
        let share = self
            .list
            .connected
            .iter()
            .find(|connected| broken.touches(&connected.folder))
            .map(|connected| connected.share.clone());
        if let Some(share) = share {
            self.broken.push(share.clone());
            self.send(Command::Check(share));
        }
    }

    fn copy_is_broken(&self, share: &Share) -> bool {
        self.broken.iter().any(|broken| broken.same_folder(share))
    }

    fn keep(&self, target: Target, keep: bool) {
        self.send(Command::Keep { target, keep });
    }

    fn left(&mut self, cx: &mut Context<Self>) {
        self.arriving = None;
        self.several = None;
        self.show(None, cx);
    }

    fn watch(&mut self, event: &BaseEvent, cx: &mut Context<Self>) {
        if let Some(broken) = self.copies.watch(event) {
            self.copy_broke(&broken);
        }
        if let BaseEvent::FolderUnreadable { path, .. } = event {
            self.unreadable(path, cx);
        }
    }

    fn listed(&mut self, listing: &Listing, _: bool, cx: &mut Context<Self>) {
        self.arriving = None;
        if let Some(share) = self.share_holding(&listing.path).cloned() {
            self.answers(&share, cx);
        }
        self.follow(listing, cx);
        let server = page::server_at(&listing.path);
        if let Some(server) = &server {
            self.check_gone_on(server);
        }
        let about = server.is_some_and(|server| match &self.showing {
            Some(Showing::Failed { name, .. }) => *name == server.name,
            Some(Showing::Gone { share, .. }) => share.on().same_server(&server),
            _ => false,
        });
        if about {
            self.show(None, cx);
        }
        self.arrived_in_tab(cx);
    }

    fn dims(&self, entry: &Entry, cx: &App) -> bool {
        if self.hides(entry, cx) {
            return true;
        }
        !self.gone.is_empty()
            && self
                .here(cx)
                .and_then(|here| self.share_holding(&here).cloned())
                .is_some_and(|share| self.is_gone(&share))
    }
}

impl Part for NetworkPart {
    fn open(host: &Host, cx: &mut Context<Self>) -> Self {
        host.link.send(Command::Watch).ok();
        host.rules.claim(OWNER, page::ADDRESSES.into(), page::RULES);
        let left = cx.subscribe(&host.nav, |part, _, event: &NavEvent, cx| {
            if *event == NavEvent::Left {
                part.left(cx);
            }
        });
        let going = cx.observe(&host.entries, |part, _, cx| part.look_out(cx));
        Self {
            host: host.clone(),
            this: cx.entity().downgrade(),
            list: Arc::default(),
            showing: None,
            gone: Vec::new(),
            broken: Vec::new(),
            copies: Copies::default(),
            waiting: None,
            arriving: None,
            several: None,
            leaving: None,
            trees: Trees::default(),
            _watching: vec![left, going],
        }
    }

    fn slots(slots: &mut Slots<Self>) {
        slots.on_event(Self::arrived);
        slots.sends::<Command>();
        slots.watch(Self::watch);
        slots.listed(Self::listed);
        slots.dims(Self::dims);
        slots.addressed(Self::addressed);
        slots.enters(Self::enters);
        slots.listing_page::<SharesPage>(SharesPage::list);
        slots.crumbs::<SharesPage>(|_, page, _| page::crumbs(page));
        slots.sidebar(SidebarAt::Drives, rows::rows);
        slots.sidebar(SidebarAt::Network, trees::rows);
        slots.row_menu(rows::row_menu);
        slots.island(island::applies, island::island);
    }
}

type Timer = Task<()>;
