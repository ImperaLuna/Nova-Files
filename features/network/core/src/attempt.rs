use std::sync::mpsc::Sender;

use nova_files_network_api::{Login, LoginAsked, Share};

pub struct Attempt {
    pub share: Share,
    pub answers: Option<Sender<Login>>,
    pub given_up: bool,
}

impl Attempt {
    pub const fn new(share: Share) -> Self {
        Self {
            share,
            answers: None,
            given_up: false,
        }
    }

    pub fn give_up(&mut self) {
        self.given_up = true;
        self.answers = None;
    }
}

#[derive(Default)]
pub struct Tried {
    guest: bool,
    known: bool,
    asked: bool,
    pub typed: Option<Login>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Guest,
    Known(Login),
    Ask { again: bool },
}

impl Tried {
    pub fn next(&mut self, asked: &LoginAsked, known: Option<&Login>) -> Next {
        if asked.guest && !self.guest {
            self.guest = true;
            return Next::Guest;
        }
        let usable = known.filter(|known| asked.picks_name || known.name == asked.name);
        if let Some(login) = usable.filter(|_| !self.known) {
            self.known = true;
            return Next::Known(login.clone());
        }
        Next::Ask {
            again: std::mem::replace(&mut self.asked, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use nova_files_api::Password;

    use super::*;

    fn login(name: &str) -> Login {
        Login {
            name: name.to_owned(),
            password: Password("pw".to_owned()),
            remember: false,
        }
    }

    fn asked(name: &str, picks_name: bool, guest: bool) -> LoginAsked {
        LoginAsked {
            name: name.to_owned(),
            picks_name,
            can_remember: true,
            guest,
        }
    }

    #[test]
    fn guest_comes_first_then_the_login_known_then_the_person() {
        let mut tried = Tried::default();
        let (asked, known) = (asked("me", true, true), login("other"));
        assert_eq!(tried.next(&asked, Some(&known)), Next::Guest);
        assert_eq!(tried.next(&asked, Some(&known)), Next::Known(known.clone()));
        assert_eq!(tried.next(&asked, Some(&known)), Next::Ask { again: false });
        assert_eq!(tried.next(&asked, Some(&known)), Next::Ask { again: true });
    }

    #[test]
    fn a_server_that_takes_no_guests_is_never_tried_as_one() {
        let mut tried = Tried::default();
        let asked = asked("me", true, false);
        assert_eq!(tried.next(&asked, None), Next::Ask { again: false });
    }

    #[test]
    fn a_user_in_the_address_is_only_answered_with_their_own_login() {
        let asked = asked("me", false, false);
        let mut tried = Tried::default();
        assert_eq!(
            tried.next(&asked, Some(&login("other"))),
            Next::Ask { again: false }
        );
        let mut tried = Tried::default();
        assert_eq!(
            tried.next(&asked, Some(&login("me"))),
            Next::Known(login("me"))
        );
    }
}
