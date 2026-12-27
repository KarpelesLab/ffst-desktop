//! The page a media's owner manages it on: its details, its thumbnails,
//! its chapters, what the platform made of its file. And what a media page
//! shows in place of a video that isn't ready.

use stipple::prelude::*;
use stipple::video::{VideoStatus, video_view};

use super::{PAD, caption, failure, link, loading};
use crate::api::manage::{self, CHAPTER_TYPES, Chapter, Details, Preview};
use crate::api::{Media, THUMBNAIL_ASPECT};
use crate::app::manage::{
    ChapterDraft, Choice, Confirm, Field, ManagePage, ManageTab, Menu, SKIP, time_text,
};
use crate::app::{Loadable, Playback, State};
use crate::format;

/// The page's column is no wider than this.
const MAX_WIDTH: f64 = 860.0;
/// How wide a thumbnail is listed.
const THUMBNAIL: f64 = 200.0;

/// What stands where a media's video would, while the platform has none
/// to play: `size` large.
pub fn not_ready(state: &State, cx: &mut Cx<State>, media: &Media, size: Size) -> Element {
    let theme = *cx.theme();
    let (title, about) = match media.status.as_str() {
        "preparing" => (
            "This video is being prepared",
            "It is being encoded. This page shows it as soon as it is ready.",
        ),
        "deleted" => (
            "This video has been deleted",
            "The video you are looking for has been deleted.",
        ),
        _ => ("This video is not ready yet", "Please check back later."),
    };
    let mut layers = vec![Element::boxed(BoxStyle::filled(Color::BLACK))];
    let poster = [&media.poster, &media.thumbnail]
        .into_iter()
        .flatten()
        .find_map(|url| state.images.get(url));
    if let Some(poster) = poster {
        layers.push(image(&poster).fit(ImageFit::Cover).opacity(0.35));
    }
    let mut words = vec![
        Element::text(title, theme.typography.title, Color::WHITE).bold(),
        Element::text(about, theme.font_size, Color::WHITE)
            .wrap()
            .max_width(420.0),
    ];
    if media.preparing() {
        words.push(spinner(cx));
    }
    layers.push(
        column(words)
            .gap(theme.spacing.md)
            .align(Align::Center, Align::Center)
            .padding(Insets::uniform(theme.spacing.md)),
    );
    Element::layers(layers)
        .width(size.width)
        .height(size.height)
}

pub fn view(state: &State, cx: &mut Cx<State>, page_id: u64, page: &ManagePage) -> Element {
    let theme = *cx.theme();
    let details = match &page.details {
        Loadable::Loading => return loading(cx),
        Loadable::Failed(error) => return failure(cx, error, page_id),
        Loadable::Ready(details) => details,
    };
    let width = (cx.window_size().width - 2.0 * PAD - 14.0).clamp(280.0, MAX_WIDTH);

    // (Its page has the title as it was last saved.)
    let name = state
        .manage_source(page)
        .and_then(|p| p.media.ready())
        .map_or(page.name(), |m| m.name.as_str());
    let head = column(vec![
        heading(cx, name.to_owned()).ellipsis(Ellipsis::End),
        caption(cx, "Managing this video of yours"),
    ])
    .gap(4.0);
    let labels = ManageTab::ALL.map(ManageTab::label);
    let selected = ManageTab::ALL
        .iter()
        .position(|tab| *tab == page.tab)
        .unwrap_or(0);
    let bar = row(vec![tabs(
        cx,
        &labels,
        selected,
        move |s: &mut State, i| s.set_manage_tab(page_id, ManageTab::ALL[i]),
    )]);

    let mut parts = vec![head, bar];
    match page.tab {
        ManageTab::Details => parts.push(edit(cx, page_id, page)),
        ManageTab::Thumbnails => {
            parts.push(video(state, cx, page, width));
            parts.extend(thumbnails(state, cx, page_id, page, details, width));
        }
        ManageTab::Chapters => {
            parts.push(video(state, cx, page, width));
            parts.extend(chapters(state, cx, page_id, page));
        }
        ManageTab::Variants => parts.extend(variants(cx, page_id, page)),
        ManageTab::Info => parts.push(info(cx, details)),
    }
    if page.confirm == Some(Confirm::Media) {
        delete_dialog(cx, page_id, page);
    }

    let content = column(parts).gap(theme.spacing.md).width(width);
    scroll(cx).children(vec![
        column(vec![content])
            .align(Align::Start, Align::Center)
            .padding(Insets::uniform(PAD)),
    ])
}

/// A button that does nothing while the page is busy with a change.
fn act(
    cx: &mut Cx<State>,
    button: Button,
    busy: bool,
    action: impl FnMut(&mut State) + 'static,
) -> Element {
    let button = button.view(cx);
    match busy {
        true => button.disabled(true).opacity(0.5),
        false => button.on_tap(cx, action),
    }
}

fn quiet(label: impl Into<String>) -> Button {
    Button::new(label).variant(Variant::Secondary)
}

/// A field of a form under what it is.
fn labelled(cx: &Cx<State>, name: &str, field: Element) -> Element {
    column(vec![caption(cx, name), field]).gap(4.0)
}

fn choice(cx: &mut Cx<State>, name: &str, choice: &Choice, menu: Menu) -> Element {
    select(cx, &choice.labels, &choice.select, move |s: &mut State| {
        s.manage_menu(menu)
    })
    .a11y_label(name)
}

// ---- Details ---------------------------------------------------------------

/// The edit form.
fn edit(cx: &mut Cx<State>, page_id: u64, page: &ManagePage) -> Element {
    let theme = *cx.theme();
    let form = &page.form;
    let language = choice(cx, "Language", &form.language, Menu::Language)
        .on_change(cx, move |s: &mut State| s.manage_language_chosen(page_id))
        .width(280.0);
    let name = text_field(cx, &form.name, |s: &mut State| s.manage_input(Field::Name))
        .placeholder("Title")
        .a11y_label("Title");
    let description = text_area(cx, &form.description, |s: &mut State| {
        s.manage_input(Field::Description)
    })
    .placeholder("Description")
    .a11y_label("Description")
    .height(140.0);

    let mut choices = Vec::new();
    for (name, of, menu) in [
        ("Visibility", &form.visibility, Menu::Visibility),
        ("Audience", &form.audience, Menu::Audience),
        ("Projection", &form.projection, Menu::Projection),
        ("Stereo", &form.stereo, Menu::Stereo),
    ] {
        let menu = choice(cx, name, of, menu).width(196.0);
        choices.push(labelled(cx, name, menu));
    }

    let save = Button::new(if page.busy {
        "Saving…"
    } else {
        "Save changes"
    });
    let save = act(cx, save, page.busy, move |s: &mut State| {
        s.save_details(page_id)
    });
    let delete = Button::new("Delete video…").variant(Variant::Danger);
    let delete = act(cx, delete, page.busy, move |s: &mut State| {
        s.manage_confirm(page_id, Some(Confirm::Media))
    });

    column(vec![
        labelled(cx, "Written in", language),
        labelled(cx, "Title", name),
        labelled(cx, "Description", description),
        row(choices).gap(theme.spacing.md),
        row(vec![save, spacer(), delete]).align(Align::Start, Align::Center),
    ])
    .gap(theme.spacing.md)
}

fn delete_dialog(cx: &mut Cx<State>, page_id: u64, page: &ManagePage) {
    let theme = *cx.theme();
    let cancel = act(cx, quiet("Cancel"), page.busy, move |s: &mut State| {
        s.manage_confirm(page_id, None)
    });
    let delete = Button::new(if page.busy {
        "Deleting…"
    } else {
        "Delete video"
    })
    .variant(Variant::Danger);
    let delete = act(cx, delete, page.busy, move |s: &mut State| {
        s.delete_media(page_id)
    });
    let body = column(vec![
        paragraph(
            cx,
            "Are you sure you want to delete this video? This can't be undone.",
        ),
        panel(cx).children(vec![label(cx, page.name().to_owned()).bold().wrap()]),
    ])
    .gap(theme.spacing.md);
    dialog(cx, "Delete video", move |s: &mut State| {
        s.manage_confirm(page_id, None)
    })
    .children(vec![body])
    .actions(vec![cancel, delete])
    .width(420.0)
    .open(cx);
}

// ---- The video -------------------------------------------------------------

/// The video of the media, small, to stop where a thumbnail or a chapter
/// is wanted.
fn video(state: &State, cx: &mut Cx<State>, page: &ManagePage, width: f64) -> Element {
    let theme = *cx.theme();
    let source = page.source;
    let shape = match (page.media.width, page.media.height) {
        (w, h) if w > 0 && h > 0 => (f64::from(w) / f64::from(h)).clamp(0.5, 2.4),
        _ => 16.0 / 9.0,
    };
    let height = (width.min(480.0) / shape).round().min(300.0);
    let playback = state.manage_source(page).map(|p| (p, &p.playback));

    let mut layers = vec![Element::boxed(BoxStyle::filled(Color::BLACK))];
    let mut bar = Vec::new();
    match playback {
        Some((source_page, Playback::Playing(player))) => {
            let video = &player.video;
            layers.push(video_view(cx, video));
            if matches!(
                video.status(),
                VideoStatus::Loading | VideoStatus::Buffering
            ) {
                layers.push(column(vec![spinner(cx)]).align(Align::Center, Align::Center));
            }
            let length = video.duration().unwrap_or_default();
            let at = video.position();
            let played = source_page.scrub.unwrap_or(match length.is_zero() {
                true => 0.0,
                false => (at.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0),
            });
            let playing = video.is_playing() && video.status() != VideoStatus::Ended;
            let play = quiet(if playing { "Pause" } else { "Play" })
                .view(cx)
                .a11y_label(if playing {
                    "Pause the video"
                } else {
                    "Play the video"
                })
                .on_tap(cx, move |s: &mut State| s.toggle_play(source));
            bar.push(play);
            bar.push(caption(
                cx,
                format!(
                    "{} / {}",
                    time_text(length.as_secs_f64() * played),
                    format::duration(length.as_secs_f64())
                ),
            ));
            bar.push(
                slider(cx, played, move |s: &mut State, at| s.scrub(source, at))
                    .a11y_label("Position")
                    .grow(1.0),
            );
        }
        other => {
            let poster = [&page.media.poster, &page.media.thumbnail]
                .into_iter()
                .flatten()
                .find_map(|url| state.images.get(url));
            if let Some(poster) = poster {
                layers.push(image(&poster).fit(ImageFit::Contain).opacity(0.5));
            }
            let over = match other {
                _ if page.media.not_ready() => {
                    Element::text("The video isn't ready yet.", theme.font_size, Color::WHITE)
                }
                Some((_, Playback::Starting)) => spinner(cx),
                Some(_) => button(cx, "Load the video")
                    .on_tap(cx, move |s: &mut State| s.play(source, false)),
                None => Element::text(
                    "The video's page was closed.",
                    theme.font_size,
                    Color::WHITE,
                ),
            };
            layers.push(column(vec![over]).align(Align::Center, Align::Center));
            if let Some((_, Playback::Failed { message, .. })) = other {
                bar.push(caption(cx, message.clone()));
            }
        }
    }
    let picture = Element::layers(layers)
        .width((height * shape).round())
        .height(height)
        .radius(8.0)
        .clip();
    column(vec![
        row(vec![picture]).align(Align::Center, Align::Center),
        row(bar)
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center)
            .min_height(32.0),
    ])
    .gap(theme.spacing.sm)
}

/// A list of the page, or what stands for it while there is none.
fn listed<'a, T>(
    cx: &mut Cx<State>,
    list: &'a Option<Loadable<Vec<T>>>,
    none: &str,
) -> Result<&'a [T], Box<Element>> {
    match list {
        None | Some(Loadable::Loading) => Err(Box::new(row(vec![spinner(cx)]))),
        Some(Loadable::Failed(error)) => Err(Box::new(caption(cx, error.clone()))),
        Some(Loadable::Ready(list)) if list.is_empty() => Err(Box::new(caption(cx, none))),
        Some(Loadable::Ready(list)) => Ok(list),
    }
}

/// "Delete? Yes / No", in place of the button that asked.
fn confirm(
    cx: &mut Cx<State>,
    page_id: u64,
    busy: bool,
    what: &str,
    yes: impl FnMut(&mut State) + 'static,
) -> Element {
    let delete = Button::new("Yes").variant(Variant::Danger);
    let name = format!("Yes, delete {what}");
    row(vec![
        caption(cx, "Delete?"),
        act(cx, delete, busy, yes).a11y_label(name),
        act(cx, quiet("No"), busy, move |s: &mut State| {
            s.manage_confirm(page_id, None)
        }),
    ])
    .gap(6.0)
    .align(Align::Start, Align::Center)
}

// ---- Thumbnails ------------------------------------------------------------

fn thumbnails(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &ManagePage,
    details: &Details,
    width: f64,
) -> Vec<Element> {
    let theme = *cx.theme();
    let at = state.manage_position(page);
    let frame = match at {
        Some(at) => format!("Use the picture at {}", time_text(at.as_secs_f64())),
        None => "Use the current picture".to_owned(),
    };
    let frame = Button::new(frame)
        .view(cx)
        .a11y_label("Use the current picture");
    let frame = match (at, page.busy) {
        (Some(_), false) => frame.on_tap(cx, move |s: &mut State| s.create_preview(page_id)),
        _ => frame.disabled(true).opacity(0.5),
    };
    let upload = act(
        cx,
        quiet("Upload a picture…"),
        page.busy,
        move |s: &mut State| s.upload_preview(page_id),
    );
    let mut parts = vec![
        row(vec![frame, upload])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
        caption(
            cx,
            "Stop the video on the picture to use, or upload one. The video shows its first thumbnail.",
        ),
    ];
    let list = match listed(cx, &page.previews, "No thumbnails yet.") {
        Ok(list) => list,
        Err(instead) => {
            parts.push(*instead);
            return parts;
        }
    };
    let per_row = ((width + theme.spacing.md) / (THUMBNAIL + theme.spacing.md)).floor() as usize;
    for line in list.chunks(per_row.max(1)) {
        let cards = line
            .iter()
            .map(|preview| thumbnail(state, cx, page_id, page, details, preview))
            .collect();
        parts.push(
            row(cards)
                .gap(theme.spacing.md)
                .align(Align::Start, Align::Start),
        );
    }
    parts
}

fn thumbnail(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &ManagePage,
    details: &Details,
    preview: &Preview,
) -> Element {
    let theme = *cx.theme();
    let picture = preview
        .picture
        .as_deref()
        .and_then(|url| state.images.get(url));
    let picture = match picture {
        Some(picture) => image(&picture).fit(ImageFit::Cover),
        None => Element::boxed(BoxStyle::filled(theme.palette.surface)),
    }
    .width(THUMBNAIL)
    .height((THUMBNAIL * THUMBNAIL_ASPECT).round())
    .radius(6.0)
    .clip();
    let shown = details.default_preview.as_deref() == Some(preview.id.as_str());
    let about = match (shown, preview.size.is_empty()) {
        (true, true) => "Shown".to_owned(),
        (true, false) => format!("Shown · {}", preview.size),
        (false, _) => preview.size.clone(),
    };
    let id = preview.id.clone();
    let asked = page.confirm == Some(Confirm::Preview(id.clone()));
    // (The question takes the whole line under the picture.)
    let under = match asked {
        true => vec![confirm(cx, page_id, page.busy, "the thumbnail", move |s| {
            s.delete_preview(page_id, id.clone())
        })],
        false => vec![
            caption(cx, about),
            spacer(),
            act(
                cx,
                Button::new("Delete").variant(Variant::Ghost),
                page.busy,
                move |s: &mut State| s.manage_confirm(page_id, Some(Confirm::Preview(id.clone()))),
            )
            .a11y_label("Delete the thumbnail"),
        ],
    };
    column(vec![
        picture,
        row(under)
            .align(Align::Start, Align::Center)
            .min_height(36.0),
    ])
    .gap(4.0)
    .width(THUMBNAIL)
}

// ---- Chapters --------------------------------------------------------------

/// What a chapter's type is called.
fn chapter_type(kind: &str) -> &str {
    CHAPTER_TYPES
        .iter()
        .find(|t| t.0 == kind)
        .map_or(kind, |t| t.1)
}

/// The fields a chapter is written in: its time, its type, and its name
/// if that type has one.
fn chapter_fields(
    cx: &mut Cx<State>,
    draft: &ChapterDraft,
    (time, kind, name): (Field, Menu, Field),
    now: &str,
    submit: impl FnMut(&mut State) + Clone + 'static,
) -> Vec<Element> {
    let at = text_field(cx, &draft.time, move |s: &mut State| s.manage_input(time))
        .placeholder(now)
        .a11y_label("Time")
        .on_submit(cx, submit.clone())
        .width(96.0);
    let mut fields = vec![at, choice(cx, "Type", &draft.kind, kind).width(210.0)];
    if !draft.unnamed() {
        fields.push(
            text_field(cx, &draft.name, move |s: &mut State| s.manage_input(name))
                .placeholder("Chapter name (optional)")
                .a11y_label("Chapter name")
                .on_submit(cx, submit)
                .grow(1.0)
                .shrink(1.0),
        );
    }
    fields
}

fn chapters(state: &State, cx: &mut Cx<State>, page_id: u64, page: &ManagePage) -> Vec<Element> {
    let theme = *cx.theme();
    // A new one starts where the video stands, unless a time is written.
    let now = state
        .manage_position(page)
        .map_or("Time".to_owned(), |at| time_text(at.as_secs_f64().floor()));
    let draft = &page.new_chapter;
    let mut add = chapter_fields(
        cx,
        draft,
        (Field::ChapterTime, Menu::ChapterKind, Field::ChapterName),
        &now,
        move |s: &mut State| s.add_chapter(page_id, false),
    );
    if draft.unnamed() {
        // An opening or an ending, and the content going on after it.
        let after = quiet(format!("Add, content {} later", time_text(SKIP)));
        add.push(act(cx, after, page.busy, move |s: &mut State| {
            s.add_chapter(page_id, true)
        }));
        add.push(spacer());
    }
    add.push(act(
        cx,
        Button::new("Add chapter"),
        page.busy,
        move |s: &mut State| s.add_chapter(page_id, false),
    ));
    let mut parts = vec![
        row(add)
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center),
        caption(
            cx,
            "A chapter starts at the time written (1:23), or with none where the video stands.",
        ),
    ];
    match listed(cx, &page.chapters, "No chapters yet.") {
        Ok(list) => parts.extend(list.iter().map(|c| chapter(cx, page_id, page, c))),
        Err(instead) => parts.push(*instead),
    }
    parts
}

fn chapter(cx: &mut Cx<State>, page_id: u64, page: &ManagePage, chapter: &Chapter) -> Element {
    let theme = *cx.theme();
    let at = time_text(chapter.position);
    let line = |items: Vec<Element>| {
        row(items)
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center)
            .min_height(36.0)
    };
    if let Some((id, draft)) = &page.edited_chapter
        && *id == chapter.id
    {
        let mut fields = chapter_fields(
            cx,
            draft,
            (
                Field::EditedChapterTime,
                Menu::EditedChapterKind,
                Field::EditedChapterName,
            ),
            &at,
            move |s: &mut State| s.save_chapter(page_id),
        );
        if draft.unnamed() {
            fields.push(spacer());
        }
        fields.push(act(
            cx,
            Button::new("Save"),
            page.busy,
            move |s: &mut State| s.save_chapter(page_id),
        ));
        fields.push(act(cx, quiet("Cancel"), page.busy, move |s: &mut State| {
            s.edit_chapter(page_id, None)
        }));
        return line(fields);
    }

    let position = chapter.position;
    let time = label(cx, at.clone()).bold().width(96.0);
    let time = link(time, format!("Go to {at}"))
        .on_tap(cx, move |s: &mut State| s.manage_seek(page_id, position));
    let mut items = vec![time, caption(cx, chapter_type(&chapter.kind)).width(210.0)];
    items.push(
        label(cx, chapter.name.clone())
            .ellipsis(Ellipsis::End)
            .grow(1.0)
            .shrink(1.0),
    );
    let id = chapter.id.clone();
    if page.confirm == Some(Confirm::Chapter(id.clone())) {
        let what = format!("the chapter at {at}");
        items.push(confirm(cx, page_id, page.busy, &what, move |s| {
            s.delete_chapter(page_id, id.clone())
        }));
        return line(items);
    }
    let edited = id.clone();
    let ghost = |label: &str| Button::new(label).variant(Variant::Ghost);
    items.push(
        act(cx, ghost("Edit"), page.busy, move |s: &mut State| {
            s.edit_chapter(page_id, Some(edited.clone()))
        })
        .a11y_label(format!("Edit the chapter at {at}")),
    );
    items.push(
        act(cx, ghost("Delete"), page.busy, move |s: &mut State| {
            s.manage_confirm(page_id, Some(Confirm::Chapter(id.clone())))
        })
        .a11y_label(format!("Delete the chapter at {at}")),
    );
    line(items)
}

// ---- Variants --------------------------------------------------------------

fn variants(cx: &mut Cx<State>, page_id: u64, page: &ManagePage) -> Vec<Element> {
    match listed(cx, &page.variants, "No variants for this video.") {
        Ok(list) => list.iter().map(|v| variant(cx, page_id, page, v)).collect(),
        Err(instead) => vec![*instead],
    }
}

/// A variant: the files it was made from, and its streams, each with
/// whether it is served and a title the owner can give it.
fn variant(
    cx: &mut Cx<State>,
    page_id: u64,
    page: &ManagePage,
    variant: &manage::Variant,
) -> Element {
    let theme = *cx.theme();
    let created = format::ago(format::now(), variant.created);
    let mut lines = vec![
        row(vec![
            label(cx, "Variant").bold(),
            caption(
                cx,
                match created.is_empty() {
                    true => String::new(),
                    false => format!("made {created}"),
                },
            ),
        ])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center),
        caption(cx, "Sources"),
    ];
    if variant.sources.is_empty() {
        lines.push(label(cx, "No sources."));
    }
    for source in &variant.sources {
        let mut line = vec![label(cx, source.filename.clone()).selectable()];
        if source.blocked {
            line.push(Element::text(
                "Blocked",
                theme.typography.caption,
                theme.palette.danger,
            ));
        }
        lines.push(
            row(line)
                .gap(theme.spacing.sm)
                .align(Align::Start, Align::Center),
        );
    }
    lines.push(caption(cx, "Streams"));
    if variant.streams.is_empty() {
        lines.push(label(cx, "No streams."));
    }
    for stream in &variant.streams {
        let ids = (variant.id.clone(), stream.id.clone());
        let mut line = vec![caption(cx, stream.kind.clone()).width(64.0)];
        if page.edited_stream.as_ref() == Some(&ids) {
            line.push(
                text_field(cx, &page.stream_title, |s: &mut State| {
                    s.manage_input(Field::StreamTitle)
                })
                .placeholder("Stream title")
                .a11y_label("Stream title")
                .on_submit(cx, move |s: &mut State| s.save_stream(page_id))
                .grow(1.0)
                .shrink(1.0),
            );
            line.push(act(
                cx,
                Button::new("Save"),
                page.busy,
                move |s: &mut State| s.save_stream(page_id),
            ));
            line.push(act(cx, quiet("Cancel"), page.busy, move |s: &mut State| {
                s.edit_stream(page_id, None)
            }));
        } else {
            let mut name = stream.label().to_owned();
            if !stream.language.is_empty() {
                name = format!("{name} ({})", stream.language);
            }
            line.push(label(cx, name.clone()).ellipsis(Ellipsis::End));
            line.push(caption(cx, stream.param.clone()));
            line.push(spacer());
            line.push(caption(
                cx,
                if stream.enabled {
                    "Enabled"
                } else {
                    "Disabled"
                },
            ));
            let rename = Button::new("Rename").variant(Variant::Ghost);
            line.push(
                act(cx, rename, page.busy, move |s: &mut State| {
                    s.edit_stream(page_id, Some(ids.clone()))
                })
                .a11y_label(format!("Rename the {} stream {name}", stream.kind)),
            );
        }
        lines.push(
            row(line)
                .gap(theme.spacing.sm)
                .align(Align::Start, Align::Center)
                .min_height(36.0),
        );
    }
    panel(cx).children(vec![column(lines).gap(6.0)])
}

// ---- Info ------------------------------------------------------------------

/// What the platform keeps about the media.
fn info(cx: &mut Cx<State>, details: &Details) -> Element {
    let theme = *cx.theme();
    let status = match details.status.as_str() {
        "valid" => "Ready".to_owned(),
        "preparing" => "Being prepared".to_owned(),
        "" => "Unknown".to_owned(),
        other => other.to_owned(),
    };
    let date = |at: i64| match format::ago(format::now(), at) {
        ago if ago.is_empty() => "Never".to_owned(),
        ago => ago,
    };
    let size = match (details.width, details.height) {
        (0, _) | (_, 0) => "Unknown".to_owned(),
        (w, h) => format!("{w}x{h}"),
    };
    let mut lines = vec![
        ("Status", status),
        ("Picture", size),
        ("Length", format::duration(details.duration)),
        ("Views", details.views.to_string()),
        ("Uploaded", date(details.created)),
        ("Published", date(details.published)),
        ("Visibility", details.visibility.clone()),
        ("Audience", details.audience.clone()),
        ("License", details.license.clone()),
        ("Comments", details.comments.clone()),
        (
            "Regions",
            match details.region.as_str() {
                "*" => "Everywhere".to_owned(),
                other => other.to_owned(),
            },
        ),
        ("Key", details.key.clone()),
        ("Id", details.id.clone()),
    ];
    if let Some(link) = &details.short_link {
        lines.push(("Short link", link.clone()));
    }
    let lines = lines
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| {
            row(vec![
                caption(cx, name).width(110.0),
                label(cx, value).selectable(),
            ])
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center)
        })
        .collect();
    panel(cx).children(vec![column(lines).gap(6.0)])
}
