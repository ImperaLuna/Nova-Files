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

/// A share that is connected, and the folder its files are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub share: Share,
    pub folder: PathBuf,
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
}

/// The answer to [`LoginAsked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginAnswer {
    Guest,
    Login(Login),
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
    /// The system has nothing that connects network folders (`GVfs`).
    NoService,
    /// A copy to or from the share still runs, of this many items.
    Copying { items: usize },
    /// Anything else, in the system's words.
    Failed(String),
}

/// Asks for the login. It may be called again when the last answer didn't
/// work, and waits as long as a person takes to type.
pub type AskLogin = Arc<dyn Fn(LoginAsked) -> LoginAnswer + Send + Sync>;

/// Connects shares and watches which ones are connected.
pub trait NetworkService: Send + Sync + 'static {
    /// Starts watching: `seen` gets the connected shares as they are now,
    /// then again each time one comes or goes, whichever program connected
    /// it, from a thread of the service's own. Called at most once.
    fn follow(&self, seen: Box<dyn Fn(Vec<Connected>) + Send + Sync>);

    /// Connects `share` and waits until it is done; the answer is the
    /// folder its files are in. Called on a thread of the core's own.
    ///
    /// # Errors
    /// Why it didn't connect.
    fn connect(&self, share: &Share, ask: AskLogin) -> Result<PathBuf, NetworkFailure>;

    /// The names of what `server` shares, in the order it gives them,
    /// logging in first when it has to. Called on a thread of the core's
    /// own.
    ///
    /// # Errors
    /// Why there is no list.
    fn shares(&self, server: &Server, ask: AskLogin) -> Result<Vec<String>, NetworkFailure>;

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
