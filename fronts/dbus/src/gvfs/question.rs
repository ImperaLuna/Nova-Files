#![expect(
    clippy::used_underscore_binding,
    reason = "zbus reads every argument of a method, used or not"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use futures::channel::oneshot;
use nova_files_network_api::{AskLogin, LoginAnswer, LoginAsked, Server};
use zbus::interface;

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

pub struct Questions {
    asker: Asker,
}

#[derive(Clone)]
struct Asker {
    server: Server,
    ask: AskLogin,
    unreachable: Arc<AtomicBool>,
}

impl Questions {
    pub const fn new(server: Server, ask: AskLogin, unreachable: Arc<AtomicBool>) -> Self {
        Self {
            asker: Asker {
                server,
                ask,
                unreachable,
            },
        }
    }
}

type PasswordReply = (bool, bool, String, String, String, bool, u32);
type ChoiceReply = (bool, bool, u32);

#[interface(name = "org.gtk.vfs.MountOperation")]
impl Questions {
    async fn ask_password(
        &self,
        _message: String,
        user: String,
        _domain: String,
        flags: u32,
    ) -> PasswordReply {
        let asked = LoginAsked {
            name: user,
            picks_name: flags & NEED_USERNAME != 0,
            can_remember: flags & SAVING_SUPPORTED != 0,
            guest: flags & ANONYMOUS_SUPPORTED != 0,
        };
        let person = self.asker.clone();
        let (sender, answer) = oneshot::channel();
        let spawned = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || sender.send(person.answer(asked)).ok());
        if spawned.is_err() {
            return reply(LoginAnswer::GiveUp);
        }
        reply(answer.await.unwrap_or(LoginAnswer::GiveUp))
    }

    #[expect(clippy::unused_self, reason = "a D-Bus method takes its object")]
    fn ask_question(&self, _message: String, _choices: Vec<String>) -> ChoiceReply {
        (true, true, 0)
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
    fn answer(&self, asked: LoginAsked) -> LoginAnswer {
        // GVfs asks for the login before it looks for the server.
        // https://gitlab.gnome.org/GNOME/gvfs/-/blob/1.62.0/daemon/gvfsbackendsmb.c
        if !asked.guest && !reach::answers(&self.server) {
            self.unreachable.store(true, Ordering::SeqCst);
            return LoginAnswer::GiveUp;
        }
        (self.ask)(asked)
    }
}

fn reply(answer: LoginAnswer) -> PasswordReply {
    let nothing = String::new;
    match answer {
        LoginAnswer::GiveUp => (
            true,
            true,
            nothing(),
            nothing(),
            nothing(),
            false,
            SAVE_NEVER,
        ),
        LoginAnswer::Guest => (
            true,
            false,
            nothing(),
            nothing(),
            nothing(),
            true,
            SAVE_NEVER,
        ),
        LoginAnswer::Login(login) => {
            let (domain, name) = login
                .name
                .split_once(DOMAIN_END)
                .unwrap_or(("", &login.name));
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

    fn login(name: &str, remember: bool) -> LoginAnswer {
        LoginAnswer::Login(Login {
            name: name.to_owned(),
            password: Password("pw".to_owned()),
            remember,
        })
    }

    #[test]
    fn a_name_with_a_domain_is_split_and_only_a_remembered_login_is_saved() {
        let text = str::to_owned;
        assert_eq!(
            reply(login("WORK\\me", true)),
            (true, false, text("pw"), text("me"), text("WORK"), false, 2)
        );
        assert_eq!(
            reply(login("me", false)),
            (true, false, text("pw"), text("me"), text(""), false, 0)
        );
    }

    #[test]
    fn a_guest_and_giving_up_send_no_password() {
        let (handled, aborted, password, _, _, guest, _) = reply(LoginAnswer::Guest);
        assert_eq!((handled, aborted, guest), (true, false, true));
        assert_eq!(password, "");
        let (handled, aborted, ..) = reply(LoginAnswer::GiveUp);
        assert_eq!((handled, aborted), (true, true));
    }
}
