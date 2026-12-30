//! What connects and disconnects shares for the core.
//!
//! The core can't speak D-Bus, where the system's network folders (`GVfs`)
//! live, so the program hands it a [`NetworkService`] that does. The
//! service starts nothing until the first client asks.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use nova_files_api::Password;

use crate::address::{Server, Share};

/// A share that is connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub share: Share,
    /// The folder its files are in.
    pub folder: PathBuf,
    /// Where to start inside `folder`: the user's own folder on an SFTP
    /// server, otherwise `folder` itself.
    pub start: PathBuf,
}

/// Who to connect as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    /// The user, or `domain\user`.
    pub name: String,
    pub password: Password,
    /// Whether the system keeps it for the next visit.
    pub remember: bool,
}

/// What a server wants to know before it connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginAsked {
    /// The name to start from; empty when there is none.
    pub name: String,
    /// Whether the name can be changed. An address with a user in it has
    /// already picked one.
    pub picks_name: bool,
    /// Whether the system has somewhere to keep the login.
    pub can_remember: bool,
    /// Whether connecting without a login may work.
    pub guest: bool,
    /// The system's own words when it asks for one thing only, such as a
    /// key's passphrase or a sign-in code. That answer goes in the
    /// password, and the name doesn't matter.
    pub question: Option<String>,
}

/// What has to be known before a server connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Login(LoginAsked),
    /// Whether the key with this fingerprint is the server's.
    Key {
        fingerprint: String,
    },
}

/// The answer to [`Asked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Guest,
    Login(Login),
    /// The key is the server's.
    Trust,
    /// Give up connecting.
    GiveUp,
}

/// Why a share didn't connect or disconnect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkFailure {
    /// The client gave up.
    Cancelled,
    /// No server answers at that address.
    Unreachable,
    /// The server answers, and has no share by that name.
    NoShare,
    /// The server takes none of the logins there are.
    Refused,
    /// The server's key isn't the one it had before.
    KeyChanged,
    /// The system has nothing that connects network folders (`GVfs`).
    NoService,
    /// A copy to or from the share still runs, of this many items.
    Copying { items: usize },
    /// Anything else, in the system's words.
    Failed(String),
}

/// Asks what has to be known. It may be called again when the last answer
/// didn't work, and waits as long as a person takes to type.
pub type Ask = Arc<dyn Fn(Asked) -> Answer + Send + Sync>;

/// Connects shares and watches which ones are connected.
pub trait NetworkService: Send + Sync + 'static {
    /// Starts watching: `seen` gets the connected shares as they are now,
    /// then again each time one comes or goes, whichever program connected
    /// it, from a thread of the service's own. Called at most once.
    fn follow(&self, seen: Box<dyn Fn(Vec<Connected>) + Send + Sync>);

    /// Connects `share` and waits until it is done. Called on a thread of
    /// the core's own.
    ///
    /// # Errors
    /// Why it didn't connect.
    fn connect(&self, share: &Share, ask: Ask) -> Result<Connected, NetworkFailure>;

    /// The names of what `server` shares, in the order it gives them,
    /// logging in first when it has to. Called on a thread of the core's
    /// own.
    ///
    /// # Errors
    /// Why there is no list.
    fn shares(&self, server: &Server, ask: Ask) -> Result<Vec<String>, NetworkFailure>;

    /// Disconnects `share`, whoever uses it. Called on a thread of the
    /// core's own. A share that isn't connected counts as done.
    ///
    /// # Errors
    /// Why it is still connected.
    fn disconnect(&self, share: &Share) -> Result<(), NetworkFailure>;
}

/// Hands the core its [`NetworkService`] through `Connector::offer`. The
/// core uses only the first one it gets.
pub struct NetworkOffer(pub Arc<dyn NetworkService>);

impl fmt::Debug for NetworkOffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NetworkOffer")
    }
}
