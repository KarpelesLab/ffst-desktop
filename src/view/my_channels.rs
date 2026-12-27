//! The signed-in user's own channels, and what a channel's page shows its
//! owner: all of its media, one to a row, and its settings.

use stipple::prelude::*;

use super::{PAD, avatar, caption, centered, link, loading};
use crate::api::{BANNER_ASPECT, Channel, Media, Picture, THUMBNAIL_ASPECT};
use crate::app::{ChannelPage, Loadable, MinePage, State};
use crate::format;

/// A row of the owner's list of media, and the picture on it.
const ROW_HEIGHT: f64 = 76.0;
const PICTURE_HEIGHT: f64 = 60.0;
/// What a list keeps clear for its scroll bar.
const GUTTER: f64 = 14.0;
/// Whether a channel can be deleted from the list of one's own. The site
/// has its button switched off (`v-if="0"` in `ChannelsPage.vue`), and so
/// has the app: what is behind it stays, for the day the site turns it on.
pub const DELETE_CHANNEL: bool = false;

pub fn view(state: &State, cx: &mut Cx<State>, page_id: u64, page: &MinePage) -> Element {
    let theme = *cx.theme();
    let new = button(cx, "New channel").on_tap(cx, move |s: &mut State| {
        s.set_creating(page_id, true);
    });
    let head = row(vec![heading(cx, "My channels"), spacer(), new])
        .align(Align::Start, Align::Center)
        .padding(Insets::new(theme.spacing.md, PAD, theme.spacing.md, PAD));
    let body = match &state.mine {
        Loadable::Loading => loading(cx),
        Loadable::Failed(error) => super::failure(cx, error, page_id),
        Loadable::Ready(channels) if channels.is_empty() => {
            centered(label(cx, "You have no channel yet."))
        }
        Loadable::Ready(channels) => {
            let rows = channels
                .iter()
                .map(|channel| channel_row(state, cx, page_id, channel))
                .collect();
            scroll(cx).children(vec![column(rows).padding(Insets::symmetric(PAD, 0.0))])
        }
    };
    if page.creating {
        create_dialog(cx, page_id, page);
    }
    if let Some(channel) = &page.deleting {
        delete_dialog(cx, page_id, page, channel);
    }
    column(vec![head, body]).grow(1.0)
}

/// One of the user's channels: what it is, and the ways into it.
fn channel_row(state: &State, cx: &mut Cx<State>, page_id: u64, channel: &Channel) -> Element {
    let theme = *cx.theme();
    let mut about = vec![format!("@{}", channel.key)];
    let created = format::ago(format::now(), channel.created);
    if !created.is_empty() {
        about.push(format!("created {created}"));
    }
    let who = row(vec![
        avatar(state, cx, channel, 44.0),
        column(vec![
            label(cx, channel.name.clone())
                .bold()
                .ellipsis(Ellipsis::End),
            caption(cx, about.join(" · ")),
        ])
        .gap(2.0)
        .shrink(1.0),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .grow(1.0)
    .shrink(1.0);

    // Each button says whose it is: there is one of each a channel.
    let (key, name) = (channel.key.clone(), &channel.name);
    let view = Button::new("View")
        .variant(Variant::Secondary)
        .view(cx)
        .a11y_label(format!("View {name}"))
        .on_tap(cx, move |s: &mut State| s.open_channel(key.clone()));
    let key = channel.key.clone();
    let manage = button(cx, "Manage")
        .a11y_label(format!("Manage {name}"))
        .on_tap(cx, move |s: &mut State| s.manage_channel(key.clone()));
    let to = channel.clone();
    let upload = Button::new("Upload")
        .variant(Variant::Secondary)
        .view(cx)
        .a11y_label(format!("Upload to {name}"))
        .on_tap(cx, move |s: &mut State| s.open_upload_to(&to));
    let mut items = vec![who];
    if DELETE_CHANNEL {
        let doomed = channel.clone();
        let delete = Button::new("Delete")
            .variant(Variant::Ghost)
            .view(cx)
            .a11y_label(format!("Delete {name}"))
            .on_tap(cx, move |s: &mut State| {
                s.ask_delete(page_id, doomed.clone())
            });
        items.push(delete);
    }
    items.extend([upload, view, manage]);
    row(items)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .padding(Insets::symmetric(0.0, theme.spacing.sm))
}

fn create_dialog(cx: &mut Cx<State>, page_id: u64, page: &MinePage) {
    let theme = *cx.theme();
    let create = move |s: &mut State| s.create_channel(page_id);
    let name = text_field(cx, &page.name, State::new_channel_name)
        .placeholder("The channel's name")
        .on_submit(cx, create);
    let cancel = Button::new("Cancel").variant(Variant::Secondary).view(cx);
    let cancel = cancel.on_tap(cx, move |s: &mut State| s.set_creating(page_id, false));
    let go = if page.busy { "Creating…" } else { "Create" };
    dialog(cx, "New channel", move |s: &mut State| {
        s.set_creating(page_id, false)
    })
    .children(vec![column(vec![name]).gap(theme.spacing.sm)])
    .actions(vec![cancel])
    .default_button(cx, go, create)
    .width(420.0)
    .open(cx);
}

fn delete_dialog(cx: &mut Cx<State>, page_id: u64, page: &MinePage, channel: &Channel) {
    let theme = *cx.theme();
    let delete = move |s: &mut State| s.delete_channel(page_id);
    let warning = paragraph(
        cx,
        format!(
            "This deletes “{}” for good, with everything it holds. \
             Type the channel's name to confirm.",
            channel.name
        ),
    );
    let name = text_field(cx, &page.confirm, State::delete_confirmation)
        .placeholder(channel.name.clone())
        .on_submit(cx, delete);
    let cancel = Button::new("Cancel").variant(Variant::Secondary).view(cx);
    let cancel = cancel.on_tap(cx, move |s: &mut State| s.cancel_delete(page_id));
    let go = if page.busy {
        "Deleting…"
    } else {
        "Delete channel"
    };
    let go = Button::new(go).variant(Variant::Danger).view(cx);
    // Nothing to press until the name is there.
    let go = if page.confirmed() && !page.busy {
        go.on_tap(cx, delete)
    } else {
        go.disabled(true).opacity(0.4)
    };
    dialog(cx, "Delete channel", move |s: &mut State| {
        s.cancel_delete(page_id)
    })
    .children(vec![column(vec![warning, name]).gap(theme.spacing.md)])
    .actions(vec![cancel, go])
    .width(420.0)
    .open(cx);
}

// ---- A channel's page, for its owner ---------------------------------------

/// All of a channel's media, as only its owner sees them: each says who
/// can see it and whether it is ready.
pub fn all_videos(state: &State, cx: &mut Cx<State>, page_id: u64, page: &ChannelPage) -> Element {
    let theme = *cx.theme();
    let all = &page.owner.all;
    if let Some(media) = &page.owner.deleting {
        super::manage::delete_dialog(
            cx,
            &title(media),
            page.owner.removing,
            move |s: &mut State| s.ask_delete_listed(page_id, None),
            move |s: &mut State| s.delete_listed(page_id),
        );
    }
    let again = |cx: &mut Cx<State>| {
        let retry = Button::new("Try again")
            .variant(Variant::Secondary)
            .view(cx);
        retry.on_tap(cx, move |s: &mut State| s.load_all(page_id))
    };
    if all.items.is_empty() {
        return match &all.error {
            Some(error) => centered(
                column(vec![paragraph(cx, error.as_str()), again(cx)])
                    .gap(theme.spacing.md)
                    .align(Align::Start, Align::Center)
                    .max_width(480.0),
            ),
            None if all.loading || all.page == 0 => loading(cx),
            None => centered(label(cx, "No videos.")),
        };
    }
    let rows = all.items.len();
    // A last row for what is happening at the end: loading, or a failure.
    let footer = all.loading || all.error.is_some();
    let spec = VirtualList::fixed(rows + usize::from(footer), ROW_HEIGHT)
        .plain(true)
        .scroll_key(("all-videos", page_id))
        .on_end_reached(4.0 * ROW_HEIGHT, move |s: &mut State| s.load_all(page_id));
    virtual_list(cx, &all.list, State::owner_list, spec, |cx, info| {
        if info.index >= rows {
            let end = match &all.error {
                Some(error) => row(vec![label(cx, error.as_str()), again(cx)])
                    .gap(theme.spacing.md)
                    .align(Align::Center, Align::Center),
                None => row(vec![spinner(cx)]).align(Align::Center, Align::Start),
            };
            return end.padding(Insets::symmetric(PAD, theme.spacing.sm));
        }
        media_row(state, cx, page_id, &all.items[info.index])
    })
}

/// What a media of the owner's list is called.
fn title(media: &Media) -> String {
    if media.name.is_empty() {
        "(no title)".to_owned()
    } else {
        media.name.clone()
    }
}

/// A word on a rounded patch: who can see a media, where it stands.
fn tag(cx: &Cx<State>, text: String, color: Color) -> Element {
    let theme = cx.theme();
    row(vec![Element::text(text, theme.typography.caption, color)])
        .padding(Insets::symmetric(6.0, 1.0))
        .fill(theme.palette.surface)
        .radius(4.0)
}

/// One media of the owner's list. A tap opens its page; beside it, what
/// the site lets an owner do from the list: manage it, add it to a
/// playlist, delete it.
fn media_row(state: &State, cx: &mut Cx<State>, page_id: u64, media: &Media) -> Element {
    let theme = *cx.theme();
    let p = theme.palette;
    let width = (PICTURE_HEIGHT / THUMBNAIL_ASPECT).round();
    let picture = match media
        .thumbnail
        .as_deref()
        .and_then(|url| state.images.get(url))
    {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        None => Element::boxed(BoxStyle::filled(p.surface)),
    };
    let picture = picture
        .width(width)
        .height(PICTURE_HEIGHT)
        .radius(6.0)
        .clip();

    let name = title(media);
    let title = label(cx, name.clone()).bold().ellipsis(Ellipsis::End);
    let small = |cx: &mut Cx<State>, text: &str, variant, called: String| {
        Button::new(text)
            .variant(variant)
            .view(cx)
            .a11y_label(called)
    };
    let actions = {
        let manage = small(cx, "Manage", Variant::Secondary, format!("Manage {name}"));
        let add = small(
            cx,
            "Add to playlist",
            Variant::Ghost,
            format!("Add {name} to a playlist"),
        );
        let delete = small(cx, "Delete", Variant::Ghost, format!("Delete {name}"));
        let (managed, added, doomed) = (media.clone(), media.clone(), media.clone());
        row(vec![
            add.on_tap(cx, move |s: &mut State| {
                s.open_add_to_playlist(added.clone())
            }),
            manage.on_tap(cx, move |s: &mut State| s.manage_media(managed.clone())),
            delete.on_tap(cx, move |s: &mut State| {
                s.ask_delete_listed(page_id, Some(doomed.clone()))
            }),
        ])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
    };
    // What the row is called says its standing too: it is read out whole.
    let mut called = vec![name];
    let mut about = Vec::new();
    let visibility = media.visibility_label();
    if !visibility.is_empty() {
        called.push(visibility.clone());
        // What the public doesn't see stands out.
        let color = if media.visibility == "public" {
            p.text_muted
        } else {
            p.warning
        };
        about.push(tag(cx, visibility, color));
    }
    // In the words its page says it in.
    if let Some((status, _)) = media.not_ready_words() {
        called.push(status.to_owned());
        about.push(tag(cx, status.to_owned(), p.danger));
    }
    let mut facts = Vec::new();
    if media.duration > 0.0 {
        facts.push(format::duration(media.duration));
    }
    facts.push(format::plural(media.views, "view", "views"));
    let when = format::ago(format::now(), media.published);
    if !when.is_empty() {
        facts.push(when);
    }
    about.push(caption(cx, facts.join(" · ")).ellipsis(Ellipsis::End));
    let about = row(about)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center);

    let open = media.clone();
    let item = row(vec![
        picture,
        column(vec![title, about]).gap(6.0).grow(1.0).shrink(1.0),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center)
    .grow(1.0)
    .shrink(1.0);
    let item =
        link(item, called.join(", ")).on_tap(cx, move |s: &mut State| s.open_media(open.clone()));
    row(vec![item, actions])
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center)
        .height(ROW_HEIGHT)
        // (A list's row is as wide as what it holds unless told: this
        // one's buttons stand at its far end, clear of the scroll bar.)
        .width(cx.window_size().width - GUTTER)
        .padding(Insets::symmetric(PAD, 0.0))
}

/// A channel's settings: its name, its address, its pictures.
pub fn settings(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &ChannelPage,
    channel: &Channel,
) -> Element {
    let theme = *cx.theme();
    let owner = &page.owner;
    let section = |cx: &mut Cx<State>, title: &str, content: Vec<Element>| {
        let mut items = vec![caption(cx, title)];
        items.extend(content);
        column(items).gap(theme.spacing.sm)
    };

    let name = if owner.renaming {
        let save = move |s: &mut State| s.save_rename(page_id);
        let field = text_field(cx, &owner.name, State::channel_name_field)
            .on_submit(cx, save)
            .width(320.0)
            .shrink(1.0);
        let go = if owner.saving { "Saving…" } else { "Save" };
        let cancel = Button::new("Cancel").variant(Variant::Secondary).view(cx);
        row(vec![
            field,
            button(cx, go).on_tap(cx, save),
            cancel.on_tap(cx, move |s: &mut State| s.set_renaming(page_id, false)),
        ])
    } else {
        let edit = Button::new("Rename").variant(Variant::Secondary).view(cx);
        row(vec![
            label(cx, channel.name.clone()).ellipsis(Ellipsis::End),
            edit.on_tap(cx, move |s: &mut State| s.set_renaming(page_id, true)),
        ])
    };
    let name = name
        .gap(theme.spacing.md)
        .align(Align::Start, Align::Center);

    let address = label(cx, format!("https://{}/@{}", crate::api::HOST, channel.key)).selectable();

    let upload = |cx: &mut Cx<State>, picture: Picture| {
        let (width, height) = picture.size();
        let what = picture.label();
        let sending = owner.uploading == Some(picture);
        let text = if sending {
            format!("Sending the {what}…")
        } else {
            format!("Upload {what}…")
        };
        let choose = Button::new(text).variant(Variant::Secondary).view(cx);
        // One picture is sent at a time.
        let choose = if owner.uploading.is_some() {
            choose.disabled(true).opacity(0.4)
        } else {
            choose.on_tap(cx, move |s: &mut State| s.pick_picture(page_id, picture))
        };
        let wanted = format!("A PNG, JPEG or WebP picture of exactly {width}×{height} pixels.");
        row(vec![choose, caption(cx, wanted)])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center)
    };
    let icon = row(vec![
        avatar(state, cx, channel, 64.0),
        upload(cx, Picture::Icon),
    ])
    .gap(theme.spacing.md)
    .align(Align::Start, Align::Center);
    // The banner as it shows over the channel's page, if there is one.
    let mut banner = vec![upload(cx, Picture::Banner)];
    let shown = channel.banner.as_deref();
    if let Some(picture) = shown.and_then(|url| state.images.get(url)) {
        let width = 360.0;
        let picture = image(&picture)
            .fit(ImageFit::Cover)
            .width(width)
            .height((width * BANNER_ASPECT).round())
            .radius(6.0)
            .clip()
            .a11y_label("The channel's banner");
        banner.insert(0, picture);
    }
    let banner = column(banner).gap(theme.spacing.sm);

    let sections = vec![
        section(cx, "Channel name", vec![name]),
        section(cx, "Channel address", vec![address]),
        section(cx, "Icon", vec![icon]),
        section(cx, "Banner", vec![banner]),
    ];
    scroll(cx).children(vec![
        column(sections).gap(theme.spacing.lg).padding(Insets::new(
            theme.spacing.sm,
            PAD,
            PAD,
            PAD,
        )),
    ])
}
