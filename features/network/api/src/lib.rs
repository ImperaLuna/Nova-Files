//! Network folders: shares on other computers, connected while they are
//! used, and the commands and events a client uses to work with them.
//!
//! A client connects with [`Command::Connect`]. The core may ask it for a
//! login ([`Event::LoginNeeded`], answered with [`Command::Login`]) and
//! ends with [`Event::Connected`]. From then on the share is a normal
//! folder until something disconnects it.

#![forbid(unsafe_code)]

pub mod address;
mod service;

use std::path::PathBuf;
use std::sync::Arc;

pub use address::{Address, NotAnAddress, Share};
pub use service::{
    AskLogin, Connected, Login, LoginAnswer, LoginAsked, NetworkFailure, NetworkOffer,
    NetworkService,
};

/// The most shares that can be kept; one past it isn't.
pub const MAX_KEPT: usize = 64;

/// Names one [`Command::Connect`]. The client picks it; the core only
/// echoes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectId(pub u64);

/// The shares a client shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkList {
    /// The ones that are connected, by whichever program, in the order the
    /// system gives them.
    pub connected: Vec<Connected>,
    /// The ones to show even while they aren't connected, oldest first.
    pub kept: Vec<Share>,
}

/// A request from a client about network folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Ask for the shares; the answer is [`Event::Network`], sent again
    /// each time one comes, goes, or is kept or not.
    Watch,
    /// Connect `share`. The answer is [`Event::Connected`], after an
    /// [`Event::LoginNeeded`] for each login it takes.
    Connect { id: ConnectId, share: Share },
    /// The login [`Event::LoginNeeded`] `id` asked for.
    Login { id: ConnectId, login: Login },
    /// Give up on connect `id`.
    Cancel(ConnectId),
    /// Disconnect the share. The answer is [`Event::Disconnected`]: with
    /// [`NetworkFailure::Copying`] while a copy to or from it runs, unless
    /// `anyway`, which cancels the copy first.
    Disconnect { share: Share, anyway: bool },
    /// Show the share while it isn't connected too, or stop doing so.
    Keep { share: Share, keep: bool },
    /// Ask whether a connected share still answers. The answer is
    /// [`Event::Checked`].
    Check(Share),
}

/// Something the core tells a client about network folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The shares, answering [`Command::Watch`], and sent again when they
    /// change.
    Network(Arc<NetworkList>),
    /// Connect `id` needs a login. `again` when the one before it was
    /// wrong.
    LoginNeeded {
        id: ConnectId,
        asked: LoginAsked,
        again: bool,
    },
    /// Connect `id` is done, with the folder the share's files are in.
    Connected {
        id: ConnectId,
        result: Result<PathBuf, NetworkFailure>,
    },
    /// [`Command::Disconnect`] is done.
    Disconnected {
        share: Share,
        result: Result<(), NetworkFailure>,
    },
    /// Whether the share answers, for [`Command::Check`].
    Checked { share: Share, answers: bool },
}
