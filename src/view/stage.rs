//! Where a media plays: its picture, what stands over it while it isn't
//! playing (a wait, a problem and the way out of it), and under it the
//! controls.
//!
//! The picture draws itself as frames come. The rest is drawn from the
//! video's state each time the player says it changed.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use stipple::prelude::*;
use stipple::video::{VideoStatus, video_view};

use crate::api::Media;
use crate::app::{MediaPage, Playback, State, VIDEO};
use crate::format;
use crate::player::Player;

/// The height of the bar of controls.
pub const BAR: f64 = 44.0;
const BAR_COLOR: Color = Color::rgb(12, 12, 14);

/// The pictures on the controls.
pub struct Icons {
    play: Arc<Svg>,
    pause: Arc<Svg>,
    sound: Arc<Svg>,
    muted: Arc<Svg>,
    enlarge: Arc<Svg>,
    reduce: Arc<Svg>,
}

impl Icons {
    pub fn new() -> Self {
        // (Every shape says its own paint: the renderer doesn't hand a
        // parent's down.)
        let icon = |shapes: &str| {
            let doc = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{shapes}</svg>"#
            );
            Arc::new(Svg::parse(doc.as_bytes()).expect("the icons are SVGs"))
        };
        let solid = |d: &str| format!(r##"<path d="{d}" fill="#ffffff"/>"##);
        let line = |d: &str| {
            format!(
                r##"<path d="{d}" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"##
            )
        };
        let speaker = solid("M2.5 9v6h4l5.5 4.5v-15L6.5 9z");
        Icons {
            play: icon(&solid("M7 4v16l13-8z")),
            pause: icon(&solid("M6 4.5h4.5v15H6zM13.5 4.5H18v15h-4.5z")),
            sound: icon(&(speaker.clone() + &line("M15.5 9q2.2 3 0 6M18.5 6q4.4 6 0 12"))),
            muted: icon(&(speaker + &line("M16 9.5l5 5M21 9.5l-5 5"))),
            enlarge: icon(&line("M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5")),
            reduce: icon(&line("M9 4v5H4M15 4v5h5M20 15h-5v5M4 15h5v5")),
        }
    }
}

/// A control that is a picture: `name` is what it does.
fn icon_button(icon: &Arc<Svg>, name: &str) -> Element {
    row(vec![svg(icon).width(22.0).height(22.0)])
        .align(Align::Center, Align::Center)
        .width(36.0)
        .height(36.0)
        .radius(8.0)
        .role(Role::Button)
        .a11y_label(name)
        .cursor(CursorIcon::Pointer)
        .hovered(|el| el.fill(Color::rgba(255, 255, 255, 36)))
}

/// The stage of `page` with its controls: of `size`, or filling what it
/// is put in.
pub fn stage(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &MediaPage,
    media: Option<&Media>,
    size: Option<Size>,
) -> Element {
    let player = page.player();
    let window = cx.window_info();
    // The bar's room is kept before there is a player, so that nothing
    // moves when it comes.
    let picture_height = size.unwrap_or(cx.window_size()).height - BAR;
    let pixels = (picture_height * window.scale.get()).round().max(1.0) as u32;
    state.stage_pixels.store(pixels, Ordering::Relaxed);

    // The picture is one control, to press; what stands over it (a wait, a
    // problem, the stats, a way past the opening) are its neighbours, laid
    // above it, each a control of its own to the pointer and to a screen
    // reader alike.
    let mut picture = vec![Element::boxed(BoxStyle::filled(Color::BLACK))];
    let over = match &page.playback {
        Playback::Playing(player) => {
            player.set_box_height(pixels);
            picture.push(video_view(cx, &player.video));
            match (player.error(), player.video.status()) {
                (Some(error), _) => Some(problem(cx, &error, "Try again", page_id, false)),
                (_, VideoStatus::Failed(e)) => {
                    Some(problem(cx, &e.to_string(), "Try again", page_id, false))
                }
                (_, VideoStatus::Loading | VideoStatus::Buffering) => Some(spinner(cx)),
                _ => None,
            }
        }
        other => {
            // The card's picture stands in while the larger one loads.
            let poster = media
                .into_iter()
                .flat_map(|m| [&m.poster, &m.thumbnail])
                .flatten()
                .find_map(|url| state.images.get(url));
            if let Some(poster) = poster {
                picture.push(image(&poster).fit(ImageFit::Contain).opacity(0.5));
            }
            Some(match other {
                Playback::Starting => spinner(cx),
                Playback::Failed {
                    message,
                    adults_only: true,
                } => problem(cx, message, "I'm 18 or older: play", page_id, true),
                Playback::Failed { message, .. } => {
                    problem(cx, message, "Try again", page_id, false)
                }
                _ => button(cx, "Play").on_tap(cx, move |s: &mut State| s.play(page_id, false)),
            })
        }
    };
    let mut picture = Element::layers(picture);
    if player.is_some() {
        picture = picture
            .key(VIDEO)
            .a11y_label("Video")
            .on_tap(cx, move |s: &mut State| s.toggle_play(page_id))
            .context_menu(
                cx,
                Menu::new("").item(
                    MenuItem::new("Stats for nerds", move |s: &mut State| {
                        s.toggle_stats(page_id)
                    })
                    .checked(page.stats),
                ),
            )
            .on_key(cx, move |s: &mut State, key: &KeyInput| match key {
                KeyInput::Text(t) if t == " " || t == "k" => s.toggle_play(page_id),
                KeyInput::Text(t) if t == "m" => s.toggle_mute(),
                KeyInput::Text(t) if t == "f" => s.toggle_fullscreen(),
                KeyInput::Text(t) if t == "c" => s.toggle_subtitles(page_id),
                KeyInput::Escape => s.set_fullscreen(false),
                KeyInput::Left => s.seek_by(page_id, -5.0),
                KeyInput::Right => s.seek_by(page_id, 5.0),
                KeyInput::Up => s.set_volume(s.volume + 0.05),
                KeyInput::Down => s.set_volume(s.volume - 0.05),
                _ => {}
            });
    }
    let mut layers = vec![picture];
    if let Some(over) = over {
        layers.push(column(vec![over]).align(Align::Center, Align::Center));
    }
    if page.stats && player.is_some() {
        layers.push(stats(state, cx, page_id));
    }
    let picture = match size {
        Some(_) => Element::layers(layers).height(picture_height),
        None => Element::layers(layers).grow(1.0),
    };

    let bar = match player {
        Some(player) => controls(state, cx, page_id, page, player),
        None => Element::boxed(BoxStyle::filled(BAR_COLOR)).height(BAR),
    };
    match size {
        Some(size) => column(vec![picture, bar])
            .width(size.width)
            .height(size.height),
        None => column(vec![picture, bar]).grow(1.0),
    }
}

/// The playback's details, in a corner of the picture.
fn stats(state: &State, cx: &mut Cx<State>, page_id: u64) -> Element {
    let theme = *cx.theme();
    let line = |name: &str, value: String| {
        row(vec![
            Element::text(
                name,
                theme.typography.caption,
                Color::rgba(255, 255, 255, 170),
            )
            .width(104.0),
            Element::text(value, theme.typography.caption, Color::WHITE),
        ])
        .gap(theme.spacing.sm)
    };
    let mut lines: Vec<Element> = state
        .stats(page_id)
        .into_iter()
        .map(|(name, value)| line(name, value))
        .collect();
    lines.push(
        row(vec![
            Button::new("Copy")
                .variant(Variant::Ghost)
                .view(cx)
                .a11y_label("Copy the stats")
                .on_tap(cx, move |s: &mut State| s.copy_stats(page_id)),
            Button::new("Close")
                .variant(Variant::Ghost)
                .view(cx)
                .a11y_label("Close the stats")
                .on_tap(cx, move |s: &mut State| s.toggle_stats(page_id)),
        ])
        .gap(theme.spacing.sm),
    );
    let panel = column(lines)
        .gap(3.0)
        .padding(Insets::uniform(theme.spacing.md))
        .fill(Color::rgba(0, 0, 0, 190))
        .radius(8.0)
        // A click on it isn't one on the picture under it; and it is a
        // group of what it holds, not one button named by its first line.
        .on_tap(cx, |_: &mut State| {})
        .role(Role::Group)
        .a11y_label("Stats for nerds");
    column(vec![panel])
        .align(Align::Start, Align::Start)
        .padding(Insets::uniform(theme.spacing.md))
}

/// What went wrong, and a button that may put it right.
fn problem(cx: &mut Cx<State>, why: &str, way: &str, page_id: u64, adult: bool) -> Element {
    let theme = *cx.theme();
    let why = Element::text(why, theme.font_size, Color::WHITE)
        .wrap()
        .max_width(420.0);
    let way = button(cx, way).on_tap(cx, move |s: &mut State| s.play(page_id, adult));
    column(vec![why, way])
        .gap(theme.spacing.md)
        .align(Align::Center, Align::Center)
        .padding(Insets::uniform(theme.spacing.md))
        .fill(Color::rgba(0, 0, 0, 170))
        .radius(12.0)
}

fn fraction(at: Duration, length: Duration) -> f64 {
    if length.is_zero() {
        0.0
    } else {
        (at.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0)
    }
}

/// The bar under the picture: play, where it is, the seek bar, the sound,
/// the quality, the whole screen.
fn controls(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &MediaPage,
    player: &Player,
) -> Element {
    let theme = *cx.theme();
    let icons = &state.icons;
    let video = &player.video;
    let length = video.duration().unwrap_or_default();
    let position = video.position();
    // A drag shows where it stands before the video is there.
    let played = page.scrub.unwrap_or_else(|| fraction(position, length));
    let buffered = fraction(video.buffered(), length);

    let play = if video.is_playing() && video.status() != VideoStatus::Ended {
        icon_button(&icons.pause, "Pause")
    } else {
        icon_button(&icons.play, "Play")
    }
    .on_tap(cx, move |s: &mut State| s.toggle_play(page_id));

    let time = Element::text(
        format!(
            "{} / {}",
            format::duration(length.as_secs_f64() * played),
            format::duration(length.as_secs_f64())
        ),
        theme.typography.caption,
        Color::WHITE,
    );

    let sound = if state.muted || state.volume == 0.0 {
        icon_button(&icons.muted, "Unmute")
    } else {
        icon_button(&icons.sound, "Mute")
    }
    .on_tap(cx, State::toggle_mute);
    let volume = if state.muted { 0.0 } else { state.volume };
    let volume = slider(cx, volume, |s: &mut State, v| s.set_volume(v))
        .width(84.0)
        .a11y_label(format!("Volume, {}%", (volume * 100.0).round()));

    // "Auto" says what it settled on.
    let renditions = player.renditions();
    let auto = match (page.quality.selected(), player.playing()) {
        (Some(0) | None, Some(i)) => format!("Auto ({})", renditions[i]),
        _ => "Auto".to_owned(),
    };
    let choices: Vec<String> = std::iter::once(auto).chain(renditions).collect();
    let quality = select(cx, &choices, &page.quality, |s: &mut State| {
        s.quality_menu()
    })
    .on_change(cx, move |s: &mut State| s.quality_chosen(page_id))
    .width(176.0);

    // Only where the media has some.
    let subtitles = (!page.subtitles.is_empty()).then(|| {
        let choices: Vec<String> = std::iter::once("Subtitles off".to_owned())
            .chain(page.subtitles.iter().map(|track| track.label()))
            .collect();
        select(cx, &choices, &page.subtitle, |s: &mut State| {
            s.subtitle_menu()
        })
        .on_change(cx, move |s: &mut State| s.subtitle_chosen(page_id))
        .width(150.0)
        .a11y_label("Subtitles")
    });

    let screen = if state.fullscreen {
        icon_button(&icons.reduce, "Leave full screen")
    } else {
        icon_button(&icons.enlarge, "Full screen")
    }
    .on_tap(cx, State::toggle_fullscreen);

    let mut parts = vec![
        play,
        time,
        seek_bar(cx, page_id, played, buffered),
        sound,
        volume,
    ];
    parts.extend(subtitles);
    parts.extend([quality, screen]);
    row(parts)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .padding(Insets::symmetric(theme.spacing.sm, 0.0))
        .height(BAR)
        .fill(BAR_COLOR)
}

/// The seek bar: how much has played over how much is fetched. A press or
/// a drag moves the video.
fn seek_bar(cx: &mut Cx<State>, page_id: u64, played: f64, buffered: f64) -> Element {
    const THICKNESS: f64 = 6.0;
    let theme = *cx.theme();
    let part = |color: Color, of: f64| {
        row(vec![
            Element::boxed(BoxStyle::filled(color))
                .grow(of)
                .height(THICKNESS),
            spacer().grow(1.0 - of),
        ])
    };
    let track = Element::layers(vec![
        Element::boxed(BoxStyle::filled(Color::rgba(255, 255, 255, 46))),
        part(Color::rgba(255, 255, 255, 92), buffered.max(played)),
        part(theme.palette.primary, played),
    ])
    .height(THICKNESS)
    .radius(THICKNESS / 2.0)
    .clip();
    // A taller box around the thin track, to press.
    column(vec![track])
        .align(Align::Center, Align::Stretch)
        .height(28.0)
        .grow(1.0)
        .role(Role::Slider)
        .a11y_label("Position")
        .cursor(CursorIcon::Pointer)
        .on_drag(cx, move |s: &mut State, at| s.scrub(page_id, at))
}
