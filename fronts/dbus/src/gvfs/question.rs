#![expect(
    clippy::used_underscore_binding,
    reason = "zbus reads every argument of a method, used or not"
)]

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use futures::channel::oneshot;
use nova_files_network_api::{Answer, Ask, Asked, LoginAsked, NetworkFailure, Scheme, Server};
use zbus::interface;

use super::host_key::{About, Known, SshTools};
use super::reach;

pub const PATH: &str = "/io/github/ImperaLuna/NovaFiles/NetworkLogin";
const THREAD: &str = "nova-files-dbus-login";
const DOMAIN_END: char = '\\';

// What `AskPassword` asks for and how long an answer is kept, as GLib numbers them.
// https://docs.gtk.org/gio/flags.AskPasswordFlags.html
const NEED_USERNAME: u32 = 1 << 1;
const SAVING_SUPPORTED: u32 = 1 << 3;
const ANONYMOUS_SUPPORTED: u32 = 1 << 4;
const SAVE_NEVER: u32 = 0;
const SAVE_PERMANENTLY: u32 = 2;

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Failed(NetworkFailure),
    KeySaved,
}

pub type Stopped = Arc<Mutex<Option<Stop>>>;

pub struct Questions {
    asker: Asker,
}

#[derive(Clone)]
struct Asker {
    server: Server,
    ssh: SshTools,
    ask: Ask,
    stopped: Stopped,
}

impl Questions {
    pub fn new((server, ssh): (Server, SshTools), ask: Ask, stopped: Stopped) -> Self {
        Self {
            asker: Asker {
                server,
                ssh,
                ask,
                stopped,
            },
        }
    }
}

type PasswordReply = (bool, bool, String, String, String, bool, u32);
type ChoiceReply = (bool, bool, u32);

// GVfs offers going on first and giving up second.
// https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gvfsbackendsftp.c
const YES: ChoiceReply = (true, false, 0);
const NO: ChoiceReply = (true, true, 1);
const FINGERPRINT: &str = "SHA256:";
const NOT_READ: [&str; 2] = ["???", "MD5:"];

#[interface(name = "org.gtk.vfs.MountOperation")]
impl Questions {
    async fn ask_password(
        &self,
        message: String,
        user: String,
        _domain: String,
        flags: u32,
    ) -> PasswordReply {
        let picks_name = flags & NEED_USERNAME != 0;
        let asks_one_thing = self.asker.server.scheme == Scheme::Sftp && !picks_name;
        let asked = LoginAsked {
            question: asks_one_thing.then(|| last_line(&message)),
            name: user,
            picks_name,
            can_remember: flags & SAVING_SUPPORTED != 0,
            guest: flags & ANONYMOUS_SUPPORTED != 0,
        };
        let person = self.asker.clone();
        let answer = on_a_thread(move || person.answer(asked)).await;
        let named = match self.asker.server.scheme {
            Scheme::Smb => Named::WithDomain,
            Scheme::Sftp if asks_one_thing => Named::Unchanged,
            Scheme::Sftp => Named::Whole,
        };
        reply(answer.unwrap_or(Answer::GiveUp), named)
    }

    async fn ask_question(&self, message: String, _choices: Vec<String>) -> ChoiceReply {
        let person = self.asker.clone();
        let answer = on_a_thread(move || person.trusts(&message)).await;
        if answer == Some(true) { YES } else { NO }
    }

    #[expect(clippy::unused_self, reason = "a D-Bus method takes its object")]
    fn show_processes(
        &self,
        _message: String,
        _choices: Vec<String>,
        _processes: Vec<i32>,
    ) -> ChoiceReply {
        (true, true, 0)
    }

    #[expect(clippy::unused_self, reason = "a D-Bus method takes its object")]
    fn show_unmount_progress(&self, _message: String, _time_left: i64, _bytes_left: i64) {}

    #[expect(clippy::unused_self, reason = "a D-Bus method takes its object")]
    const fn aborted(&self) {}
}

impl Asker {
    fn answer(&self, asked: LoginAsked) -> Answer {
        // GVfs asks for an SMB login before it looks for the server.
        // https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gvfsbackendsmb.c
        let blind = self.server.scheme == Scheme::Smb && !asked.guest;
        if blind && !reach::answers(&self.server) {
            self.stop(Stop::Failed(NetworkFailure::Unreachable));
            return Answer::GiveUp;
        }
        (self.ask)(Asked::Login(asked))
    }

    fn trusts(&self, message: &str) -> bool {
        let shown = fingerprint(message);
        let not_read = NOT_READ.iter().any(|mark| message.contains(mark));
        let new = if shown.is_none() && not_read {
            let Some(key) = self.ssh.read(&self.server) else {
                self.stop(Stop::Failed(failed("the server's key can't be read")));
                return false;
            };
            Some(key)
        } else {
            None
        };
        let known = match (&new, &shown) {
            (Some(key), _) => self.ssh.known(&self.server, &About::Key(key)),
            (None, Some(_)) => self.ssh.known(&self.server, &About::Question(message)),
            (None, None) => Known::ByAnotherKey,
        };
        let refused = match known {
            Known::Never => None,
            Known::ByAnotherKey => Some(NetworkFailure::KeyChanged),
            Known::AsksAboutAnotherHost => Some(failed("a host on the way isn't known to ssh")),
            Known::CantTell => Some(failed("ssh can't say whether the server is known")),
        };
        if let Some(failure) = refused {
            self.stop(Stop::Failed(failure));
            return false;
        }
        let fingerprint = new.as_ref().map(|key| key.fingerprint.clone()).or(shown);
        let Some(fingerprint) = fingerprint else {
            return false;
        };
        if (self.ask)(Asked::Key { fingerprint }) != Answer::Trust {
            self.stop(Stop::Failed(NetworkFailure::Cancelled));
            return false;
        }
        let Some(key) = new else {
            return true;
        };
        self.stop(match key.save() {
            Ok(()) => Stop::KeySaved,
            Err(error) => Stop::Failed(NetworkFailure::Failed(error.to_string())),
        });
        false
    }

    fn stop(&self, why: Stop) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
    }
}

async fn on_a_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (sender, done) = oneshot::channel();
    thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || sender.send(work()).ok())
        .ok()?;
    done.await.ok()
}

fn failed(words: &str) -> NetworkFailure {
    NetworkFailure::Failed(words.to_owned())
}

fn last_line(message: &str) -> String {
    let line = message.lines().rev().find(|line| !line.trim().is_empty());
    let line = line.unwrap_or_default().trim();
    line.strip_suffix(':').unwrap_or(line).to_owned()
}

pub fn fingerprint(message: &str) -> Option<String> {
    let (_, after) = message.split_once(FINGERPRINT)?;
    let hash: String = after
        .chars()
        .take_while(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '+' | '/' | '='))
        .collect();
    (!hash.is_empty()).then(|| format!("{FINGERPRINT}{hash}"))
}

// GVfs takes an empty name as the one it asked with.
// https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gmountsource.c
#[derive(Debug, Clone, Copy)]
enum Named {
    WithDomain,
    Whole,
    Unchanged,
}

fn reply(answer: Answer, named: Named) -> PasswordReply {
    let nothing = String::new;
    match answer {
        Answer::GiveUp | Answer::Trust => (
            true,
            true,
            nothing(),
            nothing(),
            nothing(),
            false,
            SAVE_NEVER,
        ),
        Answer::Guest => (
            true,
            false,
            nothing(),
            nothing(),
            nothing(),
            true,
            SAVE_NEVER,
        ),
        Answer::Login(login) => {
            let split = login.name.split_once(DOMAIN_END);
            let (domain, name) = match named {
                Named::WithDomain => split.unwrap_or(("", &login.name)),
                Named::Whole => ("", login.name.as_str()),
                Named::Unchanged => ("", ""),
            };
            let save = if login.remember {
                SAVE_PERMANENTLY
            } else {
                SAVE_NEVER
            };
            let (name, domain) = (name.to_owned(), domain.to_owned());
            (true, false, login.password.0, name, domain, false, save)
        }
    }
}

#[cfg(test)]
mod tests {
    use nova_files_api::Password;
    use nova_files_network_api::Login;

    use super::*;

    fn login(name: &str, remember: bool) -> Answer {
        Answer::Login(Login {
            name: name.to_owned(),
            password: Password("pw".to_owned()),
            remember,
        })
    }

    #[test]
    fn a_name_with_a_domain_is_split_and_only_a_remembered_login_is_saved() {
        let text = str::to_owned;
        assert_eq!(
            reply(login("WORK\\me", true), Named::WithDomain),
            (true, false, text("pw"), text("me"), text("WORK"), false, 2)
        );
        assert_eq!(
            reply(login("me", false), Named::WithDomain),
            (true, false, text("pw"), text("me"), text(""), false, 0)
        );
        let sent = |named| reply(login("WORK\\me", false), named).3;
        assert_eq!(sent(Named::Whole), "WORK\\me", "ssh takes the name whole");
        assert_eq!(sent(Named::Unchanged), "");
    }

    #[test]
    fn a_guest_and_giving_up_send_no_password() {
        let (handled, aborted, password, _, _, guest, _) = reply(Answer::Guest, Named::WithDomain);
        assert_eq!((handled, aborted, guest), (true, false, true));
        assert_eq!(password, "");
        let (handled, aborted, ..) = reply(Answer::GiveUp, Named::WithDomain);
        assert_eq!((handled, aborted), (true, true));
    }

    #[test]
    fn a_key_s_fingerprint_and_a_question_are_read_from_gvfs_s_words() {
        let words = "Identity Verification Failed\nVerifying the identity of “pi” failed.\n\n\
                     The identity sent by the remote computer is “SHA256:q7Vd0+/k=”. If you want";
        assert_eq!(fingerprint(words).as_deref(), Some("SHA256:q7Vd0+/k="));
        let differs = "The host key for “pi” differs from the key for the IP address “10.0.0.7”";
        assert_eq!(fingerprint(differs), None);
        assert_eq!(fingerprint("“SHA256:”"), None);
        assert_eq!(
            last_line("Authentication Required\nEnter passphrase for “me” on “pi”:"),
            "Enter passphrase for “me” on “pi”"
        );
        assert_eq!(last_line(""), "");
    }
}
