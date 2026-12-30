use gpui::{App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Subscription};
use nova_files_api::Password;
use nova_files_network_api::{Command, Login, LoginAsked};
use nova_files_shell::{TextField, TextFieldEvent};

use crate::{NetworkPart, Showing};

const NAME: &str = "Name";
const PASSWORD: &str = "Password";
const NOTHING: &str = "";

pub struct Card {
    pub asked: LoginAsked,
    pub again: bool,
    pub remember: bool,
    pub sent: bool,
    pub name: Entity<TextField>,
    pub password: Entity<TextField>,
    _events: Vec<Subscription>,
}

impl Card {
    pub fn new(
        asked: LoginAsked,
        (again, before): (bool, Option<Self>),
        cx: &mut Context<NetworkPart>,
    ) -> Self {
        let one_thing = asked.question.is_some();
        let typed = before
            .as_ref()
            .map(|before| before.name.read(cx).text().to_owned());
        let start = typed.unwrap_or_else(|| asked.name.clone());
        let name = cx.new(|cx| {
            let mut field = TextField::new(cx).with_placeholder(NAME);
            field.set_text(&start, cx);
            field
        });
        let hint = if one_thing { NOTHING } else { PASSWORD };
        let password = cx.new(|cx| TextField::new(cx).with_placeholder(hint).hiding());
        let events = vec![
            cx.subscribe(&name, |part, _, event, cx| match event {
                TextFieldEvent::Submitted => part.focus_password(cx),
                TextFieldEvent::Cancelled => part.cancel(cx),
                TextFieldEvent::Changed => {}
            }),
            cx.subscribe(&password, |part, _, event, cx| match event {
                TextFieldEvent::Submitted => part.give_login(cx),
                TextFieldEvent::Cancelled => part.cancel(cx),
                TextFieldEvent::Changed => {}
            }),
        ];
        Self {
            asked,
            again,
            remember: before.is_some_and(|before| before.remember),
            sent: false,
            name,
            password,
            _events: events,
        }
    }

    pub fn first_empty(&self, cx: &App) -> FocusHandle {
        let name = self.name.read(cx);
        if self.asked.picks_name && name.text().is_empty() {
            name.focus_handle(cx)
        } else {
            self.password.read(cx).focus_handle(cx)
        }
    }
}

impl NetworkPart {
    const fn card(&mut self) -> Option<&mut Card> {
        match &mut self.showing {
            Some(Showing::Connecting(connecting)) => connecting.card.as_mut(),
            _ => None,
        }
    }

    fn focus_password(&mut self, cx: &mut Context<Self>) {
        if let Some(card) = self.card() {
            let field = card.password.read(cx).focus_handle(cx);
            self.host.nav.update(cx, |nav, cx| nav.focus(field, cx));
        }
    }

    pub(crate) fn toggle_remember(&mut self, cx: &mut Context<Self>) {
        if let Some(card) = self.card() {
            card.remember = !card.remember;
            cx.notify();
        }
    }

    pub(crate) fn trust(&mut self, cx: &mut Context<Self>) {
        let Some(Showing::Connecting(connecting)) = &mut self.showing else {
            return;
        };
        if connecting.key.take().is_some() {
            let id = connecting.id;
            self.send(Command::Trust(id));
            cx.notify();
        }
    }

    pub(crate) fn give_login(&mut self, cx: &mut Context<Self>) {
        let Some(Showing::Connecting(connecting)) = &mut self.showing else {
            return;
        };
        let id = connecting.id;
        let Some(card) = connecting.card.as_mut().filter(|card| !card.sent) else {
            return;
        };
        let password = card.password.read(cx).text().to_owned();
        let name = card.name.read(cx).text().trim().to_owned();
        let needs_name = card.asked.question.is_none();
        if password.is_empty() || (needs_name && name.is_empty()) {
            let field = card.first_empty(cx);
            self.host.nav.update(cx, |nav, cx| nav.focus(field, cx));
            return;
        }
        card.sent = true;
        card.password.update(cx, |field, cx| field.set_text("", cx));
        let login = Login {
            name,
            password: Password(password),
            remember: card.remember && card.asked.can_remember,
        };
        self.send(Command::Login { id, login });
        self.focus_list(cx);
        cx.notify();
    }
}
