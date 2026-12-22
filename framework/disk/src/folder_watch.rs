use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use crate::stop::Stop;

const QUIET: Duration = Duration::from_millis(150);
const LONGEST_WAIT: Duration = Duration::from_secs(1);
const READ_BUFFER: usize = 4096;
const CHANGES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::ONLYDIR);

pub struct FolderWatch {
    inotify: OwnedFd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Nothing,
    Change,
    Gone,
}

impl FolderWatch {
    pub fn start(folder: &Path) -> io::Result<Self> {
        let inotify = inotify::init(CreateFlags::CLOEXEC.union(CreateFlags::NONBLOCK))?;
        inotify::add_watch(&inotify, folder, CHANGES)?;
        Ok(Self { inotify })
    }

    pub fn changed(&self, stop: &Stop) -> io::Result<bool> {
        let mut first: Option<Instant> = None;
        loop {
            let left = first.map(|first| LONGEST_WAIT.saturating_sub(first.elapsed()));
            if left == Some(Duration::ZERO) {
                return Ok(true);
            }
            let timeout = left.map(|left| Timespec {
                tv_sec: 0,
                tv_nsec: i64::from(QUIET.min(left).subsec_nanos()),
            });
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
            match self.read()? {
                Heard::Nothing => {}
                Heard::Change => {
                    first.get_or_insert_with(Instant::now);
                }
                Heard::Gone => return Ok(first.is_some()),
            }
        }
    }

    fn read(&self) -> io::Result<Heard> {
        let mut buffer = [MaybeUninit::uninit(); READ_BUFFER];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        let mut heard = Heard::Nothing;
        loop {
            match reader.next() {
                Ok(event) if event.events().contains(ReadFlags::IGNORED) => return Ok(Heard::Gone),
                Ok(_) => heard = Heard::Change,
                Err(Errno::AGAIN) => return Ok(heard),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
    fn a_folder_that_goes_ends_the_wait() {
        let folder = TestFolder::new("folder-watch-gone");
        let gone = folder.join("gone");
        fs::create_dir(&gone).unwrap();
        assert!(!waits_in(&gone, |_| fs::remove_dir(&gone).unwrap()));
    }

    #[test]
    fn only_a_folder_is_watched() {
        let folder = TestFolder::new("folder-watch-file");
        let file = folder.join("file");
        fs::write(&file, "").unwrap();
        assert!(FolderWatch::start(&file).is_err());
    }
}
