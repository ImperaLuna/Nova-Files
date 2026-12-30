use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use nova_files_api::{
    Entry, EntryId, EntryKind, Event, HiddenFiles, Listing, ListingId, Order, SortKey, Unreadable,
};
use nova_files_entries_core::Client;
use nova_files_entries_core::list::sort_key;
use nova_files_network_api::{Answer, Ask, Asked, NetworkFailure, Server};

use crate::attempt::{Next, Tried};
use crate::store::{Store, lock};

const THREAD: &str = "nova-files-list-shares";
const HIDDEN_END: char = '$';

impl Store {
    pub fn list(
        &self,
        client: &Client,
        (id, server): (ListingId, Server),
        (order, hidden): (Order, HiddenFiles),
    ) {
        let job = client.start_listing(id);
        let path = PathBuf::from(server.address());
        let unreadable = Event::FolderUnreadable {
            id,
            path: path.clone(),
            reason: Unreadable::Failed,
        };
        let (service, known) = {
            let shared = lock(&self.shared);
            (shared.service.clone(), shared.login_for(&server))
        };
        let refused = unreadable.clone();
        let spawned = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let tried = Mutex::new(Tried::default());
                let ask: Ask = Arc::new(move |asked| {
                    let Asked::Login(asked) = asked else {
                        return Answer::GiveUp;
                    };
                    let mut tried = tried.lock().unwrap_or_else(PoisonError::into_inner);
                    match tried.next(&asked, known.as_ref()) {
                        Next::Guest => Answer::Guest,
                        Next::Known(login) => Answer::Login(login),
                        Next::Ask { .. } => Answer::GiveUp,
                    }
                });
                let shares = service
                    .ok_or(NetworkFailure::NoService)
                    .and_then(|service| service.shares(&server, ask));
                match shares {
                    Ok(names) => job.send(Listing {
                        id,
                        path,
                        entries: entries(names, (order, hidden)),
                        folders: None,
                    }),
                    Err(failure) => {
                        log::info!("no list of shares: {failure:?}");
                        job.answer(refused);
                    }
                }
            });
        if spawned.is_err() {
            client.deliver(unreadable).ok();
        }
    }
}

fn entries(names: Vec<String>, (order, hidden): (Order, HiddenFiles)) -> Arc<[Entry]> {
    let mut names: Vec<_> = names
        .into_iter()
        .filter(|name| hidden == HiddenFiles::Shown || !name.ends_with(HIDDEN_END))
        .map(|name| (name.into(), EntryKind::Folder))
        .collect();
    names.sort_by_cached_key(sort_key);
    if order.key == SortKey::Name && order.descending {
        names.reverse();
    }
    (0..)
        .zip(names)
        .map(|(id, (name, kind))| Entry {
            id: EntryId(id),
            name,
            kind,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(order: Order, hidden: HiddenFiles) -> Vec<String> {
        let names = ["photos", "ADMIN$", "Media", "backup"].map(str::to_owned);
        let entries = entries(names.into(), (order, hidden));
        assert!(entries.iter().zip(0..).all(|(entry, id)| entry.id.0 == id));
        let name = |entry: &Entry| entry.name.to_string_lossy().into_owned();
        entries.iter().map(name).collect()
    }

    #[test]
    fn shares_are_listed_by_name_and_the_ones_with_a_dollar_are_hidden() {
        let by = |key, descending| Order { key, descending };
        let names = ["backup", "Media", "photos"];
        assert_eq!(listed(Order::default(), HiddenFiles::Left), names);
        assert_eq!(listed(by(SortKey::Size, true), HiddenFiles::Left), names);
        assert_eq!(
            listed(by(SortKey::Name, true), HiddenFiles::Shown),
            ["photos", "Media", "backup", "ADMIN$"]
        );
    }
}
