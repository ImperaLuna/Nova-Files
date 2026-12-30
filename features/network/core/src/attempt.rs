use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use nova_files_api::{ClientId, EventSink};
use nova_files_network_api::{Answer, ConnectId, Login, LoginAsked, Target};

pub type Asking = (ClientId, ConnectId);
pub type Events = Arc<dyn EventSink>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    Login,
    Key,
}

impl About {
    const fn takes(self, answer: &Answer) -> bool {
        match answer {
            Answer::Trust => matches!(self, Self::Key),
            Answer::Login(_) | Answer::Guest => matches!(self, Self::Login),
            Answer::GiveUp => true,
        }
    }
}

pub struct Attempt {
    pub to: Target,
    askers: Vec<(Asking, Events)>,
    question: Option<(Asking, About, Sender<Answer>)>,
    given_up: bool,
}

impl Attempt {
    pub fn new(to: Target, asking: Asking, events: Events) -> Self {
        Self {
            to,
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
        self.question.take_if(|(asking, ..)| leaves(*asking));
    }

    pub fn answer(&mut self, asking: Asking, answer: &Answer) {
        let answered = self
            .question
            .take_if(|(asked, about, _)| *asked == asking && about.takes(answer));
        if let Some((.., answers)) = answered {
            answers.send(answer.clone()).ok();
        }
    }

    pub fn ask(&mut self, about: About) -> Option<(Asking, Events, Receiver<Answer>)> {
        let Some((asking, events)) = self.askers.last() else {
            self.given_up = true;
            return None;
        };
        let (answers, answered) = mpsc::channel();
        self.question = Some((*asking, about, answers));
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
    asked: Vec<Option<String>>,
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
        let usable = known
            .filter(|_| asked.question.is_none())
            .filter(|known| asked.picks_name || known.name == asked.name);
        if let Some(login) = usable.filter(|_| !self.known) {
            self.known = true;
            return Next::Known(login.clone());
        }
        let same = self.asked.contains(&asked.question);
        let password_again = asked.can_remember && self.asked.contains(&None);
        let again = same || password_again;
        self.asked.push(asked.question.clone());
        Next::Ask { again }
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
            question: None,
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

    #[test]
    fn a_question_goes_to_the_person_and_only_the_same_one_is_asked_again() {
        let mut tried = Tried::default();
        let question = |words: &str| LoginAsked {
            question: Some(words.to_owned()),
            can_remember: false,
            ..asked("me", false, false)
        };
        let mut next = |words| tried.next(&question(words), Some(&login("me")));
        assert_eq!(next("Password"), Next::Ask { again: false });
        assert_eq!(next("Code"), Next::Ask { again: false });
        assert_eq!(next("Code"), Next::Ask { again: true });
    }

    #[test]
    fn a_password_asked_for_again_in_other_words_was_wrong_but_a_code_is_new() {
        let then = |can_remember| {
            let mut tried = Tried::default();
            let first = asked("", true, false);
            assert_eq!(tried.next(&first, None), Next::Ask { again: false });
            let second = LoginAsked {
                question: Some("Enter it".to_owned()),
                can_remember,
                ..asked("me", false, false)
            };
            tried.next(&second, None)
        };
        assert_eq!(then(true), Next::Ask { again: true });
        assert_eq!(then(false), Next::Ask { again: false });
    }
}
