//! Playlists: a channel's, a playlist's page with what its owner does on
//! it, the playlist beside a video played through it, and the dialogs of
//! all that.

use stipple::platform::{DragOffer, DropData};
use stipple::prelude::*;

use super::{PAD, caption, centered, failure, link, loading};
use crate::api::{Channel, Media, PROVIDERS, Playlist, PlaylistItem, Visibility};
use crate::app::{Loadable, MediaPage, PlaylistDialog, PlaylistPage, PlaylistUi, Queue, State};
use crate::format;

/// A row of a playlist's page.
const ROW: f64 = 76.0;
/// What a list keeps clear for its scroll bar.
const GUTTER: f64 = 14.0;
/// What an item dragged to another place carries: this, then its id.
const DRAGGED: &str = "playlist-item:";
/// How many videos of the playlist show under the one playing.
const QUEUE_ROWS: usize = 5;
/// How many of the titles a bulk rename changes are shown before it does.
const PREVIEW_ROWS: usize = 60;

/// A button that does `act`, or, not `enabled`, that does nothing and
/// looks it.
fn action(
    cx: &mut Cx<State>,
    text: impl Into<String>,
    variant: Variant,
    enabled: bool,
    act: impl FnMut(&mut State) + 'static,
) -> Element {
    let button = Button::new(text).variant(variant).view(cx);
    if enabled {
        button.on_tap(cx, act)
    } else {
        button.disabled(true).opacity(0.45)
    }
}

/// A media's picture, as small as a row wants it.
fn thumbnail(state: &State, cx: &Cx<State>, media: &Media, width: f64) -> Element {
    let picture = media
        .thumbnail
        .as_deref()
        .and_then(|url| state.images.get(url));
    let picture = match picture {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        None => Element::boxed(BoxStyle::filled(cx.theme().palette.surface)),
    };
    picture
        .width(width)
        .height((width * crate::api::THUMBNAIL_ASPECT).round())
        .radius(6.0)
        .clip()
}

/// What a line about a playlist says of it, to its owner.
fn about(playlist: &Playlist, owner: bool) -> String {
    let videos = format::plural(playlist.items, "video", "videos");
    match playlist.visibility {
        Some(visibility) if owner => format!("{} · {videos}", visibility.label()),
        _ => videos,
    }
}

// ---- A channel's playlists -------------------------------------------------

/// A channel's playlists, one to a row; over them, for its owner, the way
/// to make one.
pub fn list(state: &State, cx: &mut Cx<State>, channel: &Channel, list: &[Playlist]) -> Element {
    let theme = *cx.theme();
    let owner = state.owns(&channel.id);
    let mut parts = Vec::new();
    if owner {
        let new = channel.clone();
        let make =
            button(cx, "New playlist").on_tap(cx, move |s: &mut State| s.open_new_playlist(&new));
        parts.push(
            row(vec![
                caption(
                    cx,
                    format::plural(list.len() as u64, "playlist", "playlists"),
                ),
                spacer(),
                make,
            ])
            .align(Align::Start, Align::Center)
            .padding(Insets::new(0.0, PAD, theme.spacing.sm, PAD)),
        );
    }
    if list.is_empty() {
        parts.push(centered(label(cx, "No playlists.")));
        return column(parts).grow(1.0);
    }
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
                    caption(cx, about(playlist, owner)),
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
    parts.push(scroll(cx).children(vec![column(rows).padding(Insets::symmetric(PAD, 0.0))]));
    column(parts).grow(1.0)
}

// ---- A playlist's page -----------------------------------------------------

pub fn page(state: &State, cx: &mut Cx<State>, page_id: u64, page: &PlaylistPage) -> Element {
    let theme = *cx.theme();
    let owner = state.owns(&page.playlist.channel_id);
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
    let items = page.items.ready().map_or(&[][..], Vec::as_slice);

    let mut tools = vec![action(
        cx,
        "Play all",
        Variant::Primary,
        items.iter().any(PlaylistItem::playable),
        move |s: &mut State| s.play_playlist(page_id),
    )];
    // What it is about, elsewhere.
    for link in &page.playlist.links {
        let url = link.url.clone();
        let source = Button::new(format!("{}: {}", link.provider, link.title))
            .variant(Variant::Ghost)
            .view(cx);
        tools.push(source.on_tap(cx, move |s: &mut State| s.open_in_browser(&url)));
    }
    let mut head = vec![
        heading(cx, name).ellipsis(Ellipsis::End),
        caption(cx, about),
        row(tools)
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
    ];
    // Its owner's, once the platform said what there is to change.
    if owner && page.described {
        let labels = Visibility::ALL.map(Visibility::label);
        let visibility = select(cx, &labels, &page.visibility, |s: &mut State| {
            s.playlist_visibility_menu()
        })
        .on_change(cx, move |s: &mut State| {
            s.playlist_visibility_chosen(page_id)
        })
        .width(130.0)
        .a11y_label("Who sees it");
        let tool = |cx: &mut Cx<State>, text: &str, act: fn(&mut State, u64)| {
            action(cx, text, Variant::Secondary, true, move |s: &mut State| {
                act(s, page_id)
            })
        };
        head.push(
            row(vec![
                tool(cx, "Add videos", State::open_add_videos),
                tool(cx, "Upload to this playlist", State::upload_to_playlist),
                tool(cx, "Rename", State::open_rename_playlist),
                tool(cx, "Bulk rename videos", State::open_bulk_rename),
                tool(cx, "External links", State::open_playlist_links),
                spacer(),
                visibility,
            ])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
        );
    }
    let head = column(head).gap(theme.spacing.sm).padding(Insets::new(
        theme.spacing.md,
        PAD,
        theme.spacing.md,
        PAD,
    ));

    let body = match &page.items {
        Loadable::Loading => loading(cx),
        Loadable::Failed(error) => failure(cx, error, page_id),
        Loadable::Ready(items) if items.is_empty() => centered(label(cx, "No videos.")),
        Loadable::Ready(items) => {
            let spec = VirtualList::fixed(items.len(), ROW)
                .plain(true)
                .scroll_key(("playlist", page_id));
            virtual_list(cx, &page.list, State::playlist_list, spec, |cx, info| {
                item_row(state, cx, page_id, items, info.index, owner)
            })
        }
    };
    column(vec![head, body]).grow(1.0)
}

/// One video of a playlist: its place, its picture, what it is. A tap
/// plays the playlist from it. Its owner moves it (with the buttons, or
/// dragged onto the place it should take) and takes it out.
fn item_row(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    items: &[PlaylistItem],
    at: usize,
    owner: bool,
) -> Element {
    let theme = *cx.theme();
    let item = &items[at];
    let media = &item.media;
    let mut about = vec![format::duration(media.duration)];
    if let Some(channel) = &media.channel {
        about.push(channel.name.clone());
    }
    about.push(format::plural(media.views, "view", "views"));
    let what = if item.playable() {
        column(vec![
            label(cx, item.name()).bold().ellipsis(Ellipsis::End),
            caption(cx, about.join(" · ")).ellipsis(Ellipsis::End),
        ])
    } else {
        column(vec![caption(cx, item.name())])
    };
    let what = row(vec![
        caption(cx, item.index.to_string()).width(34.0),
        thumbnail(state, cx, media, 108.0),
        what.gap(4.0).grow(1.0).shrink(1.0),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .grow(1.0)
    .shrink(1.0);
    let mut what = match item.playable() {
        true => link(what, item.name())
            .on_tap(cx, move |s: &mut State| s.open_playlist_item(page_id, at)),
        false => what,
    };
    let mut parts = Vec::new();
    if owner {
        let id = item.id.clone();
        what = what.drag_source(cx, move |_: &mut State| {
            Some(DropData::Internal(format!("{DRAGGED}{id}")))
        });
        let name = item.name();
        let mut tool = |text: &str, says: String, enabled: bool, by: i64| {
            let id = item.id.clone();
            action(
                cx,
                text,
                Variant::Ghost,
                enabled,
                move |s: &mut State| match by {
                    0 => s.ask_remove_playlist_item(page_id, &id),
                    by => s.nudge_playlist_item(page_id, &id, by),
                },
            )
            .a11y_label(says)
        };
        parts = vec![
            tool("Up", format!("Move up {name}"), at > 0, -1),
            tool("Down", format!("Move down {name}"), at + 1 < items.len(), 1),
            tool("Remove", format!("Remove {name}"), true, 0),
        ];
    }
    parts.insert(0, what);
    let line = row(parts)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .height(ROW)
        // (A list's row is as wide as what it holds unless told.)
        .width(cx.window_size().width - GUTTER)
        .padding(Insets::symmetric(PAD, 0.0));
    if !owner {
        return line;
    }
    let place = item.index;
    line.on_drop_of(
        cx,
        DragOffer::INTERNAL,
        move |s: &mut State, data: &DropData, _| {
            if let DropData::Internal(data) = data
                && let Some(id) = data.strip_prefix(DRAGGED)
            {
                s.move_playlist_item(page_id, id, place);
            }
        },
    )
    .drag_over(move |el| el.fill(theme.palette.surface))
}

// ---- Beside a video --------------------------------------------------------

/// What a media page shows of playlists: the one it plays through, and for
/// the media's owner the way to add it to one.
pub fn on_media(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &MediaPage,
    media: &Media,
) -> Vec<Element> {
    let mut parts = Vec::new();
    if let Some(queue) = &page.queue {
        parts.push(queue_panel(cx, page_id, queue));
    }
    if state.owns(&media.channel_id) {
        let add = media.clone();
        let button = Button::new("Add to playlist")
            .variant(Variant::Secondary)
            .view(cx)
            .on_tap(cx, move |s: &mut State| s.open_add_to_playlist(add.clone()));
        parts.push(row(vec![button]));
    }
    parts
}

/// The playlist a video plays in: where it stands, the ways to the one
/// before and the next, and the videos from the one playing on.
fn queue_panel(cx: &mut Cx<State>, page_id: u64, queue: &Queue) -> Element {
    let theme = *cx.theme();
    let items = queue.items();
    let at = queue.at.unwrap_or(0).min(items.len().saturating_sub(1));
    let name = match queue.playlist.name.is_empty() {
        true => queue.playlist.key.clone(),
        false => queue.playlist.name.clone(),
    };
    let title = link(
        label(cx, name.clone()).bold().ellipsis(Ellipsis::End),
        format!("Playlist {name}"),
    )
    .on_tap(cx, move |s: &mut State| s.open_queue_playlist(page_id))
    .shrink(1.0);
    let place = items.get(at).map_or(0, |item| item.index);
    let total = queue.playlist.items.max(items.len() as u64);
    let step = |cx: &mut Cx<State>, text: &str, forward: bool| {
        action(
            cx,
            text,
            Variant::Secondary,
            queue.neighbour(forward).is_some(),
            move |s: &mut State| s.queue_step(page_id, forward),
        )
    };
    let head = row(vec![
        title,
        caption(cx, format!("{place} of {total}")),
        spacer(),
        step(cx, "Previous", false),
        step(cx, "Next", true),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center);

    // The one playing stays in view: the list starts just before it.
    let first = at.saturating_sub(1);
    let last = (first + QUEUE_ROWS).min(items.len());
    let mut rows = vec![head];
    for (i, item) in items.iter().enumerate().take(last).skip(first) {
        let line = row(vec![
            caption(cx, item.index.to_string()).width(30.0),
            match i == at {
                true => label(cx, item.name()).bold(),
                false => label(cx, item.name()),
            }
            .ellipsis(Ellipsis::End)
            .grow(1.0)
            .shrink(1.0),
            caption(
                cx,
                match i == at {
                    true => "Now playing".to_owned(),
                    false => format::duration(item.media.duration),
                },
            ),
        ])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .padding(Insets::symmetric(theme.spacing.sm, 6.0))
        .radius(6.0);
        rows.push(if i == at {
            // (Lighter than the panel it is on.)
            line.fill(Color::rgba(255, 255, 255, 22))
        } else if item.playable() {
            link(line, format!("{}. {}", item.index, item.name()))
                .on_tap(cx, move |s: &mut State| s.show_queue_item(page_id, i))
        } else {
            line.opacity(0.5)
        });
    }
    if last < items.len() {
        rows.push(caption(cx, format!("and {} more", items.len() - last)));
    }
    panel(cx).children(vec![column(rows).gap(2.0)])
}

// ---- The dialogs -----------------------------------------------------------

/// Declare the playlists' dialog that is open, if one is.
pub fn dialogs(state: &State, cx: &mut Cx<State>) {
    let ui = &state.playlist_ui;
    let Some(dialog) = &ui.dialog else {
        return;
    };
    // A dialog about a page lives as long as the page does.
    let page = |page_id: &u64| state.playlist_of(*page_id);
    match dialog {
        PlaylistDialog::New { channel_name, .. } => new_dialog(cx, ui, channel_name),
        PlaylistDialog::Rename { page_id } => {
            if page(page_id).is_some() {
                rename_dialog(cx, ui, *page_id);
            }
        }
        PlaylistDialog::Remove { name, .. } => remove_dialog(cx, name),
        PlaylistDialog::AddVideos { page_id } => {
            if let Some(page) = page(page_id) {
                add_videos_dialog(state, cx, page);
            }
        }
        PlaylistDialog::AddTo { media } => add_to_dialog(cx, ui, media),
        PlaylistDialog::BulkRename { page_id } => {
            if let Some(page) = page(page_id) {
                bulk_rename_dialog(state, cx, *page_id, page);
            }
        }
        PlaylistDialog::Links { page_id } => {
            if let Some(page) = page(page_id) {
                links_dialog(cx, ui, *page_id, page);
            }
        }
    }
}

fn cancel(cx: &mut Cx<State>, text: &str) -> Element {
    Button::new(text)
        .variant(Variant::Secondary)
        .view(cx)
        .on_tap(cx, State::close_playlist_dialog)
}

fn new_dialog(cx: &mut Cx<State>, ui: &PlaylistUi, channel_name: &str) {
    let theme = *cx.theme();
    let name = text_field(cx, &ui.name, |s: &mut State| &mut s.playlist_ui.name)
        .placeholder("Name")
        .on_submit(cx, State::create_playlist);
    let labels = Visibility::ALL.map(Visibility::label);
    let visibility = select(cx, &labels, &ui.visibility, |s: &mut State| {
        &mut s.playlist_ui.visibility
    })
    .a11y_label("Who sees it");
    let ready = !ui.busy && !ui.name.text().trim().is_empty();
    let create = match ui.busy {
        true => "Creating…",
        false => "Create",
    };
    let actions = vec![
        cancel(cx, "Cancel"),
        action(cx, create, Variant::Primary, ready, State::create_playlist),
    ];
    dialog(cx, "New playlist", State::close_playlist_dialog)
        .children(vec![
            column(vec![
                caption(cx, format!("On {channel_name}")),
                name,
                visibility,
            ])
            .gap(theme.spacing.md),
        ])
        .actions(actions)
        .width(420.0)
        .open(cx);
}

fn rename_dialog(cx: &mut Cx<State>, ui: &PlaylistUi, page_id: u64) {
    let name = text_field(cx, &ui.name, |s: &mut State| &mut s.playlist_ui.name)
        .placeholder("Name")
        .on_submit(cx, move |s: &mut State| s.rename_playlist(page_id));
    let ready = !ui.busy && !ui.name.text().trim().is_empty();
    let save = match ui.busy {
        true => "Saving…",
        false => "Save",
    };
    let actions = vec![
        cancel(cx, "Cancel"),
        action(cx, save, Variant::Primary, ready, move |s: &mut State| {
            s.rename_playlist(page_id)
        }),
    ];
    dialog(cx, "Rename the playlist", State::close_playlist_dialog)
        .children(vec![name])
        .actions(actions)
        .width(420.0)
        .open(cx);
}

fn remove_dialog(cx: &mut Cx<State>, name: &str) {
    let actions = vec![
        cancel(cx, "Cancel"),
        action(
            cx,
            "Remove from playlist",
            Variant::Danger,
            true,
            State::remove_playlist_item,
        ),
    ];
    let what = paragraph(
        cx,
        format!("Take “{name}” out of this playlist? The video itself stays."),
    );
    dialog(cx, "Remove this video?", State::close_playlist_dialog)
        .children(vec![what])
        .actions(actions)
        .width(420.0)
        .open(cx);
}

/// The end of a list in a dialog: what is still coming, or why it isn't.
fn list_end(cx: &mut Cx<State>, loading: bool, error: Option<&str>, more: bool) -> Vec<Element> {
    match (loading, error) {
        (true, _) => vec![row(vec![spinner(cx)]).align(Align::Center, Align::Center)],
        (_, Some(error)) => vec![
            caption(cx, error),
            action(
                cx,
                "Try again",
                Variant::Secondary,
                true,
                State::load_addable,
            ),
        ],
        _ if more => vec![action(
            cx,
            "Load more",
            Variant::Secondary,
            true,
            State::load_addable,
        )],
        _ => Vec::new(),
    }
}

fn add_videos_dialog(state: &State, cx: &mut Cx<State>, page: &PlaylistPage) {
    let theme = *cx.theme();
    let ui = &state.playlist_ui;
    let held = page.items.ready().map_or(&[][..], Vec::as_slice);
    let mut rows: Vec<Element> = ui
        .addable
        .items
        .iter()
        .map(|media| {
            let added = ui.added.contains(&media.id);
            let inside = held.iter().any(|item| item.media.id == media.id);
            let mut about = vec![format::duration(media.duration)];
            if inside {
                about.push("in this playlist".into());
            }
            let (id, name, add) = (
                page.playlist.id.clone(),
                page.playlist.name.clone(),
                media.clone(),
            );
            let button = action(
                cx,
                if added { "Added" } else { "Add" },
                Variant::Secondary,
                !added,
                move |s: &mut State| s.add_to_playlist(id.clone(), name.clone(), &add),
            )
            .a11y_label(format!(
                "{} {}",
                if added { "Added" } else { "Add" },
                media.name
            ));
            row(vec![
                thumbnail(state, cx, media, 72.0),
                column(vec![
                    label(cx, media.name.clone()).ellipsis(Ellipsis::End),
                    caption(cx, about.join(" · ")),
                ])
                .gap(2.0)
                .grow(1.0)
                .shrink(1.0),
                button,
            ])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center)
        })
        .collect();
    let list = &ui.addable;
    if rows.is_empty() && !list.loading && list.error.is_none() {
        rows.push(label(cx, "This channel has no videos yet."));
    }
    rows.extend(list_end(
        cx,
        list.loading,
        list.error.as_deref(),
        list.has_more(),
    ));
    let actions = vec![cancel(cx, "Done")];
    dialog(cx, "Add videos", State::close_playlist_dialog)
        .children(vec![
            scroll(cx)
                .children(vec![column(rows).gap(theme.spacing.sm)])
                .height(380.0),
        ])
        .actions(actions)
        .width(560.0)
        .open(cx);
}

fn add_to_dialog(cx: &mut Cx<State>, ui: &PlaylistUi, media: &Media) {
    let theme = *cx.theme();
    let mut body = vec![caption(cx, media.name.clone()).ellipsis(Ellipsis::End)];
    match &ui.choices {
        Loadable::Loading => body.push(row(vec![spinner(cx)])),
        Loadable::Failed(error) => body.push(paragraph(cx, error.as_str())),
        Loadable::Ready(playlists) if playlists.is_empty() => {
            body.push(paragraph(cx, "This channel has no playlist yet."))
        }
        Loadable::Ready(playlists) => {
            let rows = playlists
                .iter()
                .map(|playlist| {
                    let (id, name) = (playlist.id.clone(), playlist.name.clone());
                    let line = column(vec![
                        label(cx, playlist.name.clone()).bold(),
                        caption(cx, about(playlist, true)),
                    ])
                    .gap(2.0)
                    .padding(Insets::symmetric(0.0, 6.0));
                    link(line, format!("Add to {}", playlist.name))
                        .on_tap(cx, move |s: &mut State| {
                            s.add_to_chosen_playlist(id.clone(), name.clone())
                        })
                })
                .collect();
            body.push(scroll(cx).children(vec![column(rows)]).max_height(320.0));
        }
    }
    let actions = vec![cancel(cx, "Cancel")];
    dialog(cx, "Add to playlist", State::close_playlist_dialog)
        .children(vec![column(body).gap(theme.spacing.sm)])
        .actions(actions)
        .width(420.0)
        .open(cx);
}

fn bulk_rename_dialog(state: &State, cx: &mut Cx<State>, page_id: u64, page: &PlaylistPage) {
    let theme = *cx.theme();
    let ui = &state.playlist_ui;
    let titles = state.bulk_renames(page_id);
    let blank = titles.iter().filter(|t| t.blank()).count();
    let apply = (titles.len() - blank) as u64;
    let total = page.items.ready().map_or(0, Vec::len);

    let mut body = vec![
        paragraph(
            cx,
            "Find and replace text across every video title in this playlist. \
             Leave the replacement empty to remove what is found.",
        ),
        text_field(cx, &ui.find, |s: &mut State| &mut s.playlist_ui.find).placeholder("Find"),
        text_field(cx, &ui.replace, |s: &mut State| &mut s.playlist_ui.replace)
            .placeholder("Replace with"),
        checkbox(cx, "Ignore case", ui.ignore_case, |s: &mut State| {
            s.playlist_ui.ignore_case = !s.playlist_ui.ignore_case
        }),
    ];
    if !ui.find.is_empty() {
        body.push(caption(
            cx,
            format!("{} of {total} titles will change", titles.len()),
        ));
    }
    if blank > 0 {
        body.push(caption(
            cx,
            format!(
                "{} would become empty and will be skipped.",
                format::plural(blank as u64, "title", "titles")
            ),
        ));
    }
    if !titles.is_empty() {
        let mut rows: Vec<Element> = titles
            .iter()
            .take(PREVIEW_ROWS)
            .map(|title| {
                column(vec![
                    caption(cx, title.old.clone()).ellipsis(Ellipsis::End),
                    match title.blank() {
                        true => caption(cx, "(empty: skipped)"),
                        false => label(cx, title.new.clone()).ellipsis(Ellipsis::End),
                    },
                ])
                .gap(2.0)
            })
            .collect();
        if titles.len() > PREVIEW_ROWS {
            rows.push(caption(
                cx,
                format!("and {} more", titles.len() - PREVIEW_ROWS),
            ));
        }
        body.push(
            scroll(cx)
                .children(vec![column(rows).gap(theme.spacing.sm)])
                .max_height(220.0),
        );
    }
    let text = match ui.busy {
        true => "Renaming…".to_owned(),
        false => format!("Rename {}", format::plural(apply, "video", "videos")),
    };
    let actions = vec![
        cancel(cx, "Cancel"),
        action(
            cx,
            text,
            Variant::Primary,
            apply > 0 && !ui.busy,
            move |s: &mut State| s.apply_bulk_rename(page_id),
        ),
    ];
    dialog(cx, "Bulk rename videos", State::close_playlist_dialog)
        .children(vec![column(body).gap(theme.spacing.sm)])
        .actions(actions)
        .width(560.0)
        .open(cx);
}

fn links_dialog(cx: &mut Cx<State>, ui: &PlaylistUi, page_id: u64, page: &PlaylistPage) {
    let theme = *cx.theme();
    let mut body = Vec::new();
    if page.playlist.links.is_empty() {
        body.push(caption(cx, "No external links yet."));
    }
    for link in &page.playlist.links {
        let what = column(vec![
            label(cx, link.title.clone()).ellipsis(Ellipsis::End),
            caption(cx, link.provider.clone()),
        ])
        .gap(2.0)
        .grow(1.0)
        .shrink(1.0);
        let id = link.id.clone();
        let remove = move |s: &mut State| s.remove_playlist_link(page_id, id.clone());
        let mut line = vec![what];
        if ui.confirm_link.as_deref() == Some(link.id.as_str()) {
            line.push(action(
                cx,
                "Keep",
                Variant::Secondary,
                !ui.busy,
                State::keep_playlist_link,
            ));
            let sure = action(cx, "Remove it", Variant::Danger, !ui.busy, remove);
            line.push(sure.a11y_label(format!("Remove it: {}", link.title)));
        } else {
            let id = link.id.clone();
            let refresh = action(
                cx,
                "Refresh",
                Variant::Ghost,
                !ui.busy,
                move |s: &mut State| s.refresh_playlist_link(page_id, id.clone()),
            );
            line.push(refresh.a11y_label(format!("Refresh {}", link.title)));
            let ask = action(cx, "Remove", Variant::Ghost, !ui.busy, remove);
            line.push(ask.a11y_label(format!("Remove {}", link.title)));
        }
        body.push(
            row(line)
                .gap(theme.spacing.sm)
                .align(Align::Start, Align::Center),
        );
    }
    body.push(divider(cx));

    let names = PROVIDERS.map(|p| p.name);
    let provider = &PROVIDERS[ui.provider.selected().unwrap_or(0).min(PROVIDERS.len() - 1)];
    let choose = select(cx, &names, &ui.provider, |s: &mut State| {
        &mut s.playlist_ui.provider
    })
    .width(150.0)
    .a11y_label("Provider");
    let id = text_field(cx, &ui.link_id, |s: &mut State| &mut s.playlist_ui.link_id)
        .placeholder(provider.example)
        .on_submit(cx, move |s: &mut State| s.add_playlist_link(page_id))
        .grow(1.0);
    let ready = !ui.busy && !ui.link_id.text().trim().is_empty();
    let add = action(
        cx,
        "Add link",
        Variant::Primary,
        ready,
        move |s: &mut State| s.add_playlist_link(page_id),
    );
    body.push(
        row(vec![choose, id, add])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
    );
    body.push(caption(
        cx,
        format!(
            "Enter the {} ID (e.g. {}), or paste a link to the page.",
            provider.name, provider.example
        ),
    ));
    let actions = vec![cancel(cx, "Done")];
    dialog(cx, "External links", State::close_playlist_dialog)
        .children(vec![column(body).gap(theme.spacing.sm)])
        .actions(actions)
        .width(540.0)
        .open(cx);
}
