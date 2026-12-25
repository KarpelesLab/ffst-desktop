//! A media's page: its picture where the player goes, what it is, whose it
//! is, and its comments.

use stipple::prelude::*;

use super::{PAD, avatar, caption, failure, follow_button, loading};
use crate::api::{Comment, Media};
use crate::app::{Loadable, MediaPage, State};
use crate::format;

/// The page's column is no wider than this.
const MAX_WIDTH: f64 = 1080.0;

pub fn view(state: &State, cx: &mut Cx<State>, page_id: u64, page: &MediaPage) -> Element {
    let media = match &page.media {
        Loadable::Loading => return loading(cx),
        Loadable::Failed(error) => return failure(cx, error, page_id),
        Loadable::Ready(media) => media,
    };
    let theme = *cx.theme();
    let window = cx.window_size();
    let width = (window.width - 2.0 * PAD - 14.0).clamp(280.0, MAX_WIDTH);

    let mut parts = vec![
        stage(state, cx, media, width, window.height),
        heading(cx, media.name.clone()).wrap().selectable(),
        about(cx, media),
        people(state, cx, page_id, media),
    ];
    if !media.description.trim().is_empty() {
        parts.push(panel(cx).children(vec![paragraph(cx, media.description.trim()).selectable()]));
    }
    parts.push(divider(cx));
    parts.extend(comments(cx, page_id, page, media));

    let content = column(parts).gap(theme.spacing.md).width(width);
    scroll(cx).children(vec![
        column(vec![content])
            .align(Align::Start, Align::Center)
            .padding(Insets::uniform(PAD)),
    ])
}

/// Where the video plays: for now its picture, and the way to watch it.
fn stage(state: &State, cx: &mut Cx<State>, media: &Media, width: f64, window: f64) -> Element {
    let theme = *cx.theme();
    // As large as fits with the title still in view under it.
    let height = (width * 9.0 / 16.0)
        .min((window - 220.0).max(180.0))
        .round();
    // The card's picture stands in while the larger one loads.
    let picture = [&media.poster, &media.thumbnail]
        .into_iter()
        .flatten()
        .find_map(|url| state.images.get(url));
    let mut layers = vec![Element::boxed(BoxStyle::filled(Color::BLACK))];
    if let Some(picture) = picture {
        layers.push(image(&picture).fit(ImageFit::Contain).opacity(0.55));
    }
    let url = media.web_url();
    let watch = button(cx, "Watch on ff.st").on_tap(cx, move |s: &mut State| {
        s.open_in_browser(&url);
    });
    let note = Element::text(
        format!(
            "{} · playing in the app is on its way",
            format::duration(media.duration)
        ),
        theme.typography.caption,
        Color::WHITE,
    );
    layers.push(
        column(vec![watch, note])
            .gap(theme.spacing.sm)
            .align(Align::Center, Align::Center),
    );
    Element::layers(layers)
        .width(width)
        .height(height)
        .radius(12.0)
        .clip()
}

fn about(cx: &Cx<State>, media: &Media) -> Element {
    let mut about = vec![format::plural(media.views, "view", "views")];
    let when = format::ago(format::now(), media.published);
    if !when.is_empty() {
        about.push(when);
    }
    caption(cx, about.join(" · "))
}

/// The channel (a tap opens it) and what the user can do: follow it, like
/// the video, open it on the site.
fn people(state: &State, cx: &mut Cx<State>, page_id: u64, media: &Media) -> Element {
    let theme = *cx.theme();
    let mut items = Vec::new();
    if let Some(channel) = &media.channel {
        let key = channel.key.clone();
        let who = row(vec![
            avatar(state, cx, channel, 40.0),
            column(vec![
                label(cx, channel.name.clone()).bold(),
                caption(
                    cx,
                    format::plural(channel.followers, "follower", "followers"),
                ),
            ])
            .gap(2.0),
        ])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .role(Role::Button)
        .a11y_label(format!("Channel {}", channel.name))
        .cursor(CursorIcon::Pointer)
        .on_tap(cx, move |s: &mut State| s.open_channel(key.clone()));
        items.push(who);
        items.push(follow_button(cx, channel));
    }
    items.push(spacer());
    let (text, variant) = if media.liked {
        ("Liked", Variant::Primary)
    } else {
        ("Like", Variant::Secondary)
    };
    let like = Button::new(format!("{text} · {}", format::count(media.likes)))
        .variant(variant)
        .view(cx)
        .a11y_label(text);
    items.push(like.on_tap(cx, move |s: &mut State| s.toggle_like(page_id)));
    row(items)
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
}

fn comments(cx: &mut Cx<State>, page_id: u64, page: &MediaPage, media: &Media) -> Vec<Element> {
    let theme = *cx.theme();
    let mut parts = vec![
        Element::text(
            format::plural(media.comments, "comment", "comments"),
            theme.typography.title,
            theme.palette.text,
        )
        .bold(),
    ];
    let field = text_field(cx, &page.draft, move |s: &mut State| s.comment_draft())
        .placeholder("Add a comment")
        .on_submit(cx, move |s: &mut State| s.post_comment(page_id))
        .grow(1.0);
    let post = Button::new(if page.posting { "Posting…" } else { "Post" }).view(cx);
    let post = if page.posting || page.draft.is_empty() {
        post.disabled(true).opacity(0.5)
    } else {
        post.on_tap(cx, move |s: &mut State| s.post_comment(page_id))
    };
    parts.push(
        row(vec![field, post])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
    );
    match &page.comments {
        Loadable::Loading => parts.push(row(vec![spinner(cx)])),
        Loadable::Failed(error) => parts.push(caption(cx, error.clone())),
        Loadable::Ready(list) => parts.extend(list.iter().map(|c| comment(cx, c))),
    }
    parts
}

fn comment(cx: &Cx<State>, comment: &Comment) -> Element {
    let author = if comment.author.is_empty() {
        "Someone"
    } else {
        comment.author.as_str()
    };
    let mut head = vec![label(cx, author).bold()];
    let when = format::ago(format::now(), comment.date);
    if !when.is_empty() {
        head.push(caption(cx, when));
    }
    if comment.likes > 0 {
        head.push(caption(cx, format::plural(comment.likes, "like", "likes")));
    }
    column(vec![
        row(head).gap(8.0).align(Align::Start, Align::Center),
        paragraph(cx, comment.message.clone()).selectable(),
    ])
    .gap(4.0)
}
