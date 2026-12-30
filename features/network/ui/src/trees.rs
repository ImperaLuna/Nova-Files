use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, Context, SharedString};
use nova_files_api::{
    Archives, Command as BaseCommand, Entry, EntryId, EntryKind, Envelope, Event as BaseEvent,
    Listing, ListingId, Order,
};
use nova_files_network_api::{Command, Scheme, Share, Target};
use nova_files_shell::assets::Icon;
use nova_files_shell::{
    FolderTree, Host, Line, Location, RowItem, Scene, SidebarRow, TabId, Toggle, TreeRow,
};

use crate::connecting::From;
use crate::island::Said;
use crate::page::{SharesPage, place, server_at};
use crate::rows::{Shown, ShownShare};
use crate::waiting::SHOWS_AFTER;
use crate::{NetworkPart, Timer};

const ROW_PREFIX: &str = "network-tree-";
const TOGGLE_LABEL: &str = "Show or hide what is inside";
const HIDDEN_END: char = '$';

pub struct ServerTree {
    of: Target,
    root: PathBuf,
    tree: FolderTree,
    spelled: HashMap<String, SharedString>,
    line: Line,
    may_ask_login: bool,
    slow: Option<Slow>,
}

struct Slow {
    listing: ListingId,
    share: Share,
    _timer: Timer,
}

#[derive(Default)]
pub struct Trees {
    servers: Vec<ServerTree>,
    opening: Option<Target>,
    followed: Option<(Option<TabId>, PathBuf)>,
}

impl ServerTree {
    fn open(of: Target, host: &Host, cx: &mut Context<NetworkPart>) -> Self {
        let root = PathBuf::from(of.address());
        Self {
            of,
            tree: FolderTree::new(root.clone()),
            root,
            spelled: HashMap::new(),
            line: host.lines.open(cx, NetworkPart::tree_heard),
            may_ask_login: false,
            slow: None,
        }
    }

    fn inside(&self, path: &Path) -> Option<(Share, PathBuf)> {
        let inside = path.strip_prefix(&self.root).ok()?;
        match &self.of {
            Target::Share(share) => Some((share.clone(), inside.to_path_buf())),
            Target::Server(server) => {
                let mut parts = inside.components();
                let name = parts.next()?.as_os_str().to_str()?;
                Some((server.share(name), parts.as_path().to_path_buf()))
            }
        }
    }

    fn path_to(&self, share: &Share) -> PathBuf {
        match self.of {
            Target::Share(_) => self.root.clone(),
            Target::Server(_) => self.root.join(&share.name),
        }
    }

    fn listed(&mut self, path: &Path, entries: &[Entry]) {
        if matches!(self.of, Target::Share(_)) || path != self.root {
            self.tree.listed(path, entries);
            return;
        }
        let names = entries
            .iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .filter(|name| !name.ends_with(HIDDEN_END));
        self.holds(names.collect());
    }

    fn holds(&mut self, names: Vec<String>) {
        self.spelled = names
            .into_iter()
            .map(|name| (name.to_lowercase(), name.into()))
            .collect();
        let folders: Vec<Entry> = (0..)
            .zip(self.spelled.keys())
            .map(|(id, name)| Entry {
                id: EntryId(id),
                name: name.into(),
                kind: EntryKind::Folder,
            })
            .collect();
        self.tree.listed(&self.root, &folders);
    }

    fn name(&self, row: &TreeRow) -> SharedString {
        match (&self.of, row.depth) {
            (of, 0) => of.label().to_owned().into(),
            (Target::Server(_), 1) => {
                let spelled = self.spelled.get(row.name.as_ref());
                spelled.unwrap_or(&row.name).clone()
            }
            _ => row.name.clone(),
        }
    }
}

impl NetworkPart {
    pub(crate) fn plant_trees(&mut self, cx: &mut Context<Self>) {
        let picker = self.host.scene(cx).picker;
        let mut before = std::mem::take(&mut self.trees.servers);
        for of in self.to_plant(picker) {
            let known = before.iter().position(|tree| tree.of.same_place(&of));
            let tree = match known {
                Some(at) => before.swap_remove(at),
                None => ServerTree::open(of, &self.host, cx),
            };
            self.trees.servers.push(tree);
        }
        for at in 0..self.trees.servers.len() {
            self.close_disconnected(at);
            if picker {
                self.list_connected(at);
            }
        }
        self.open_connected(cx);
        self.list_trees(cx);
    }

    fn to_plant(&self, picker: bool) -> Vec<Target> {
        let kept = self.list.kept.iter().filter(|kept| match kept {
            Target::Server(_) => true,
            Target::Share(share) => share.scheme == Scheme::Sftp,
        });
        let connected = self.list.connected.iter().map(|on| match on.share.scheme {
            Scheme::Smb => Target::Server(on.share.on()),
            Scheme::Sftp => Target::Share(on.share.clone()),
        });
        let mut found: Vec<Target> = Vec::new();
        for target in kept.filter(|_| !picker).cloned().chain(connected) {
            if !found.iter().any(|known| known.same_place(&target)) {
                found.push(target);
            }
        }
        found
    }

    fn close_disconnected(&mut self, at: usize) {
        let tree = &self.trees.servers[at];
        let shares: Vec<Share> = match &tree.of {
            Target::Share(share) => vec![share.clone()],
            Target::Server(server) => tree.spelled.keys().map(|name| server.share(name)).collect(),
        };
        let gone: Vec<PathBuf> = shares
            .iter()
            .filter(|share| self.connected_as(share).is_none())
            .map(|share| tree.path_to(share))
            .collect();
        for path in gone {
            self.trees.servers[at].tree.close(&path);
        }
    }

    fn list_connected(&mut self, at: usize) {
        let Target::Server(server) = &self.trees.servers[at].of else {
            return;
        };
        let names = self
            .connected_on(server)
            .map(|connected| connected.share.name.clone())
            .collect();
        self.trees.servers[at].holds(names);
    }

    pub(crate) fn close_tree(&mut self, server: &Target) {
        for tree in &mut self.trees.servers {
            if tree.of.same_place(server) {
                tree.tree.close(&tree.root);
            }
        }
    }

    pub(crate) fn opened_for_tree(&mut self, target: Target, cx: &mut Context<Self>) {
        self.trees.opening = Some(target);
        self.open_connected(cx);
        self.list_trees(cx);
    }

    fn open_connected(&mut self, cx: &mut Context<Self>) {
        let ready = self
            .trees
            .opening
            .as_ref()
            .is_some_and(|target| match target {
                Target::Share(share) => self.connected_as(share).is_some(),
                Target::Server(_) => true,
            });
        let Some(target) = self.trees.opening.take_if(|_| ready) else {
            return;
        };
        let tree = self.trees.servers.iter_mut().find(|tree| match &target {
            Target::Share(share) => tree.of.holds(share),
            Target::Server(_) => tree.of.same_place(&target),
        });
        if let Some(tree) = tree {
            let path = match &target {
                Target::Share(share) => tree.path_to(share),
                Target::Server(_) => tree.root.clone(),
            };
            tree.tree.close(&path);
            tree.tree.toggle(&path);
            cx.notify();
        }
    }

    fn list_trees(&mut self, cx: &Context<Self>) {
        let picker = self.host.scene(cx).picker;
        for at in 0..self.trees.servers.len() {
            let id = ListingId(self.host.asks.next());
            while let Some(path) = self.trees.servers[at].tree.ask(id) {
                if picker && self.trees.servers[at].inside(&path).is_none() {
                    self.trees.servers[at].tree.answered(id);
                    self.list_connected(at);
                } else if self.list_branch(at, (id, &path), cx) {
                    break;
                } else {
                    self.trees.servers[at].tree.close(&path);
                }
            }
        }
    }

    fn list_branch(
        &mut self,
        at: usize,
        (id, path): (ListingId, &Path),
        cx: &Context<Self>,
    ) -> bool {
        let tree = &self.trees.servers[at];
        let order = Order::default();
        let Some((share, inside)) = tree.inside(path) else {
            let server = tree.of.server();
            return tree
                .line
                .send(Command::ListShares { id, server, order })
                .is_ok();
        };
        let Some(connected) = self.connected_as(&share).filter(|_| !self.is_gone(&share)) else {
            return false;
        };
        let sent = tree.line.send(BaseCommand::ListFolder {
            id,
            path: connected.folder.join(inside),
            order,
            filter: String::new(),
            archives: Archives::Enter,
        });
        let asked = share.clone();
        let timer = cx.spawn(async move |part, cx| {
            cx.background_executor().timer(SHOWS_AFTER).await;
            part.update(cx, |part, _| part.send(Command::Check(asked)))
                .ok();
        });
        self.trees.servers[at].slow = Some(Slow {
            listing: id,
            share,
            _timer: timer,
        });
        sent.is_ok()
    }

    fn tree_heard(&mut self, envelope: Envelope, cx: &mut Context<Self>) {
        let (id, entries) = match envelope.taken_as::<BaseEvent>() {
            Some(BaseEvent::FolderListed(listing)) => (listing.id, Some(listing.entries)),
            Some(BaseEvent::FolderUnreadable { id, .. }) => (id, None),
            _ => return,
        };
        let answered = |(at, tree): (usize, &mut ServerTree)| Some((at, tree.tree.answered(id)?));
        let mut trees = self.trees.servers.iter_mut().enumerate();
        let Some((at, path)) = trees.find_map(answered) else {
            return;
        };
        self.trees.servers[at].slow = None;
        match entries {
            Some(entries) => {
                self.trees.servers[at].may_ask_login = false;
                self.trees.servers[at].listed(&path, &entries);
            }
            None => self.unlisted(at, &path, cx),
        }
        self.list_trees(cx);
        cx.notify();
    }

    fn unlisted(&mut self, at: usize, path: &Path, cx: &mut Context<Self>) {
        let tree = &mut self.trees.servers[at];
        let may_ask_login = std::mem::take(&mut tree.may_ask_login);
        let (inside, server) = (tree.inside(path), tree.of.server());
        let on_it = self.connected_on(&server).next().is_some();
        if inside.is_none() && !may_ask_login && on_it {
            self.list_connected(at);
            return;
        }
        self.trees.servers[at].tree.close(path);
        match inside {
            Some((share, _)) => self.send(Command::Check(share)),
            None if may_ask_login => self.connect_for_tree(Target::Server(server), cx),
            None => self.failed(server.name, (Said::Failed, None), cx),
        }
    }

    pub(crate) fn branch_gone(&mut self, share: &Share) {
        for tree in &mut self.trees.servers {
            let slow = tree.slow.take_if(|slow| slow.share.same_folder(share));
            if let Some(path) = slow.and_then(|slow| tree.tree.answered(slow.listing)) {
                tree.tree.close(&path);
            }
        }
    }

    fn turn(&mut self, path: &Path, open: bool, cx: &mut Context<Self>) {
        let mut trees = self.trees.servers.iter_mut();
        let Some(tree) = trees.find(|tree| path.starts_with(&tree.root)) else {
            return;
        };
        if !open {
            tree.tree.toggle(path);
            cx.notify();
            return;
        }
        let (inside, of) = (tree.inside(path), tree.of.clone());
        match inside {
            Some((share, _)) if self.connected_as(&share).is_none() => {
                self.connect_for_tree(Target::Share(share), cx);
                return;
            }
            Some((share, _)) if self.is_gone(&share) => {
                let row = self.row_of(&share);
                self.ask_about(share, (row, None), cx);
                return;
            }
            Some(_) => {}
            None => {
                if let Some(gone) = self.if_all_gone(&of.server()).cloned() {
                    self.ask_about(gone, (of, None), cx);
                    return;
                }
            }
        }
        let mut trees = self.trees.servers.iter_mut();
        if let Some(tree) = trees.find(|tree| tree.of == of) {
            tree.may_ask_login = path == tree.root;
            tree.tree.toggle(path);
        }
        self.list_trees(cx);
        cx.notify();
    }

    fn branch_at(&self, location: Option<&Location>) -> Option<(usize, PathBuf)> {
        let location = location?;
        let mut trees = self.trees.servers.iter().enumerate();
        if let Some(page) = location.page::<SharesPage>() {
            let of = Target::Server(page.server.clone());
            return trees
                .find(|(_, tree)| tree.of.same_place(&of))
                .map(|(at, tree)| (at, tree.root.clone()));
        }
        let folder = location.folder()?;
        let connected = self.holding(folder)?;
        let inside = folder.strip_prefix(&connected.folder).ok()?;
        trees
            .find(|(_, tree)| tree.of.holds(&connected.share))
            .map(|(at, tree)| (at, tree.path_to(&connected.share).join(inside)))
    }

    pub(crate) fn follow(&mut self, listing: &Listing, cx: &mut Context<Self>) {
        let scene = self.host.scene(cx);
        let on_page = scene.on_page::<SharesPage>().is_some_and(|page| {
            server_at(&listing.path).is_some_and(|server| server.same_server(&page.server))
        });
        if !on_page && !scene.in_folder(&listing.path) {
            return;
        }
        let branch = self.branch_at(scene.location.as_ref());
        let tab = self.host.nav.read(cx).tab();
        let followed = branch.as_ref().map(|(_, path)| (tab, path.clone()));
        let arrived = self.trees.followed != followed;
        self.trees.followed = followed;
        let Some((at, path)) = branch else {
            return;
        };
        let tree = &mut self.trees.servers[at];
        if !scene.filtering && !scene.picker {
            tree.listed(&path, &listing.entries);
        }
        if arrived {
            tree.tree.reveal(&path);
        }
        self.list_trees(cx);
        cx.notify();
    }

    pub(crate) fn tree_shown(&self, row: &str) -> Option<Shown> {
        let index = row.strip_prefix(ROW_PREFIX)?.parse().ok()?;
        let mut rows = self
            .trees
            .servers
            .iter()
            .flat_map(|tree| tree.tree.rows().into_iter().map(move |row| (tree, row)));
        let (tree, _) = rows.nth(index).filter(|(_, row)| row.depth == 0)?;
        Some(match &tree.of {
            Target::Server(server) => Shown::Server(server.clone()),
            Target::Share(share) => Shown::Share(self.shown_share(share)),
        })
    }

    fn shown_share(&self, share: &Share) -> ShownShare {
        ShownShare {
            connected: self.connected_as(share).cloned(),
            kept: self.keeps(share),
            share: share.clone(),
        }
    }

    fn toggler(&self, path: PathBuf, open: bool) -> RowItem {
        self.item(Icon::Chevron, TOGGLE_LABEL, move |part, cx| {
            part.turn(&path, open, cx);
        })
    }

    fn tree_row(&self, tree: &ServerTree, row: &TreeRow, id: String, picker: bool) -> SidebarRow {
        let icon = if row.depth == 0 {
            Icon::Network
        } else {
            Icon::Folder
        };
        let name = tree.name(row);
        let turns = |open| self.toggler(row.path.clone(), open);
        let (shown, gone) = match tree.inside(&row.path) {
            Some((share, inside)) => {
                let shown = self.shown_share(&share);
                let gone = self.is_gone(&share);
                let row = match &shown.connected {
                    Some(connected) if !gone => {
                        let folder = connected.folder.join(inside);
                        SidebarRow::new(id, icon, name, Location::Folder(folder))
                    }
                    _ => SidebarRow::acting(id, icon, name, self.open_item(&shown, From::Row))
                        .on_new_tab(self.open_item(&shown, From::RowInNewTab)),
                };
                let unreached = shown.connected.is_none();
                (
                    row,
                    gone || unreached && self.if_all_gone(&share.on()).is_some(),
                )
            }
            None if picker => {
                let open = turns(row.toggle != Toggle::Open);
                (SidebarRow::acting(id, icon, name, open), false)
            }
            None => {
                let server = tree.of.server();
                let gone = self.if_all_gone(&server).is_some();
                let row = if gone {
                    let open = self.open_server_item(&server, From::Row);
                    SidebarRow::acting(id, icon, name, open)
                        .on_new_tab(self.open_server_item(&server, From::RowInNewTab))
                } else {
                    SidebarRow::new(id, icon, name, place(server))
                };
                (row, gone)
            }
        };
        let shown = shown
            .rank(SidebarRow::OWN)
            .depth(u8::try_from(row.depth).unwrap_or(u8::MAX))
            .dimmed(gone);
        match row.toggle {
            Toggle::None => shown,
            Toggle::Open => shown.expander(true, turns(false)),
            Toggle::Closed => shown.expander(false, turns(true)),
        }
    }
}

pub fn rows(part: &NetworkPart, scene: &Scene, _: &App) -> Vec<SidebarRow> {
    let here = part.branch_at(scene.location.as_ref());
    let trees = part.trees.servers.iter().enumerate();
    trees
        .flat_map(|(at, tree)| tree.tree.rows().into_iter().map(move |row| (at, tree, row)))
        .enumerate()
        .map(|(index, (at, tree, row))| {
            let on = here
                .as_ref()
                .is_some_and(|(in_tree, path)| *in_tree == at && *path == row.path);
            let id = format!("{ROW_PREFIX}{index}");
            part.tree_row(tree, &row, id, scene.picker).here(on)
        })
        .collect()
}
