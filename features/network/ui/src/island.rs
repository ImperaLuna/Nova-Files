use std::iter;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, transparent_black,
};
use nova_files_network_api::{NetworkFailure, Share, Target};
use nova_files_shell::assets::Icon;
use nova_files_shell::island::look::{floating, label, square, worded};
use nova_files_shell::theme::{Colors, radius, size, text};
use nova_files_shell::widgets::{icon, tick_box};
use nova_files_shell::{Scene, TextField, format};

use crate::connecting::Connecting;
use crate::login::Card;
use crate::{NetworkPart, Offer, Showing};

const CANCEL: &str = "Cancel";
const CONNECT: &str = "Connect";
const DISCONNECT: &str = "Disconnect";
const RECONNECT: &str = "Reconnect";
const REMEMBER: &str = "Remember";
const RETRY: &str = "Retry";
const SHOW_SHARES: &str = "Show shares";

const CONNECTING: &str = ": connecting";
const LOGIN_NEEDED: &str = ": needs a login";
const LOGIN_WRONG: &str = ": wrong name or password";
const WAITING: &str = ": waiting for an answer";
const GONE: &str = ": stopped answering";
const GONE_COPYING: &str = ": stopped answering, the copy didn't finish";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Unreachable,
    NoShare(String),
    Unreadable,
    NoService,
    Failed,
}

impl Said {
    pub(crate) fn of(failure: &NetworkFailure, tried: Connecting) -> Option<(Self, Option<Offer>)> {
        Some(match failure {
            NetworkFailure::Cancelled => return None,
            NetworkFailure::Unreachable => (Self::Unreachable, Some(Offer::Retry(tried))),
            NetworkFailure::NoShare => match tried.address.to {
                Target::Share(share) => {
                    let shares = Offer::Shares(share.on());
                    (Self::NoShare(share.name), Some(shares))
                }
                Target::Server(_) => (Self::Failed, Some(Offer::Retry(tried))),
            },
            NetworkFailure::NoService => (Self::NoService, None),
            NetworkFailure::Copying { .. } | NetworkFailure::Failed(_) => {
                (Self::Failed, Some(Offer::Retry(tried)))
            }
        })
    }

    fn words(&self) -> SharedString {
        match self {
            Self::Unreachable => ": can't be reached".into(),
            Self::NoShare(share) => format!(": no share named {share}").into(),
            Self::Unreadable => ": can't be read".into(),
            Self::NoService => ": network folders need GVfs".into(),
            Self::Failed => ": can't be opened".into(),
        }
    }
}

impl NetworkPart {
    pub fn says(&self) -> Option<(String, SharedString)> {
        Some(match self.showing.as_ref()? {
            Showing::Connecting(connecting) => {
                let words = match &connecting.card {
                    Some(card) if !card.sent && card.again => LOGIN_WRONG,
                    Some(card) if !card.sent => LOGIN_NEEDED,
                    _ => CONNECTING,
                };
                (connecting.address.to.server().name, words.into())
            }
            Showing::Failed { name, said, .. } => (name.to_string(), said.words()),
            Showing::Waiting { server, .. } => (server.clone(), WAITING.into()),
            Showing::Gone {
                share, checking, ..
            } => {
                let words = match checking {
                    true => CONNECTING,
                    false if self.copy_is_broken(share) => GONE_COPYING,
                    false => GONE,
                };
                (share.server.clone(), words.into())
            }
            Showing::Copying { share, items } => {
                let items = format::count(*items, format::ITEM, format::ITEMS);
                (
                    share.name.clone(),
                    format!(": still copying {items}").into(),
                )
            }
        })
    }
}

pub const fn applies(part: &NetworkPart, scene: &Scene, _: &App) -> bool {
    part.showing.is_some() && !scene.picker
}

pub fn island(
    part: &mut NetworkPart,
    _: &Scene,
    window: &mut Window,
    cx: &mut Context<NetworkPart>,
) -> Option<AnyElement> {
    let colors = Colors::of(cx);
    let said = said(part.says()?, &colors);
    let shown = match part.showing.as_ref()? {
        Showing::Connecting(connecting) => match &connecting.card {
            Some(card) if !card.sent => return Some(login(card, said, &colors, (window, cx))),
            _ => vec![said, cancel(&colors, cx)],
        },
        Showing::Failed { offers, .. } => {
            let again = offers.as_ref().map(|offer| {
                let words = match offer {
                    Offer::Retry(_) => RETRY,
                    Offer::Shares(_) => SHOW_SHARES,
                };
                worded("island-retry", words, &colors)
                    .text_color(colors.accept)
                    .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.take_offer(cx)))
                    .into_any_element()
            });
            let close = square("island-dismiss", &colors)
                .child(icon(Icon::Close, size::BUTTON_ICON, colors.text_soft))
                .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.show(None, cx)))
                .into_any_element();
            iter::once(said).chain(again).chain([close]).collect()
        }
        Showing::Waiting { .. } => vec![
            said,
            worded("island-cancel", CANCEL, &colors)
                .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.stay(cx)))
                .into_any_element(),
        ],
        Showing::Gone { checking: true, .. } => vec![said],
        Showing::Gone { share, .. } => vec![
            said,
            disconnect(share.clone(), colors.text, &colors, cx),
            worded("island-reconnect", RECONNECT, &colors)
                .text_color(colors.accept)
                .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.reconnect(cx)))
                .into_any_element(),
        ],
        Showing::Copying { share, .. } => vec![
            said,
            cancel(&colors, cx),
            disconnect(share.clone(), colors.danger, &colors, cx),
        ],
    };
    Some(floating(shown, None, &colors).into_any_element())
}

fn said((name, words): (String, SharedString), colors: &Colors) -> AnyElement {
    label(colors)
        .child(
            div()
                .text_color(colors.text)
                .font_weight(text::STRONG_WEIGHT)
                .child(name),
        )
        .child(words)
        .into_any_element()
}

fn cancel(colors: &Colors, cx: &Context<NetworkPart>) -> AnyElement {
    worded("island-cancel", CANCEL, colors)
        .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.cancel(cx)))
        .into_any_element()
}

fn disconnect(share: Share, tint: Rgba, colors: &Colors, cx: &Context<NetworkPart>) -> AnyElement {
    worded("island-disconnect", DISCONNECT, colors)
        .text_color(tint)
        .on_click(cx.listener(move |part, _: &ClickEvent, _, cx| {
            part.disconnect(share.clone(), true, cx);
        }))
        .into_any_element()
}

fn login(
    card: &Card,
    said: AnyElement,
    colors: &Colors,
    (window, cx): (&Window, &Context<NetworkPart>),
) -> AnyElement {
    let name = card
        .asked
        .picks_name
        .then(|| field(&card.name, "login-name", colors, (window, cx)));
    let fields = div()
        .flex()
        .gap(size::GAP)
        .px(size::ISLAND_LIST_INSET)
        .pb(size::GAP)
        .children(name)
        .child(field(
            &card.password,
            "login-password",
            colors,
            (window, cx),
        ));
    let above = div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .h(size::ISLAND_LIST_LINE)
                .px(size::ISLAND_LIST_INSET)
                .child(said),
        )
        .child(fields)
        .into_any_element();
    let remember = card.asked.can_remember.then(|| {
        square("login-remember", colors)
            .w_auto()
            .ml(-size::TICK_GAP)
            .px(size::TICK_GAP)
            .gap(size::TICK_GAP)
            .child(tick_box(card.remember, colors))
            .child(REMEMBER)
            .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.toggle_remember(cx)))
            .into_any_element()
    });
    let connect = worded("island-connect", CONNECT, colors)
        .text_color(colors.accept)
        .on_click(cx.listener(|part, _: &ClickEvent, _, cx| part.give_login(cx)))
        .into_any_element();
    let buttons = remember
        .into_iter()
        .chain([
            div().flex_1().into_any_element(),
            cancel(colors, cx),
            connect,
        ])
        .collect();
    floating(buttons, Some(above), colors).into_any_element()
}

fn field(
    typed: &Entity<TextField>,
    selector: &'static str,
    colors: &Colors,
    (window, cx): (&Window, &Context<NetworkPart>),
) -> Div {
    let focused = typed.read(cx).focus_handle(cx).is_focused(window);
    div()
        .debug_selector(move || selector.to_owned())
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .h(size::ICON_BUTTON)
        .px(size::PATH_FIELD_PAD)
        .rounded(radius::ROW)
        .bg(colors.window)
        .border(size::RING)
        .border_color(transparent_black())
        .when(focused, |field| field.border_color(colors.accept))
        .text_color(colors.text)
        .child(typed.clone())
}
