use std::io;
use std::os::fd::OwnedFd;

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
        poll(&mut [self.poll_fd()], Some(&Timespec::default())).is_ok_and(|ready| ready > 0)
    }

    pub fn poll_fd(&self) -> PollFd<'_> {
        PollFd::new(&self.wake, PollFlags::IN)
    }
}
