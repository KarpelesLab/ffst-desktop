//! A channel's page (its videos and its playlists; see `playlists.rs` for
//! those), and what the user follows: channels, and the playlists of their
//! watchlist.

use stipple::prelude::*;

use super::{
    PAD, avatar, caption, centered, failure, follow_button, link, loading, my_channels, videos,
};
use crate::api::playlists::Followed;
use crate::api::{BANNER_ASPECT, Channel, InPlaylist};
use crate::app::{ChannelPage, ChannelTab, FollowingPage, FollowingTab, Loadable, State};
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
    // Its owner also has all of its media, and its settings. The page may
    // have been left on one of those by who isn't its owner (any more).
    let owner = state.owns(&channel.id);
    let mut head = vec![
        avatar(state, cx, channel, 64.0),
        column(names).gap(4.0).grow(1.0).shrink(1.0),
    ];
    if owner {
        let to = channel.clone();
        let upload = Button::new("Upload").variant(Variant::Secondary).view(cx);
        head.push(upload.on_tap(cx, move |s: &mut State| s.open_upload_to(&to)));
    }
    head.push(follow_button(cx, channel));
    let head = row(head)
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .padding(Insets::new(theme.spacing.md, PAD, 0.0, PAD));
    let shown: &[(ChannelTab, &str)] = if owner {
        &[
            (ChannelTab::Videos, "Public videos"),
            (ChannelTab::All, "All videos"),
            (ChannelTab::Playlists, "Playlists"),
            (ChannelTab::Settings, "Settings"),
        ]
    } else {
        &[
            (ChannelTab::Videos, "Videos"),
            (ChannelTab::Playlists, "Playlists"),
        ]
    };
    let selected = shown.iter().position(|(tab, _)| *tab == page.tab);
    let tab = shown[selected.unwrap_or(0)].0;
    let labels: Vec<&str> = shown.iter().map(|(_, label)| *label).collect();
    let choices: Vec<ChannelTab> = shown.iter().map(|(tab, _)| *tab).collect();
    let mut bar = vec![tabs(
        cx,
        &labels,
        selected.unwrap_or(0),
        move |s: &mut State, i| s.set_owner_tab(page_id, choices[i]),
    )];
    bar.push(spacer());
    match tab {
        ChannelTab::Videos => bar.push(videos::sort_tabs(cx, page_id, page.sort)),
        ChannelTab::All => {
            let all = &page.owner.all;
            if all.page > 0 {
                bar.push(caption(cx, format::plural(all.total, "video", "videos")));
            }
            let filters = InPlaylist::ALL.map(InPlaylist::label);
            let chosen = InPlaylist::ALL
                .iter()
                .position(|f| *f == page.owner.filter)
                .unwrap_or(0);
            bar.push(tabs(cx, &filters, chosen, move |s: &mut State, i| {
                s.set_playlist_filter(page_id, InPlaylist::ALL[i])
            }));
        }
        ChannelTab::Playlists | ChannelTab::Settings => {}
    }
    let bar = row(bar)
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.sm, PAD));

    let body = match tab {
        ChannelTab::Videos => videos::grid(state, cx, page_id, &page.videos, false),
        ChannelTab::Playlists => match &page.playlists {
            None | Some(Loadable::Loading) => loading(cx),
            Some(Loadable::Failed(error)) => centered(paragraph(cx, error.as_str())),
            Some(Loadable::Ready(list)) => super::playlists::list(state, cx, channel, list),
        },
        ChannelTab::All => my_channels::all_videos(state, cx, page_id, page),
        ChannelTab::Settings => my_channels::settings(state, cx, page_id, page, channel),
    };
    let mut parts = vec![head, bar, body];
    parts.splice(0..0, banner(state, cx, channel));
    column(parts).grow(1.0)
}

/// The most of the window's height a banner takes.
const BANNER_HEIGHT: f64 = 180.0;

/// A channel's banner across the top of its page, for one that has one:
/// in its own shape (three to one) where the window is narrow enough,
/// else a strip out of its middle.
fn banner(state: &State, cx: &Cx<State>, channel: &Channel) -> Option<Element> {
    let url = channel.banner.as_deref()?;
    let width = cx.window_size().width;
    let height = (width * BANNER_ASPECT).round().min(BANNER_HEIGHT);
    let strip = match state.images.get(url) {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        // The room is kept while it arrives, so the page doesn't jump.
        None => Element::boxed(BoxStyle::filled(cx.theme().palette.surface)),
    };
    Some(
        strip
            .width(width)
            .height(height)
            .clip()
            .a11y_label("The channel's banner"),
    )
}

pub fn following(state: &State, cx: &mut Cx<State>, page_id: u64, page: &FollowingPage) -> Element {
    let theme = *cx.theme();
    let labels = FollowingTab::ALL.map(FollowingTab::label);
    let chosen = FollowingTab::ALL.iter().position(|tab| *tab == page.tab);
    let head = row(vec![
        heading(cx, "Following"),
        spacer(),
        tabs(cx, &labels, chosen.unwrap_or(0), move |s: &mut State, i| {
            s.set_following_tab(page_id, FollowingTab::ALL[i])
        }),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.md, PAD));
    // Each list by itself: one that failed doesn't hide the other.
    let rows: Vec<Element> = match page.tab {
        FollowingTab::Watchlist => match &page.playlists {
            Loadable::Loading => return column(vec![head, loading(cx)]).grow(1.0),
            Loadable::Failed(error) => {
                return column(vec![head, failure(cx, error, page_id)]).grow(1.0);
            }
            Loadable::Ready(playlists) if playlists.is_empty() => {
                let none = label(cx, "You don't have any playlists in your watchlist yet.");
                return column(vec![head, centered(none)]).grow(1.0);
            }
            Loadable::Ready(playlists) => playlists
                .iter()
                .map(|entry| followed_playlist(state, cx, page_id, entry))
                .collect(),
        },
        FollowingTab::Channels => match &page.channels {
            Loadable::Loading => return column(vec![head, loading(cx)]).grow(1.0),
            Loadable::Failed(error) => {
                return column(vec![head, failure(cx, error, page_id)]).grow(1.0);
            }
            Loadable::Ready(channels) if channels.is_empty() => {
                let none = label(cx, "You don't follow any channel yet.");
                return column(vec![head, centered(none)]).grow(1.0);
            }
            Loadable::Ready(channels) => channels
                .iter()
                .map(|channel| followed_channel(state, cx, channel))
                .collect(),
        },
    };
    column(vec![
        head,
        scroll(cx).children(vec![column(rows).padding(Insets::symmetric(PAD, 0.0))]),
    ])
    .grow(1.0)
}

/// A channel the user follows: it opens the channel, and beside it the
/// way to stop following it.
fn followed_channel(state: &State, cx: &mut Cx<State>, channel: &Channel) -> Element {
    let theme = *cx.theme();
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
}

/// A playlist of the user's watchlist: it opens the playlist, and beside
/// it the way out of the watchlist (or back in).
fn followed_playlist(state: &State, cx: &mut Cx<State>, page_id: u64, entry: &Followed) -> Element {
    let theme = *cx.theme();
    let playlist = &entry.playlist;
    let cover = playlist.cover.as_deref();
    let cover = match cover.and_then(|url| state.images.get(url)) {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        None => Element::boxed(BoxStyle::filled(theme.palette.surface)),
    };
    let about = format!(
        "{} · {}",
        entry.channel_name,
        format::plural(playlist.items, "video", "videos")
    );
    let what = row(vec![
        cover.width(36.0).height(54.0).radius(4.0).clip(),
        column(vec![
            label(cx, playlist.name.clone())
                .bold()
                .ellipsis(Ellipsis::End),
            caption(cx, about).ellipsis(Ellipsis::End),
        ])
        .gap(2.0)
        .shrink(1.0),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .grow(1.0)
    .shrink(1.0);
    let (open, channel_name) = (playlist.clone(), entry.channel_name.clone());
    let what = link(what, format!("Playlist {}", playlist.name))
        .on_tap(cx, move |s: &mut State| {
            s.open_playlist(open.clone(), channel_name.clone())
        });
    let (text, name) = match playlist.followed {
        true => (
            "Remove from watchlist",
            format!("Remove {} from watchlist", playlist.name),
        ),
        false => (
            "Add to watchlist",
            format!("Add {} to watchlist", playlist.name),
        ),
    };
    let id = playlist.id.clone();
    let toggle = Button::new(text)
        .variant(Variant::Secondary)
        .view(cx)
        .a11y_label(name)
        .on_tap(cx, move |s: &mut State| s.toggle_watchlist(page_id, &id));
    row(vec![what, toggle])
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .padding(Insets::symmetric(0.0, theme.spacing.sm))
}
