use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use nova_files_api::{
    Archives, Details, Entry, Event, HiddenFiles, Listing, ListingId, Order, SortKey, Unreadable,
};
use nova_files_disk::folder_watch::FolderWatch;

use crate::client::{Client, ListingJob};
use crate::list::{self, Stopped};
use crate::sizes::{self, FolderSizer};
use crate::{memory, order};

const LIST_THREAD: &str = "nova-files-list";
const RESTS: u32 = 5;
const LONGEST_REST: Duration = Duration::from_secs(30);

pub type Inner = Result<(Vec<Entry>, Vec<Details>), Unreadable>;

pub trait InnerFolders: Send + Sync {
    fn list(
        &self,
        path: &Path,
        shown: (Order, HiddenFiles),
        stopped: &dyn Fn() -> bool,
    ) -> Option<Inner>;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    pub order: Order,
    pub hidden: HiddenFiles,
    pub filter: String,
    pub archives: Archives,
}

pub fn list_folder(
    client: &Client,
    (id, path): (ListingId, PathBuf),
    shown: Shown,
    inner: &Arc<dyn InnerFolders>,
    sizer: Option<&Arc<FolderSizer>>,
) {
    let job = client.start_listing(id);
    let job_path = path.clone();
    let inner = Arc::clone(inner);
    let sizer = sizer.filter(|_| shown.order.key == SortKey::Size).cloned();
    let spawned = thread::Builder::new()
        .name(LIST_THREAD.to_owned())
        .spawn(move || {
            let began = Instant::now();
            let watch = followed(&job_path);
            read_and_send(
                &job,
                (id, &job_path),
                &shown,
                inner.as_ref(),
                sizer.as_deref(),
            );
            memory::give_back();
            if let Some(watch) = watch {
                let longest = if sizer.is_some() {
                    Duration::MAX
                } else {
                    LONGEST_REST
                };
                let rest = began.elapsed().saturating_mul(RESTS).min(longest);
                job.tell_when_changed(&watch, rest);
            }
        });
    if spawned.is_err() {
        client
            .deliver(Event::FolderUnreadable {
                id,
                path,
                reason: Unreadable::Failed,
            })
            .ok();
    }
}

fn followed(folder: &Path) -> Option<FolderWatch> {
    match FolderWatch::start(folder) {
        Ok(watch) => Some(watch),
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => None,
        Err(error) => {
            log::warn!("can't follow {}: {error}", folder.display());
            None
        }
    }
}

fn read_and_send(
    job: &ListingJob,
    (id, path): (ListingId, &Path),
    shown: &Shown,
    inner: &dyn InnerFolders,
    sizer: Option<&FolderSizer>,
) {
    let (order, hidden) = (shown.order, shown.hidden);
    let cancelled = || job.cancelled();
    let entries = match list::read_folder(path, cancelled) {
        Ok(entries) => list::keep_named(list::keep_shown(entries, hidden), &shown.filter),
        Err(Stopped::Unreadable(reason)) => {
            let elsewhere = (shown.archives == Archives::Enter)
                .then(|| listed_inside(inner, (path, reason), (order, hidden), &cancelled))
                .flatten()
                .map(|listed| list::keep_named_known(listed, &shown.filter))
                .and_then(|listed| order::arrange_known(listed, order, job.kinds(), cancelled));
            if cancelled() {
                return;
            }
            let place = (id, path.to_path_buf());
            send_inner(job, place, elsewhere.unwrap_or(Err(reason)));
            return;
        }
        Err(Stopped::Cancelled) => return,
    };
    if let Some(sizer) = sizer {
        sizes::list_measured(job, (id, path.to_path_buf()), entries, order, sizer);
    } else if let Some(entries) = order::arrange(path, entries, order, job.kinds(), cancelled) {
        job.send(Listing {
            id,
            path: path.to_path_buf(),
            entries: entries.into(),
            folders: None,
        });
    }
}

fn listed_inside(
    inner: &dyn InnerFolders,
    (path, reason): (&Path, Unreadable),
    shown: (Order, HiddenFiles),
    stopped: &dyn Fn() -> bool,
) -> Option<Inner> {
    if !matches!(reason, Unreadable::NotAFolder | Unreadable::Missing) {
        return None;
    }
    let listed = inner.list(path, shown, stopped)?;
    Some(listed.map_err(|inner_reason| {
        if path.is_file() {
            Unreadable::NotAFolder
        } else {
            inner_reason
        }
    }))
}

fn send_inner(job: &ListingJob, (id, path): (ListingId, PathBuf), listed: Inner) {
    match listed {
        Ok((entries, details)) => {
            let listing = Listing {
                id,
                path,
                entries: entries.into(),
                folders: None,
            };
            job.send_known(listing, Some(details.into()));
        }
        Err(reason) => job.answer(Event::FolderUnreadable { id, path, reason }),
    }
}

#[cfg(test)]
mod tests;
