use std::ffi::{CStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;

use crate::stop::{Stop, timespec};

const QUIET: Duration = Duration::from_millis(150);
const LONGEST_WAIT: Duration = Duration::from_secs(1);
const READ_BUFFER: usize = 4096;
const MOST_STEPS: usize = 40;
const CHANGES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);
const NAMES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);

pub struct FolderWatch {
    inotify: OwnedFd,
    folder: Option<i32>,
    names: Vec<(i32, OsString)>,
}

impl FolderWatch {
    pub fn start(folder: &Path) -> io::Result<Self> {
        let inotify = inotify::init(CreateFlags::CLOEXEC.union(CreateFlags::NONBLOCK))?;
        let names = watch_names(&inotify, folder);
        let folder = match inotify::add_watch(&inotify, folder, CHANGES) {
            Ok(folder) => Some(folder),
            Err(Errno::NOENT) if !names.is_empty() => None,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            inotify,
            folder,
            names,
        })
    }

    pub fn changed(&self, stop: &Stop) -> io::Result<bool> {
        let mut first: Option<Instant> = None;
        loop {
            let left = first.map(|first| LONGEST_WAIT.saturating_sub(first.elapsed()));
            if left == Some(Duration::ZERO) {
                return Ok(true);
            }
            let timeout = left.map(|left| timespec(QUIET.min(left)));
            let mut fds = [PollFd::new(&self.inotify, PollFlags::IN), stop.poll_fd()];
            let ready = match poll(&mut fds, timeout.as_ref()) {
                Ok(ready) => ready,
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            };
            if fds[1].revents().contains(PollFlags::IN) {
                return Ok(false);
            }
            if ready == 0 {
                return Ok(true);
            }
            if self.read()? {
                first.get_or_insert_with(Instant::now);
            }
        }
    }

    fn read(&self) -> io::Result<bool> {
        let mut buffer = [MaybeUninit::uninit(); READ_BUFFER];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        let mut heard = false;
        loop {
            match reader.next() {
                Ok(event) => {
                    let name = event.file_name().map(CStr::to_bytes);
                    heard |= self.is_about_folder(event.wd(), name);
                }
                Err(Errno::AGAIN) => return Ok(heard),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn is_about_folder(&self, wd: i32, name: Option<&[u8]>) -> bool {
        let Some(name) = name.filter(|_| self.folder != Some(wd)) else {
            return true;
        };
        self.names
            .iter()
            .any(|(above, own)| *above == wd && own.as_bytes() == name)
    }
}

fn watch_names(inotify: &OwnedFd, folder: &Path) -> Vec<(i32, OsString)> {
    let mut names = Vec::new();
    let mut path = folder.to_path_buf();
    for _ in 0..MOST_STEPS {
        let Some((wd, above, step)) = watch_nearest(inotify, &path) else {
            break;
        };
        if let Some(name) = step.file_name() {
            names.push((wd, name.to_os_string()));
        }
        if let Ok(target) = step.read_link() {
            path = above.join(target);
        } else if step == path || step.symlink_metadata().is_err() {
            break;
        }
    }
    names
}

fn watch_nearest(inotify: &OwnedFd, path: &Path) -> Option<(i32, PathBuf, PathBuf)> {
    for (step, above) in path.ancestors().zip(path.ancestors().skip(1)) {
        match inotify::add_watch(inotify, above, NAMES) {
            Ok(wd) => return Some((wd, above.to_path_buf(), step.to_path_buf())),
            Err(Errno::NOENT) => {}
            Err(_) => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::Arc;
    use std::{fs, thread};

    use nova_files_test_folder::TestFolder;

    use super::*;

    fn waits_in(folder: &Path, meanwhile: impl FnOnce(&Stop)) -> bool {
        let stop = Arc::new(Stop::new().unwrap());
        let watch = FolderWatch::start(folder).unwrap();
        meanwhile(&stop);
        thread::spawn(move || watch.changed(&stop).unwrap())
            .join()
            .unwrap()
    }

    #[test]
    fn a_change_made_before_the_wait_is_heard() {
        let folder = TestFolder::new("folder-watch-made");
        assert!(waits_in(folder.path(), |_| {
            fs::write(folder.join("new.txt"), "").unwrap();
        }));
        assert!(waits_in(folder.path(), |_| {
            fs::rename(folder.join("new.txt"), folder.join("other.txt")).unwrap();
        }));
        assert!(waits_in(folder.path(), |_| {
            fs::remove_file(folder.join("other.txt")).unwrap();
        }));
    }

    #[test]
    fn a_stopped_wait_says_nothing_changed() {
        let folder = TestFolder::new("folder-watch-stopped");
        assert!(!waits_in(folder.path(), Stop::stop));
    }

    #[test]
    fn a_folder_that_goes_or_comes_is_a_change() {
        let folder = TestFolder::new("folder-watch-gone");
        let gone = folder.join("gone");
        fs::create_dir(&gone).unwrap();
        assert!(waits_in(&gone, |_| fs::remove_dir(&gone).unwrap()));
        assert!(waits_in(&gone, |_| fs::create_dir(&gone).unwrap()));
        assert!(waits_in(&gone, |_| {
            fs::rename(&gone, folder.join("elsewhere")).unwrap();
        }));
    }

    #[test]
    fn a_folder_whose_parents_went_too_is_heard_coming_back() {
        let folder = TestFolder::new("folder-watch-parents");
        let target = folder.join("target");
        let debug = target.join("debug");
        assert!(waits_in(&debug, |_| fs::create_dir(&target).unwrap()));
        assert!(waits_in(&debug, |_| fs::remove_dir(&target).unwrap()));
        fs::create_dir(&target).unwrap();
        assert!(waits_in(&debug, |_| fs::create_dir(&debug).unwrap()));
    }

    #[test]
    fn a_linked_folder_is_heard_going_and_coming_back() {
        let folder = TestFolder::new("folder-watch-linked");
        let real = folder.join("elsewhere/real");
        fs::create_dir_all(&real).unwrap();
        let links = folder.join("links");
        fs::create_dir(&links).unwrap();
        let link = links.join("link");
        symlink("../elsewhere/real", &link).unwrap();
        assert!(waits_in(&link, |_| {
            fs::write(real.join("new"), "").unwrap();
        }));
        fs::remove_file(real.join("new")).unwrap();
        assert!(waits_in(&link, |_| fs::remove_dir(&real).unwrap()));
        assert!(waits_in(&link, |_| fs::create_dir(&real).unwrap()));
    }

    #[test]
    fn a_link_to_the_folder_it_is_in_is_followed() {
        let folder = TestFolder::new("folder-watch-itself");
        let link = folder.join("itself");
        symlink(".", &link).unwrap();
        assert!(waits_in(&link, |_| {
            fs::write(folder.join("new"), "").unwrap();
        }));
    }

    #[test]
    fn links_that_lead_to_each_other_end() {
        let folder = TestFolder::new("folder-watch-circle");
        let (one, two) = (folder.join("one"), folder.join("two"));
        symlink(&two, &one).unwrap();
        symlink(&one, &two).unwrap();
        assert!(FolderWatch::start(&one).is_err());
    }

    #[test]
    fn what_happens_beside_the_folder_is_no_change() {
        let folder = TestFolder::new("folder-watch-beside");
        let shown = folder.join("shown");
        fs::create_dir(&shown).unwrap();
        assert!(!waits_in(&shown, |stop| {
            fs::write(folder.join("beside"), "").unwrap();
            stop.stop();
        }));
    }

    #[test]
    fn only_a_folder_is_watched() {
        let folder = TestFolder::new("folder-watch-file");
        let file = folder.join("file");
        fs::write(&file, "").unwrap();
        assert!(FolderWatch::start(&file).is_err());
    }
}
