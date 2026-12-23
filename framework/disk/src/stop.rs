use std::io;
use std::os::fd::OwnedFd;
use std::time::Duration;

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};

const WAKE: u64 = 1;

pub struct Stop {
    wake: OwnedFd,
}

impl Stop {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            wake: eventfd(0, EventfdFlags::CLOEXEC)?,
        })
    }

    pub fn stop(&self) {
        if let Err(error) = rustix::io::write(&self.wake, &WAKE.to_ne_bytes()) {
            log::warn!("could not stop a watch: {error}");
        }
    }

    pub fn stopped(&self) -> bool {
        self.stopped_within(Duration::ZERO)
    }

    pub fn stopped_within(&self, wait: Duration) -> bool {
        poll(&mut [self.poll_fd()], Some(&timespec(wait))).is_ok_and(|ready| ready > 0)
    }

    pub fn poll_fd(&self) -> PollFd<'_> {
        PollFd::new(&self.wake, PollFlags::IN)
    }
}

pub fn timespec(wait: Duration) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(wait.subsec_nanos()),
    }
}
