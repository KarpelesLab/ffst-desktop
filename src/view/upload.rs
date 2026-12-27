//! The Upload page: the channel to add videos to, the files being sent,
//! and an address for the platform to fetch.

use stipple::prelude::*;

use super::{PAD, caption, centered, failure, loading};
use crate::api::{Playlist, Visibility};
use crate::app::{FileState, Item, Loadable, State, UrlStage};

/// How wide the page's column gets.
const WIDTH: f64 = 760.0;

/// A size in bytes, in the unit that reads best: `1.4 GB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn view(state: &State, cx: &mut Cx<State>, page_id: u64) -> Element {
    let theme = *cx.theme();
    let head =
        heading(cx, "Upload").padding(Insets::new(theme.spacing.md, PAD, theme.spacing.md, PAD));
    let alone = |cx: &mut Cx<State>, says: &str, action: Element| {
        let body = column(vec![paragraph(cx, says), action])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center)
            .max_width(480.0);
        centered(body)
    };
    if !state.signed_in() {
        let sign_in = button(cx, "Sign in").on_tap(cx, State::sign_in);
        let body = alone(cx, "Sign in to upload videos to your channels.", sign_in);
        return column(vec![head, body]).grow(1.0);
    }
    let channels = state.upload_channels();
    // (A channel the upload was opened for is there whatever the list of
    // the user's own says.)
    match &state.mine {
        _ if !channels.is_empty() => {}
        Loadable::Loading => return column(vec![head, loading(cx)]).grow(1.0),
        Loadable::Failed(error) => {
            return column(vec![head, failure(cx, error, page_id)]).grow(1.0);
        }
        Loadable::Ready(_) => {}
    }
    if channels.is_empty() {
        // Channels are made on the site.
        let open = button(cx, "Open ff.st").on_tap(cx, |s: &mut State| {
            s.open_in_browser(&format!("https://{}/channels", crate::api::HOST));
        });
        let says = "You have no channel yet. Create one on the site, then reload this page.";
        return column(vec![head, alone(cx, says, open)]).grow(1.0);
    }

    let names: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
    let chosen = &state.uploads.channel;
    let to = select(cx, &names, chosen, |s: &mut State| &mut s.uploads.channel)
        .on_change(cx, State::upload_channel_chosen)
        .width(280.0)
        .a11y_label("Channel");
    let to = row(vec![label(cx, "Channel"), to])
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center);

    let body = column(vec![
        to,
        files(state, cx),
        divider(cx),
        from_address(state, cx),
    ])
    .gap(theme.spacing.lg)
    .max_width(WIDTH)
    .padding(Insets::new(0.0, PAD, PAD, PAD));
    // Files dropped anywhere on the page are queued; a link dropped is
    // the address to add from.
    let page = scroll(cx)
        .children(vec![body])
        .on_drop(cx, |s: &mut State, data, _| match data {
            DropData::Files(paths) => s.add_upload_files(paths.clone()),
            DropData::Text(text) => {
                s.uploads.link.set_text(text.trim());
                s.upload_link_changed();
            }
            _ => {}
        })
        .on_drop_hover(cx, |s: &mut State, over| s.uploads.hover = over);
    column(vec![head, page]).grow(1.0)
}

/// What a menu of the channel's playlists offers: none, then each.
fn playlist_names<'a>(playlists: &'a [Playlist], none: &'a str) -> Vec<&'a str> {
    let names = playlists.iter().map(|p| p.name.as_str());
    std::iter::once(none).chain(names).collect()
}

/// Where files are chosen or dropped, and the queue of them.
fn files(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    let uploads = &state.uploads;
    let choose = Button::new(if uploads.picking {
        "Choosing…"
    } else {
        "Choose a file…"
    })
    .variant(Variant::Secondary)
    .view(cx);
    let choose = if uploads.picking {
        choose.disabled(true).opacity(0.5)
    } else {
        choose.on_tap(cx, State::choose_upload_file)
    };
    let edge = if uploads.hover {
        theme.palette.primary
    } else {
        theme.palette.border
    };
    let zone = column(vec![
        label(cx, "Drop video files here").bold(),
        caption(cx, "or"),
        choose,
    ])
    .gap(theme.spacing.sm)
    .align(Align::Center, Align::Center)
    .padding(Insets::uniform(theme.spacing.lg))
    .fill(theme.palette.surface)
    .border(edge, if uploads.hover { 2.0 } else { 1.0 })
    .radius(theme.radius);

    let mut parts = vec![zone];
    // The playlist the files queued from now on go into, where the
    // channel has some.
    if let Some(playlists) = uploads.playlists.ready().filter(|p| !p.is_empty()) {
        let names = playlist_names(playlists, "No playlist");
        let menu = select(cx, &names, &uploads.playlist, |s: &mut State| {
            &mut s.uploads.playlist
        })
        .width(280.0)
        .a11y_label("Playlist for the files");
        parts.push(
            row(vec![label(cx, "Add to playlist (optional)"), menu])
                .gap(theme.spacing.md)
                .align(Align::Start, Align::Center),
        );
    }
    if uploads.items.is_empty() {
        return column(parts).gap(theme.spacing.md);
    }
    let rows = uploads.items.iter().map(|item| file_row(cx, item));
    parts.push(column(rows.collect()).gap(theme.spacing.sm));

    let pending = uploads.pending();
    let go = match (uploads.has_failures(), pending) {
        (_, 0) if uploads.uploading() => "Uploading…".to_owned(),
        (_, 0) => "Upload".to_owned(),
        (true, n) => format!("Retry failed ({n})"),
        (false, 1) => "Upload 1 file".to_owned(),
        (false, n) => format!("Upload {n} files"),
    };
    let go = button(cx, go);
    let go = if pending == 0 {
        go.disabled(true).opacity(0.5)
    } else {
        go.on_tap(cx, State::start_uploads)
    };
    let mut actions = vec![go];
    if uploads.uploading() {
        let cancel = Button::new("Cancel all").variant(Variant::Danger).view(cx);
        actions.push(cancel.on_tap(cx, State::cancel_uploads));
    }
    if uploads.has_finished() {
        let clear = Button::new("Clear uploaded")
            .variant(Variant::Ghost)
            .view(cx);
        actions.push(clear.on_tap(cx, State::clear_uploaded));
    }
    parts.push(
        row(actions)
            .gap(theme.spacing.sm)
            .align(Align::End, Align::Center),
    );
    column(parts).gap(theme.spacing.md)
}

/// A file of the queue: what it is, where it stands, what can be done.
fn file_row(cx: &mut Cx<State>, item: &Item) -> Element {
    let theme = *cx.theme();
    let id = item.id;
    let small = |cx: &mut Cx<State>, text: &str, variant| {
        Button::new(text)
            .variant(variant)
            .view(cx)
            .a11y_label(format!("{text} {}", item.name))
    };
    let (status, color) = match &item.state {
        FileState::Queued => ("Queued".to_owned(), theme.palette.text_muted),
        FileState::Uploading if item.stopping => ("Cancelling…".to_owned(), theme.palette.warning),
        FileState::Uploading => (
            format!("Uploading… {:.0}%", item.progress() * 100.0),
            theme.palette.text,
        ),
        FileState::Done => ("Uploaded".to_owned(), theme.palette.success),
        FileState::Failed(error) => (format!("Failed: {error}"), theme.palette.danger),
        FileState::Cancelled => ("Cancelled".to_owned(), theme.palette.text_muted),
    };
    let mut about = format!("{} · to {}", size(item.size), item.channel.name);
    if let Some(playlist) = &item.playlist {
        about.push_str(&format!(" · in “{}”", playlist.name));
    }
    let mut what = vec![
        label(cx, item.name.clone()).ellipsis(Ellipsis::Middle),
        caption(cx, about),
        Element::text(status, theme.typography.caption, color).wrap(),
    ];
    if matches!(item.state, FileState::Uploading | FileState::Done) {
        what.push(
            progress_bar(cx, item.progress()).a11y_label(format!("Progress of {}", item.name)),
        );
    }
    let what = column(what).gap(4.0).grow(1.0).shrink(1.0);

    let mut actions = Vec::new();
    if item.state == FileState::Done {
        let open = small(cx, "Open", Variant::Primary);
        actions.push(open.on_tap(cx, move |s: &mut State| s.open_uploaded(id)));
    }
    if item.can_retry() {
        let retry = small(cx, "Retry", Variant::Primary);
        actions.push(retry.on_tap(cx, move |s: &mut State| s.retry_upload(id)));
    }
    if item.can_cancel() {
        let cancel = small(cx, "Cancel", Variant::Secondary);
        actions.push(cancel.on_tap(cx, move |s: &mut State| s.cancel_upload(id)));
    }
    if item.state != FileState::Uploading {
        let remove = small(cx, "Remove", Variant::Ghost);
        actions.push(remove.on_tap(cx, move |s: &mut State| s.remove_upload(id)));
    }
    row(vec![what, row(actions).gap(theme.spacing.sm)])
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .padding(Insets::uniform(theme.spacing.md))
        .fill(theme.palette.surface)
        .radius(theme.radius)
}

/// The form that has the platform fetch a video itself.
fn from_address(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    let uploads = &state.uploads;
    let busy = uploads.job.as_ref().is_some_and(|job| job.busy());
    let field = |cx: &mut Cx<State>, name: &str, input: Element| {
        column(vec![caption(cx, name), input]).gap(4.0)
    };
    let link = text_field(cx, &uploads.link, |s: &mut State| &mut s.uploads.link)
        .placeholder("magnet:?xt=urn:btih:… or https://example.com/video.mp4")
        .on_change(cx, State::upload_link_changed)
        .on_submit(cx, State::add_from_url);
    let name = text_field(cx, &uploads.name, |s: &mut State| &mut s.uploads.name)
        .placeholder("Video title")
        .on_change(cx, State::guess_link_playlist);
    let description = text_area(cx, &uploads.description, |s: &mut State| {
        &mut s.uploads.description
    })
    .placeholder("Video description")
    .height(84.0);
    let mut parts = vec![
        label(cx, "Add from an address").bold(),
        caption(
            cx,
            "A magnet link or the address of a video file: ff.st fetches it into the channel.",
        ),
        field(cx, "Link", link),
        field(cx, "Title (optional)", name),
        field(cx, "Description (optional)", description),
        link_playlist(state, cx, busy),
    ];

    if let Some(job) = &uploads.job {
        let color = match job.stage {
            UrlStage::Failed(_) => theme.palette.danger,
            UrlStage::Done(_) => theme.palette.success,
            _ => theme.palette.text,
        };
        let says = Element::text(job.status(), theme.typography.body, color).wrap();
        let mut status = vec![says.shrink(1.0)];
        if busy {
            status.insert(0, spinner(cx));
        }
        if matches!(job.stage, UrlStage::Done(_)) {
            let open = Button::new("Open it").variant(Variant::Secondary).view(cx);
            status.push(open.on_tap(cx, State::open_added));
        }
        parts.push(
            row(status)
                .gap(theme.spacing.sm)
                .align(Align::Start, Align::Center),
        );
        if busy {
            parts.push(caption(
                cx,
                "It carries on at ff.st if you leave this page, or the app.",
            ));
        }
    }

    let failed = matches!(
        uploads.job.as_ref().map(|job| &job.stage),
        Some(UrlStage::Failed(_))
    );
    let add = button(
        cx,
        match (busy, failed) {
            (true, _) => "Adding…",
            (false, true) => "Try again",
            (false, false) => "Add",
        },
    );
    let add = if state.can_add_from_url() {
        add.on_tap(cx, State::add_from_url)
    } else {
        add.disabled(true).opacity(0.5)
    };
    parts.push(row(vec![add]).align(Align::End, Align::Center));
    column(parts).gap(theme.spacing.md)
}

/// The playlist the address's video goes into: one of the channel's, the
/// one its title names until another is picked, or a new one.
fn link_playlist(state: &State, cx: &mut Cx<State>, busy: bool) -> Element {
    let theme = *cx.theme();
    let uploads = &state.uploads;
    let none = match uploads.playlists {
        Loadable::Loading => "Loading…",
        _ => "No playlist",
    };
    let playlists = uploads.playlists.ready().map_or(&[][..], Vec::as_slice);
    let names = playlist_names(playlists, none);
    let menu = select(cx, &names, &uploads.link_playlist, |s: &mut State| {
        &mut s.uploads.link_playlist
    })
    .on_change(cx, State::link_playlist_chosen)
    .a11y_label("Playlist for the address")
    .grow(1.0);
    let new = Button::new("New playlist")
        .variant(Variant::Secondary)
        .view(cx);
    let new = if busy || uploads.new_playlist {
        new.disabled(true).opacity(0.5)
    } else {
        new.on_tap(cx, |s: &mut State| s.set_new_upload_playlist(true))
    };
    let mut parts = vec![
        caption(cx, "Playlist (optional)"),
        row(vec![menu, new])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
    ];
    if uploads.link_playlist_guessed {
        let says = "Matched from the title.";
        parts.push(Element::text(
            says,
            theme.typography.caption,
            theme.palette.success,
        ));
    }
    if let Loadable::Failed(error) = &uploads.playlists {
        let says = format!("The channel's playlists couldn't be listed: {error}");
        parts.push(Element::text(says, theme.typography.caption, theme.palette.danger).wrap());
    }
    if uploads.new_playlist {
        let making = uploads.creating_playlist;
        let name = text_field(cx, &uploads.new_playlist_name, |s: &mut State| {
            &mut s.uploads.new_playlist_name
        })
        .placeholder("The new playlist's name")
        .on_submit(cx, State::create_upload_playlist);
        let visibility = select(
            cx,
            &Visibility::ALL.map(Visibility::label),
            &uploads.new_playlist_visibility,
            |s: &mut State| &mut s.uploads.new_playlist_visibility,
        )
        .width(130.0)
        .a11y_label("Who sees the new playlist");
        let cancel = Button::new("Cancel").variant(Variant::Ghost).view(cx);
        let cancel = cancel.on_tap(cx, |s: &mut State| s.set_new_upload_playlist(false));
        let create = button(cx, if making { "Creating…" } else { "Create" })
            .a11y_label("Create the playlist");
        let create = if making || uploads.new_playlist_name.text().trim().is_empty() {
            create.disabled(true).opacity(0.5)
        } else {
            create.on_tap(cx, State::create_upload_playlist)
        };
        parts.push(
            column(vec![
                name,
                row(vec![visibility, spacer(), cancel, create])
                    .gap(theme.spacing.sm)
                    .align(Align::Start, Align::Center),
            ])
            .gap(theme.spacing.sm)
            .padding(Insets::uniform(theme.spacing.md))
            .fill(theme.palette.surface)
            .radius(theme.radius),
        );
    }
    column(parts).gap(4.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_read_in_the_unit_that_fits() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_000, "1.0 KB"),
            (1_234_567, "1.2 MB"),
            (999_949_999, "999.9 MB"),
            (999_950_000, "1.0 GB"),
            (4_700_000_000, "4.7 GB"),
            (2_500_000_000_000, "2.5 TB"),
            (9_000_000_000_000_000, "9000.0 TB"),
        ] {
            assert_eq!(super::size(bytes), text);
        }
    }
}
