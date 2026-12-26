//! A channel's page (its videos and its playlists), a playlist's, and the
//! list of channels the user follows.

use stipple::prelude::*;

use super::{PAD, avatar, caption, centered, failure, follow_button, link, loading, videos};
use crate::api::{Channel, Playlist};
use crate::app::{ChannelPage, ChannelTab, FollowingPage, Loadable, PlaylistPage, State};
use crate::format;

pub fn view(state: &State, cx: &mut Cx<State>, page_id: u64, page: &ChannelPage) -> Element {
    let channel = match &page.channel {
        Loadable::Loading => return loading(cx),
        Loadable::Failed(error) => return failure(cx, error, page_id),
        Loadable::Ready(channel) => channel,
    };
    let theme = *cx.theme();

    let mut names = vec![
        heading(cx, channel.name.clone()).ellipsis(Ellipsis::End),
        caption(
            cx,
            format!(
                "@{} · {}",
                channel.key,
                format::plural(channel.followers, "follower", "followers")
            ),
        ),
    ];
    if !channel.description.trim().is_empty() {
        names.push(
            paragraph(cx, channel.description.trim())
                .max_lines(2)
                .ellipsis(Ellipsis::End),
        );
    }
    let head = row(vec![
        avatar(state, cx, channel, 64.0),
        column(names).gap(4.0).grow(1.0).shrink(1.0),
        follow_button(cx, channel),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .padding(Insets::new(theme.spacing.md, PAD, 0.0, PAD));

    let selected = usize::from(page.tab == ChannelTab::Playlists);
    let mut bar = vec![tabs(
        cx,
        &["Videos", "Playlists"],
        selected,
        move |s: &mut State, i| {
            let tab = if i == 0 {
                ChannelTab::Videos
            } else {
                ChannelTab::Playlists
            };
            s.set_channel_tab(page_id, tab)
        },
    )];
    bar.push(spacer());
    if page.tab == ChannelTab::Videos {
        bar.push(videos::sort_tabs(cx, page_id, page.sort));
    }
    let bar = row(bar)
        .align(Align::Start, Align::Center)
        .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.sm, PAD));

    let body = match page.tab {
        ChannelTab::Videos => videos::grid(state, cx, page_id, &page.videos, false),
        ChannelTab::Playlists => match &page.playlists {
            None | Some(Loadable::Loading) => loading(cx),
            Some(Loadable::Failed(error)) => centered(paragraph(cx, error.as_str())),
            Some(Loadable::Ready(list)) if list.is_empty() => centered(label(cx, "No playlists.")),
            Some(Loadable::Ready(list)) => playlists(state, cx, channel, list),
        },
    };
    column(vec![head, bar, body]).grow(1.0)
}

/// A channel's playlists, one to a row.
fn playlists(state: &State, cx: &mut Cx<State>, channel: &Channel, list: &[Playlist]) -> Element {
    let theme = *cx.theme();
    let rows = list
        .iter()
        .map(|playlist| {
            let cover = match playlist
                .cover
                .as_deref()
                .and_then(|url| state.images.get(url))
            {
                Some(picture) => image(&picture).fit(ImageFit::Cover),
                None => Element::boxed(BoxStyle::filled(theme.palette.surface)),
            };
            let (open, name) = (playlist.clone(), channel.name.clone());
            let item = row(vec![
                cover.width(48.0).height(72.0).radius(6.0).clip(),
                column(vec![
                    label(cx, playlist.name.clone()).bold(),
                    caption(cx, format::plural(playlist.items, "video", "videos")),
                ])
                .gap(4.0),
            ])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center)
            .padding(Insets::symmetric(0.0, theme.spacing.sm));
            link(item, playlist.name.clone()).on_tap(cx, move |s: &mut State| {
                s.open_playlist(open.clone(), name.clone())
            })
        })
        .collect();
    scroll(cx).children(vec![column(rows).padding(Insets::symmetric(PAD, 0.0))])
}

pub fn playlist(state: &State, cx: &mut Cx<State>, page_id: u64, page: &PlaylistPage) -> Element {
    let theme = *cx.theme();
    // Opened from its address, it is its key until the platform names it.
    let (name, about) = if page.described {
        (
            page.playlist.name.clone(),
            format!(
                "Playlist · {} · {}",
                page.channel_name,
                format::plural(page.playlist.items, "video", "videos")
            ),
        )
    } else {
        (
            page.playlist.key.clone(),
            format!("Playlist · {}", page.channel_name),
        )
    };
    let head = column(vec![
        heading(cx, name).ellipsis(Ellipsis::End),
        caption(cx, about),
    ])
    .gap(4.0)
    .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.md, PAD));
    column(vec![
        head,
        videos::grid(state, cx, page_id, &page.videos, true),
    ])
    .grow(1.0)
}

pub fn following(state: &State, cx: &mut Cx<State>, page_id: u64, page: &FollowingPage) -> Element {
    let theme = *cx.theme();
    let channels = match &page.channels {
        Loadable::Loading => return loading(cx),
        Loadable::Failed(error) => return failure(cx, error, page_id),
        Loadable::Ready(channels) => channels,
    };
    let head =
        heading(cx, "Following").padding(Insets::new(theme.spacing.md, PAD, theme.spacing.md, PAD));
    if channels.is_empty() {
        let none = label(cx, "You don't follow any channel yet.");
        return column(vec![head, centered(none)]).grow(1.0);
    }
    let rows = channels
        .iter()
        .map(|channel| {
            let key = channel.key.clone();
            let who = row(vec![
                avatar(state, cx, channel, 44.0),
                column(vec![
                    label(cx, channel.name.clone()).bold(),
                    caption(
                        cx,
                        format::plural(channel.followers, "follower", "followers"),
                    ),
                ])
                .gap(2.0),
            ])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center)
            .grow(1.0);
            let who = link(who, format!("Channel {}", channel.name))
                .on_tap(cx, move |s: &mut State| s.open_channel(key.clone()));
            row(vec![who, follow_button(cx, channel)])
                .gap(theme.spacing.md)
                .align(Align::Start, Align::Center)
                .padding(Insets::symmetric(0.0, theme.spacing.sm))
        })
        .collect();
    column(vec![
        head,
        scroll(cx).children(vec![column(rows).padding(Insets::symmetric(PAD, 0.0))]),
    ])
    .grow(1.0)
}
