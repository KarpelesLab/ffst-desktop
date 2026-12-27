//! The window: a bar across the top (back, home, search, the account) and
//! under it the page on top of the navigation stack.

mod channel;
mod manage;
mod media;
mod my_channels;
mod playlists;
mod preferences;
mod stage;
#[cfg(test)]
mod tests;
mod upload;
mod videos;

pub use stage::Icons;

use stipple::prelude::*;

use crate::api::Channel;
use crate::app::{Account, PageKind, SEARCH_FIELD, SignIn, State};
use crate::auth::Kept;

/// The margin around a page's content.
const PAD: f64 = 20.0;

pub fn view(state: &State, cx: &mut Cx<State>) -> Element {
    state.images.begin_build();
    cx.set_window_title(state.title());
    // The system's media controls say what the window shows playing.
    state.publish();
    let page = state.top();
    // The whole screen is the video's when it is asked for.
    if let PageKind::Media(p) = &page.kind
        && p.player().is_some()
        && state.fullscreen
    {
        return stage::stage(state, cx, page.id, p, p.media.ready(), None);
    }
    let body = match &page.kind {
        PageKind::Feed(p) => videos::feed(state, cx, page.id, p),
        PageKind::Channel(p) => channel::view(state, cx, page.id, p),
        PageKind::Playlist(p) => playlists::page(state, cx, page.id, p),
        PageKind::Following(p) => channel::following(state, cx, page.id, p),
        PageKind::Mine(p) => my_channels::view(state, cx, page.id, p),
        PageKind::Media(p) => media::view(state, cx, page.id, p),
        PageKind::Preferences(p) => preferences::view(cx, page.id, p),
        PageKind::Manage(p) => manage::view(state, cx, page.id, p),
        PageKind::Upload => upload::view(state, cx, page.id),
    };
    toasts(cx, &state.toasts, |s| &mut s.toasts);
    playlists::dialogs(state, cx);
    if let Account::SigningIn(sign_in) = &state.account {
        sign_in_dialog(cx, sign_in);
    }
    column(vec![top_bar(state, cx), divider(cx), body]).grow(1.0)
}

fn top_bar(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    let back = Button::new("Back").variant(Variant::Ghost).view(cx);
    let back = if state.can_go_back() {
        back.on_tap(cx, State::back)
    } else {
        back.disabled(true).opacity(0.4)
    };
    let brand = row(vec![
        svg(&state.logo).width(33.0).height(24.0),
        Element::text("FF.ST", theme.typography.title, theme.palette.text).bold(),
    ])
    .gap(theme.spacing.sm)
    .align(Align::Start, Align::Center)
    .padding(Insets::symmetric(theme.spacing.sm, 0.0));
    let brand = link(brand, "Home").on_tap(cx, State::home);
    let search = text_field(cx, &state.search, |s| &mut s.search)
        .placeholder("Search videos")
        .on_submit(cx, State::submit_search)
        .key(SEARCH_FIELD)
        .width(380.0)
        .shrink(1.0);

    let mut items = vec![back, brand, spacer(), search, spacer()];
    match &state.account {
        Account::Restoring => {}
        Account::SignedOut | Account::SigningIn(_) => {
            items.push(button(cx, "Sign in").on_tap(cx, State::sign_in));
        }
        Account::SignedIn { user, kept } => {
            let following = Button::new("Following").variant(Variant::Ghost).view(cx);
            items.push(following.on_tap(cx, State::open_following));
            let name = user.as_ref().map_or("Signed in", |u| u.name.as_str());
            let name = label(cx, name).ellipsis(Ellipsis::End).max_width(180.0);
            items.push(match kept {
                Kept::Stored => name,
                // Say why the next run will ask again.
                Kept::SessionOnly => column(vec![
                    name,
                    Element::text(
                        "until you quit (no keyring)",
                        theme.typography.caption,
                        theme.palette.text_muted,
                    ),
                ]),
            });
            let out = Button::new("Sign out").variant(Variant::Secondary).view(cx);
            items.push(out.on_tap(cx, State::sign_out));
        }
    }
    row(items)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .padding(Insets::symmetric(PAD, theme.spacing.sm))
}

fn sign_in_dialog(cx: &mut Cx<State>, sign_in: &SignIn) {
    let theme = *cx.theme();
    let busy = |cx: &mut Cx<State>, what: &str| {
        row(vec![spinner(cx), label(cx, what)])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center)
    };
    let mut body = Vec::new();
    let cancel = Button::new("Cancel").variant(Variant::Secondary).view(cx);
    let mut actions = vec![cancel.on_tap(cx, State::cancel_sign_in)];
    match (&sign_in.error, &sign_in.pending) {
        (Some(error), _) => {
            body.push(paragraph(cx, error.as_str()));
            actions.push(button(cx, "Try again").on_tap(cx, |s: &mut State| {
                s.cancel_sign_in();
                s.sign_in();
            }));
        }
        (None, None) => body.push(busy(cx, "Contacting ff.st…")),
        (None, Some(pending)) => {
            body.push(paragraph(
                cx,
                "Approve the sign-in on the page that opened in your browser. \
                 This window carries on by itself once you have.",
            ));
            if let Some(short) = &pending.short_url {
                body.push(
                    paragraph(cx, format!("To approve it on another device, open {short}"))
                        .selectable(),
                );
            }
            body.push(busy(cx, "Waiting for your approval…"));
            actions.push(button(cx, "Open the page again").on_tap(cx, State::reopen_sign_in));
        }
    }
    dialog(cx, "Sign in to FF.ST", State::cancel_sign_in)
        .children(vec![column(body).gap(theme.spacing.md)])
        .actions(actions)
        .width(420.0)
        .open(cx);
}

// ---- What the pages share ------------------------------------------------

/// `el` in the middle of the room a page has.
fn centered(el: Element) -> Element {
    column(vec![el])
        .align(Align::Center, Align::Center)
        .padding(Insets::uniform(PAD))
        .grow(1.0)
}

/// A page (or a list) still loading.
fn loading(cx: &mut Cx<State>) -> Element {
    centered(spinner(cx))
}

/// A page that couldn't load, with a way to try again.
fn failure(cx: &mut Cx<State>, message: &str, page_id: u64) -> Element {
    let theme = *cx.theme();
    let retry = Button::new("Try again")
        .variant(Variant::Secondary)
        .view(cx);
    centered(
        column(vec![
            paragraph(cx, message),
            retry.on_tap(cx, move |s: &mut State| s.retry(page_id)),
        ])
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .max_width(480.0),
    )
}

/// Make `el` something to click that isn't a button: a card, a channel's
/// name. It names itself to assistive technologies and dims a little under
/// the pointer.
fn link(el: Element, name: impl Into<String>) -> Element {
    el.role(Role::Button)
        .a11y_label(name)
        .cursor(CursorIcon::Pointer)
        .hovered(|el| el.opacity(0.82))
}

/// A line of small, quiet text.
fn caption(cx: &Cx<State>, text: impl Into<String>) -> Element {
    let theme = cx.theme();
    Element::text(
        text.into(),
        theme.typography.caption,
        theme.palette.text_muted,
    )
}

/// A channel's picture as a disc, or its initial on one while there's no
/// picture.
fn avatar(state: &State, cx: &Cx<State>, channel: &Channel, size: f64) -> Element {
    let theme = cx.theme();
    let picture = channel
        .icon
        .as_deref()
        .and_then(|url| state.images.get(url));
    let disc = match picture {
        Some(picture) => image(&picture)
            .fit(ImageFit::Cover)
            .width(size)
            .height(size),
        None => {
            let initial: String = channel
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            row(vec![
                Element::text(initial, size * 0.45, theme.palette.on_primary).bold(),
            ])
            .align(Align::Center, Align::Center)
            .fill(theme.palette.primary)
        }
    };
    disc.width(size).height(size).radius(size / 2.0).clip()
}

/// The button that follows a channel, or stops following it.
fn follow_button(cx: &mut Cx<State>, channel: &Channel) -> Element {
    let (text, variant) = if channel.followed {
        ("Following", Variant::Secondary)
    } else {
        ("Follow", Variant::Primary)
    };
    let id = channel.id.clone();
    Button::new(text)
        .variant(variant)
        .view(cx)
        .on_tap(cx, move |s: &mut State| s.toggle_follow(id.clone()))
}
