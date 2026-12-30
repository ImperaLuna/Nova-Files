use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use nova_files_api::{ClientId, EventSink};
use nova_files_network_api::{ConnectId, Login, LoginAsked, Share};

pub type Asking = (ClientId, ConnectId);
pub type Events = Arc<dyn EventSink>;

pub struct Attempt {
    pub share: Share,
    askers: Vec<(Asking, Events)>,
    question: Option<(Asking, Sender<Login>)>,
    given_up: bool,
}

impl Attempt {
    pub fn new(share: Share, asking: Asking, events: Events) -> Self {
        Self {
            share,
            askers: vec![(asking, events)],
            question: None,
            given_up: false,
        }
    }

    pub fn join(&mut self, asking: Asking, events: Events) {
        self.askers.push((asking, events));
        self.question = None;
    }

    pub fn leave(&mut self, leaves: impl Fn(Asking) -> bool) {
        self.askers.retain(|(asking, _)| !leaves(*asking));
        self.question.take_if(|(asking, _)| leaves(*asking));
    }

    pub fn answer(&mut self, asking: Asking, login: &Login) {
        if let Some((_, answers)) = self.question.take_if(|(asked, _)| *asked == asking) {
            answers.send(login.clone()).ok();
        }
    }

    pub fn ask(&mut self) -> Option<(Asking, Events, Receiver<Login>)> {
        let Some((asking, events)) = self.askers.last() else {
            self.given_up = true;
            return None;
        };
        let (answers, answered) = mpsc::channel();
        self.question = Some((*asking, answers));
        Some((*asking, Arc::clone(events), answered))
    }

    pub fn starts_over(&mut self) -> bool {
        std::mem::take(&mut self.given_up) && !self.askers.is_empty()
    }

    pub fn into_askers(self) -> Vec<(Asking, Events)> {
        self.askers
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
