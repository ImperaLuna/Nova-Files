use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::io::Errno;

// FUSE keeps what it knew of a folder for a second, so a share connected again right away reads
// as broken until that is over. https://libfuse.github.io/doxygen/structfuse__config.html
const FORGETS_WITHIN: Duration = Duration::from_secs(3);
const NEXT_TRY: Duration = Duration::from_millis(100);

pub fn until_readable(folder: &Path) {
    let began = Instant::now();
    let (_never_sent, pause) = mpsc::channel::<()>();
    while stale(folder) && began.elapsed() < FORGETS_WITHIN {
        pause.recv_timeout(NEXT_TRY).ok();
    }
}

fn stale(folder: &Path) -> bool {
    let read = fs::read_dir(folder);
    read.is_err_and(|error| {
        matches!(
            Errno::from_io_error(&error),
            Some(Errno::IO | Errno::NOENT | Errno::STALE | Errno::NOTCONN)
        )
    })
}

#[cfg(test)]
mod tests {
    use std::thread;

    use nova_files_test_folder::TestFolder;

    use super::*;

    #[test]
    fn a_folder_that_shows_up_late_is_waited_for() {
        let home = TestFolder::new("settle");
        let folder = home.join("share");
        let late = folder.clone();
        let maker = thread::spawn(move || fs::create_dir(late).unwrap());
        until_readable(&folder);
        maker.join().unwrap();
        assert!(!stale(&folder));
        fs::write(home.join("file"), "").unwrap();
        assert!(!stale(&home.join("file")));
    }
}
