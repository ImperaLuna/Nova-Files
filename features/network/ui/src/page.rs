use std::path::Path;

use gpui::{App, Context, SharedString};
use nova_files_api::{Entry, Envelope, ListingId, Order};
use nova_files_network_api::{Address, Command, Server, Target, address};
use nova_files_shell::assets::Icon;
use nova_files_shell::path_bar::Crumb;
use nova_files_shell::{Allow, FolderRules, Location, PageKind, PageRef};

use crate::NetworkPart;
use crate::connecting::From;
use crate::rows::ShownShare;

pub const ADDRESSES: &str = "smb:";
pub const RULES: FolderRules = FolderRules::allowing(&[Allow::Restyle]);
const HIDDEN_END: u8 = b'$';

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharesPage {
    pub server: Server,
}

impl SharesPage {
    pub fn list(&self, id: ListingId, order: Order) -> Envelope {
        Envelope::new(Command::ListShares {
            id,
            server: self.server.clone(),
            order,
        })
    }
}

impl PageKind for SharesPage {
    fn title(&self) -> SharedString {
        self.server.name.clone().into()
    }

    fn icon(&self) -> Icon {
        Icon::Network
    }
}

pub fn place(server: Server) -> Location {
    Location::Page(PageRef::new(SharesPage { server }))
}

pub fn server_at(path: &Path) -> Option<Server> {
    match address::read(path.to_str()?) {
        Ok(Address {
            to: Target::Server(server),
            ..
        }) => Some(server),
        _ => None,
    }
}

impl NetworkPart {
    pub(crate) fn enters(&mut self, folder: &Path, new_tab: bool, cx: &mut Context<Self>) -> bool {
        let server = folder.parent().and_then(server_at);
        let Some((server, name)) = server.zip(folder.file_name()) else {
            return false;
        };
        let share = server.share(&name.to_string_lossy());
        if new_tab {
            self.open_in_tab(share, cx);
            return true;
        }
        let shown = ShownShare {
            folder: self.folder_of(&share).map(Path::to_path_buf),
            share,
            kept: false,
        };
        self.open(&shown, From::Row, cx);
        true
    }

    pub(crate) fn wants_list(&self, server: &Server, cx: &App) -> bool {
        let entries = self.host.entries.read(cx);
        [entries.going(), entries.location()]
            .into_iter()
            .flatten()
            .filter_map(Location::page::<SharesPage>)
            .any(|page| page.server == *server)
    }

    pub(crate) fn hides(&self, entry: &Entry, cx: &App) -> bool {
        let name = entry.name.as_encoded_bytes();
        name.last() == Some(&HIDDEN_END) && self.host.scene(cx).on_page::<SharesPage>().is_some()
    }
}

pub fn crumbs(page: &SharesPage) -> Vec<Crumb> {
    vec![Crumb {
        opens: Some(place(page.server.clone())),
        label: page.title(),
        icon: page.icon(),
        shows_icon: true,
        here: true,
    }]
}
