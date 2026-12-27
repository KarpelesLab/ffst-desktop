//! A channel's page (its videos and its playlists; see `playlists.rs` for
//! those), and the list of channels the user follows.

use stipple::prelude::*;

use super::{
    PAD, avatar, caption, centered, failure, follow_button, link, loading, my_channels, videos,
};
use crate::api::{BANNER_ASPECT, Channel, InPlaylist};
use crate::app::{ChannelPage, ChannelTab, FollowingPage, Loadable, State};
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
