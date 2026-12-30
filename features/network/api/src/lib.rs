//! Network folders: shares on other computers, connected while they are
//! used, and the commands and events a client uses to work with them.
//!
//! A client connects with [`Command::Connect`]. The core may ask it for a
//! login ([`Event::LoginNeeded`], answered with [`Command::Login`]) and
//! ends with [`Event::Connected`]. From then on the share is a normal
//! folder until something disconnects it. Connecting a server instead of a
//! share logs in to it, and [`Command::ListShares`] then lists what it
//! shares.

#![forbid(unsafe_code)]

pub mod address;
mod service;

use std::sync::Arc;

use nova_files_api::{ListingId, Order};

pub use address::{Address, NotAnAddress, Scheme, Server, Share, Target};
pub use service::{
    Answer, Ask, Asked, Connected, Login, LoginAsked, NetworkFailure, NetworkOffer, NetworkService,
};

/// The most shares and servers that can be kept; one past it isn't.
pub const MAX_KEPT: usize = 64;

const HIDDEN_END: char = '$';

/// Whether a server means the share it calls `name` to stay out of sight.
pub fn is_hidden_share(name: &str) -> bool {
    name.ends_with(HIDDEN_END)
}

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
    /// The ones to show even while they aren't connected, and the servers to
    /// show in place of their shares, oldest first.
    pub kept: Vec<Target>,
    /// The SFTP ones that were connected in the list before this one and
    /// ended without [`Command::Disconnect`], as they do when the server
    /// goes away.
    pub lost: Vec<Share>,
}

/// A request from a client about network folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Ask for the shares; the answer is [`Event::Network`], sent again
    /// each time one comes, goes, or is kept or not.
    Watch,
    /// Connect `to`. The answer is [`Event::Connected`], after an
    /// [`Event::LoginNeeded`] for each login it takes.
    Connect { id: ConnectId, to: Target },
    /// List what `server` shares, as folders in a listing whose path is the
    /// server's address. A share whose name ends in `$` counts as hidden.
    /// It never asks for a login: a server that needs one answers with
    /// [`FolderUnreadable`], and so does one that can't be reached.
    ///
    /// [`FolderUnreadable`]: nova_files_api::Event::FolderUnreadable
    ListShares {
        id: ListingId,
        server: Server,
        order: Order,
    },
    /// The login [`Event::LoginNeeded`] `id` asked for.
    Login { id: ConnectId, login: Login },
    /// The key [`Event::KeyUnknown`] `id` showed is the server's.
    Trust(ConnectId),
    /// Give up on connect `id`.
    Cancel(ConnectId),
    /// Disconnect the share, or every connected one on the server. The answer
    /// is an [`Event::Disconnected`] for each share, or a single one with
    /// [`NetworkFailure::Copying`] while a copy to or from any of them runs,
    /// unless `anyway`, which cancels the copy first.
    Disconnect { target: Target, anyway: bool },
    /// Show the share or the server while it isn't connected too, or stop
    /// doing so.
    Keep { target: Target, keep: bool },
    /// Ask whether a connected share still answers. The answer is
    /// [`Event::Checked`].
    Check(Share),
}

/// What a [`Command::Connect`] opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// The share is connected.
    Share(Connected),
    /// The server lists its shares.
    Shares,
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
    /// Connect `id` reached a server for the first time, whose key has this
    /// fingerprint. [`Command::Trust`] goes on and [`Command::Cancel`]
    /// doesn't.
    KeyUnknown { id: ConnectId, fingerprint: String },
    /// Connect `id` is done.
    Connected {
        id: ConnectId,
        result: Result<Opened, NetworkFailure>,
    },
    /// [`Command::Disconnect`] is done.
    Disconnected {
        /// The share, or what [`Command::Disconnect`] named when a copy holds it.
        target: Target,
        result: Result<(), NetworkFailure>,
    },
    /// Whether the share answers, for [`Command::Check`].
    Checked { share: Share, answers: bool },
}
