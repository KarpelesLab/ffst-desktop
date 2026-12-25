//! Videos as a grid of cards: the home feed, search results, a channel's
//! videos, a playlist. Only the rows in view are built, and the next page is
//! asked for as the grid nears its end.

use stipple::prelude::*;

use super::{PAD, caption, centered, failure, link, loading};
use crate::api::{Media, Sort, THUMBNAIL_ASPECT};
use crate::app::{FeedPage, State, Videos};
use crate::format;

/// Between cards, across and down.
const GAP: f64 = 16.0;
/// Cards are at least this wide; a row takes as many as fit.
const MIN_CARD: f64 = 250.0;
/// Under a card's picture: its title (two lines) and a line about it.
const TEXT_HEIGHT: f64 = 70.0;
/// What the list keeps clear for its scroll bar.
const GUTTER: f64 = 14.0;

/// The home feed, or what a search found.
pub fn feed(state: &State, cx: &mut Cx<State>, page_id: u64, page: &FeedPage) -> Element {
    let theme = *cx.theme();
    let title = if page.feed.search.is_empty() {
        "Videos".to_string()
    } else {
        format!("Results for “{}”", page.feed.search)
    };
    let mut bar = vec![heading(cx, title).ellipsis(Ellipsis::End).shrink(1.0)];
    if page.videos.page > 0 {
        bar.push(caption(
            cx,
            format::plural(page.videos.total, "video", "videos"),
        ));
    }
    bar.push(spacer());
    bar.push(sort_tabs(cx, page_id, page.feed.sort));
    let bar = row(bar)
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.sm, PAD));
    column(vec![bar, grid(state, cx, page_id, &page.videos, true)]).grow(1.0)
}

/// The control that picks a list's order.
pub fn sort_tabs(cx: &mut Cx<State>, page_id: u64, sort: Sort) -> Element {
    let labels = Sort::ALL.map(Sort::label);
    let selected = Sort::ALL.iter().position(|s| *s == sort).unwrap_or(0);
    tabs(cx, &labels, selected, move |s: &mut State, i| {
        s.set_sort(page_id, Sort::ALL[i])
    })
}

/// How the cards share the window's width.
struct Layout {
    columns: usize,
    card_width: f64,
    /// A card's picture.
    picture_height: f64,
    row_height: f64,
}

impl Layout {
    fn for_width(window: f64) -> Self {
        let room = (window - 2.0 * PAD - GUTTER).max(MIN_CARD);
        let columns = (((room + GAP) / (MIN_CARD + GAP)).floor() as usize).clamp(1, 8);
        let card_width = ((room - GAP * (columns - 1) as f64) / columns as f64).floor();
        let picture_height = (card_width * THUMBNAIL_ASPECT).round();
        Layout {
            columns,
            card_width,
            picture_height,
            row_height: picture_height + TEXT_HEIGHT + GAP,
        }
    }
}

/// Where the middle of the `index`th card's picture is, from the grid's top
/// left corner, in a window `window` wide.
#[cfg(test)]
pub fn card_center(window: f64, index: usize) -> Point {
    let layout = Layout::for_width(window);
    let (column, row) = (index % layout.columns, index / layout.columns);
    Point::new(
        PAD + column as f64 * (layout.card_width + GAP) + layout.card_width / 2.0,
        row as f64 * layout.row_height + layout.picture_height / 2.0,
    )
}

/// A page's videos. `with_channel` names each video's channel on its card
/// (a channel's own page doesn't).
pub fn grid(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    videos: &Videos,
    with_channel: bool,
) -> Element {
    if videos.items.is_empty() {
        return match &videos.error {
            Some(error) => failure(cx, error, page_id),
            None if videos.loading || videos.page == 0 => loading(cx),
            None => centered(label(cx, "No videos.")),
        };
    }
    let theme = *cx.theme();
    let layout = Layout::for_width(cx.window_size().width);
    let rows = videos.items.len().div_ceil(layout.columns);
    // A last row for what is happening at the end: loading, or a failure.
    let footer = videos.loading || videos.error.is_some();
    let spec = VirtualList::fixed(rows + usize::from(footer), layout.row_height)
        .plain(true)
        .scroll_key(("videos", page_id))
        .on_end_reached(2.0 * layout.row_height, move |s: &mut State| {
            s.load_videos(page_id)
        });
    virtual_list(cx, &videos.list, State::video_list, spec, |cx, info| {
        if info.index >= rows {
            let end = match &videos.error {
                Some(error) => {
                    let retry = Button::new("Try again")
                        .variant(Variant::Secondary)
                        .view(cx);
                    row(vec![
                        label(cx, error.as_str()),
                        retry.on_tap(cx, move |s: &mut State| s.retry(page_id)),
                    ])
                    .gap(theme.spacing.md)
                    .align(Align::Center, Align::Center)
                }
                None => row(vec![spinner(cx)]).align(Align::Center, Align::Start),
            };
            return end.padding(Insets::uniform(PAD));
        }
        let first = info.index * layout.columns;
        let cards = videos.items[first..]
            .iter()
            .take(layout.columns)
            .map(|media| card(state, cx, media, &layout, with_channel))
            .collect();
        row(cards)
            .gap(GAP)
            .align(Align::Start, Align::Start)
            .padding(Insets::symmetric(PAD, 0.0))
    })
}

/// One video: its picture with its length over a corner, its title, and a
/// line about it. A tap opens its page.
fn card(
    state: &State,
    cx: &mut Cx<State>,
    media: &Media,
    layout: &Layout,
    with_channel: bool,
) -> Element {
    let theme = *cx.theme();
    let p = theme.palette;
    let (width, height) = (layout.card_width, layout.picture_height);

    let picture = match media
        .thumbnail
        .as_deref()
        .and_then(|url| state.images.get(url))
    {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        None => Element::boxed(BoxStyle::filled(p.surface)),
    };
    let length = row(vec![Element::text(
        format::duration(media.duration),
        theme.typography.caption,
        Color::WHITE,
    )])
    .padding(Insets::symmetric(6.0, 2.0))
    .fill(Color::rgba(0, 0, 0, 200))
    .radius(4.0);
    let thumbnail = Element::layers(vec![
        picture.width(width).height(height),
        column(vec![length])
            .align(Align::End, Align::End)
            .padding(Insets::uniform(6.0)),
    ])
    .width(width)
    .height(height)
    .radius(10.0)
    .clip();

    let title = Element::text(media.name.clone(), theme.typography.body, p.text)
        .bold()
        .wrap()
        .max_lines(2)
        .ellipsis(Ellipsis::End);
    let mut about = Vec::new();
    if with_channel && let Some(channel) = &media.channel {
        about.push(channel.name.clone());
    }
    about.push(format::plural(media.views, "view", "views"));
    let when = format::ago(format::now(), media.published);
    if !when.is_empty() {
        about.push(when);
    }
    let about = caption(cx, about.join(" · ")).ellipsis(Ellipsis::End);

    let open = media.clone();
    let card = column(vec![thumbnail, title, about]).gap(6.0).width(width);
    link(card, media.name.clone()).on_tap(cx, move |s: &mut State| s.open_media(open.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_width_and_never_shrink_below_their_minimum() {
        for window in [320.0, 640.0, 1000.0, 1280.0, 1920.0, 3840.0] {
            let layout = Layout::for_width(window);
            let used = layout.columns as f64 * layout.card_width
                + (layout.columns - 1) as f64 * GAP
                + 2.0 * PAD
                + GUTTER;
            assert!(layout.columns >= 1);
            if window >= MIN_CARD + 2.0 * PAD + GUTTER {
                assert!(
                    layout.card_width >= MIN_CARD,
                    "{window}: {}",
                    layout.card_width
                );
                assert!(used <= window, "{window}: {used}");
                assert!(window - used < layout.columns as f64 + 1.0 || layout.columns == 8);
            }
        }
        assert_eq!(Layout::for_width(1280.0).columns, 4);
    }
}
