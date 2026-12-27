//! Where a media plays: its picture, what stands over it while it isn't
//! playing (a wait, a problem and the way out of it), and under it the
//! controls.
//!
//! The picture draws itself as frames come. The rest is drawn from the
//! video's state each time the player says it changed.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use stipple::core::{PointerEvent, PointerEventKind};
use stipple::prelude::*;
use stipple::video::{VideoStatus, video_view};

use crate::api::Media;
use crate::api::manage::Chapter;
use crate::app::{Hover, MediaPage, Pane, Playback, State, VIDEO};
use crate::format;
use crate::player::{Player, RATES, rate_label};
use crate::timeline::{self, Skip};

/// The height of what is under the picture: the seek bar, and the
/// controls under it.
pub const BAR: f64 = SEEK + CONTROLS;
const SEEK: f64 = 20.0;
const CONTROLS: f64 = 44.0;
const BAR_COLOR: Color = Color::rgb(12, 12, 14);

/// The pictures on the controls.
pub struct Icons {
    play: Arc<Svg>,
    pause: Arc<Svg>,
    sound: Arc<Svg>,
    muted: Arc<Svg>,
    enlarge: Arc<Svg>,
    reduce: Arc<Svg>,
    menus: Arc<Svg>,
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
            // Three sliders, each with its knob.
            menus: icon(&line("M4 7h16M4 12h16M4 17h16M15 4.5v5M8 9.5v5M16 14.5v5")),
        }
    }
}

/// A control that is a picture: `name` is what it does.
fn icon_button(icon: &Arc<Svg>, name: &str) -> Element {
    row(vec![svg(icon).width(22.0).height(22.0)])
        .align(Align::Center, Align::Center)
        .width(BUTTON)
        .height(BUTTON)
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
            // The preview pictures are fetched as the video starts, to be
            // there when the pointer comes to the seek bar.
            if let Some(sprites) = &page.sprites {
                state.images.get(&sprites.image);
            }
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
            .on_tap(cx, move |s: &mut State| s.picture_pressed(page_id))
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
                KeyInput::Text(t) if t == "a" => s.next_audio(page_id),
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
    if let Some(skip) = state.skip_offered(page_id) {
        layers.push(skip_button(cx, page_id, skip));
    }
    // The menus there are, and how the bar holds them: where it has no
    // room for them apart, the one button's are over the picture's corner.
    let width = size.unwrap_or(cx.window_size()).width;
    let menus = player.map(|player| menus(page, player));
    let menus = menus.unwrap_or_default();
    let fit = fit(
        width - 2.0 * cx.theme().spacing.sm,
        cx.theme().spacing.sm,
        time_width(player),
        &menus.iter().map(|menu| menu.width).collect::<Vec<_>>(),
    );
    if let Some(shown) = page.folded.filter(|_| !fit.apart && player.is_some()) {
        layers.push(pane(cx, page_id, &menus, shown, picture_height));
    }
    let picture = match size {
        Some(_) => Element::layers(layers).height(picture_height),
        None => Element::layers(layers).grow(1.0),
    };

    let bar = match player {
        Some(player) => controls(state, cx, page_id, page, player, menus, fit),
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

/// The way past an opening or an ending, in the picture's corner.
fn skip_button(cx: &mut Cx<State>, page_id: u64, skip: Skip) -> Element {
    let theme = *cx.theme();
    let button = Button::new(skip.label())
        .variant(Variant::Secondary)
        .view(cx)
        .on_tap(cx, move |s: &mut State| s.skip(page_id));
    column(vec![row(vec![spacer(), button])])
        .align(Align::End, Align::Stretch)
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

/// The width of the volume's slider, and of a button of the bar.
const VOLUME: f64 = 84.0;
const BUTTON: f64 = 36.0;

/// How the controls share a bar: see [`fit`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    /// The volume's slider is there (its button and the keys do without),
    /// and the chapter's name.
    slider: bool,
    /// The menus stand apart, each as wide as it would like; else one
    /// button opens them all.
    apart: bool,
    /// The time says how long the video is, after where it is.
    length: bool,
}

/// How the controls share a bar with `room` across, its parts `gap`
/// apart, whose time is `time` wide and whose menus would like to be
/// `menus` wide. A bar too narrow for all loses the slider first; then its
/// menus fold into one button (a menu can't be narrower than what it
/// says), which may leave room for the slider again; and the narrowest
/// says only where the video is, not how long.
fn fit(room: f64, gap: f64, time: f64, menus: &[f64]) -> Fit {
    // The buttons (play, sound, whole screen) and the time.
    let fixed = 3.0 * BUTTON + time;
    // (The gaps: between the fixed parts, the space that pushes the rest
    // to the right, and each menu.)
    let left = room - fixed - gap * (4.0 + menus.len() as f64);
    let wanted: f64 = menus.iter().sum();
    if wanted <= left {
        return Fit {
            slider: wanted + VOLUME + gap <= left,
            apart: true,
            length: true,
        };
    }
    let left = room - fixed - BUTTON - gap * 5.0;
    Fit {
        slider: VOLUME + gap <= left,
        apart: false,
        length: left >= 0.0,
    }
}

/// About how wide the time of `player`'s video is on the bar, where it is
/// and how long: the bar is shared out before anything is laid out.
fn time_width(player: Option<&Player>) -> f64 {
    let length = player.and_then(|player| player.video.duration());
    let length = format::duration(length.unwrap_or_default().as_secs_f64());
    // (Twice its length and what stands between, in digits of the
    // caption's size.)
    (2 * length.chars().count() + 3) as f64 * 7.0
}

/// One of the menus of the controls: which, what it is called, its
/// choices and the one chosen, and how wide it would like to be on the bar.
struct Choices {
    pane: Pane,
    name: &'static str,
    choices: Vec<String>,
    chosen: Option<usize>,
    width: f64,
}

impl Choices {
    /// What is chosen, as the menu says it.
    fn said(&self) -> &str {
        let chosen = self.chosen.and_then(|i| self.choices.get(i));
        chosen.map_or("\u{2014}", String::as_str)
    }
}

/// The menus `page`'s video has: its sounds where the stream has several,
/// its subtitles where the media has some, the speed and the quality.
fn menus(page: &MediaPage, player: &Player) -> Vec<Choices> {
    let mut menus = Vec::new();
    let sounds = player.sounds();
    if sounds.len() > 1 {
        menus.push(Choices {
            pane: Pane::Audio,
            name: "Audio",
            choices: sounds
                .iter()
                .enumerate()
                .map(|(place, sound)| sound.label(place))
                .collect(),
            chosen: page.audio.selected(),
            width: 150.0,
        });
    }
    if !page.subtitles.is_empty() {
        menus.push(Choices {
            pane: Pane::Subtitles,
            name: "Subtitles",
            choices: std::iter::once("Subtitles off".to_owned())
                .chain(page.subtitles.iter().map(|track| track.label()))
                .collect(),
            chosen: page.subtitle.selected(),
            width: 150.0,
        });
    }
    menus.push(Choices {
        pane: Pane::Speed,
        name: "Speed",
        choices: RATES.iter().map(|rate| rate_label(*rate)).collect(),
        chosen: page.speed.selected(),
        width: 92.0,
    });
    // "Auto" says what it settled on.
    let renditions = player.renditions();
    let auto = match (page.quality.selected(), player.playing()) {
        (Some(0) | None, Some(i)) => format!("Auto ({})", renditions[i]),
        _ => "Auto".to_owned(),
    };
    menus.push(Choices {
        pane: Pane::Quality,
        name: "Quality",
        choices: std::iter::once(auto).chain(renditions).collect(),
        chosen: page.quality.selected(),
        width: 176.0,
    });
    menus
}

/// A menu of the bar, `width` wide. Stipple's select neither shortens nor
/// clips what it says when that is wider than it is (a long name of a
/// sound or of subtitles would run over the controls beside it): it is
/// clipped, under a face of its own look that says the same, shortened.
fn menu(cx: &mut Cx<State>, page_id: u64, page: &MediaPage, menu: &Choices) -> Element {
    let theme = *cx.theme();
    let choices = &menu.choices;
    let select = match menu.pane {
        Pane::Audio => select(cx, choices, &page.audio, |s: &mut State| s.audio_menu())
            .on_change(cx, move |s: &mut State| s.audio_chosen(page_id)),
        Pane::Subtitles => select(cx, choices, &page.subtitle, |s: &mut State| {
            s.subtitle_menu()
        })
        .on_change(cx, move |s: &mut State| s.subtitle_chosen(page_id)),
        Pane::Speed => select(cx, choices, &page.speed, |s: &mut State| s.speed_menu())
            .on_change(cx, move |s: &mut State| s.speed_chosen(page_id)),
        Pane::Quality | Pane::Menus => {
            select(cx, choices, &page.quality, |s: &mut State| s.quality_menu())
                .on_change(cx, move |s: &mut State| s.quality_chosen(page_id))
        }
    }
    .a11y_label(menu.name);
    let palette = theme.palette;
    let face = row(vec![
        Element::text(menu.said(), theme.typography.body, palette.text)
            .ellipsis(Ellipsis::End)
            .shrink(1.0),
        spacer(),
        Element::text("\u{25BE}", theme.typography.body, palette.text_muted),
    ])
    .fill(palette.surface)
    .border(palette.border, 1.0)
    .radius(theme.radius)
    .padding(Insets::symmetric(theme.spacing.md, theme.spacing.sm))
    .gap(theme.spacing.sm)
    // (The pointer is the select's, through it.)
    .hit_through();
    Element::layers(vec![select.width(menu.width).clip(), face]).width(menu.width)
}

/// The menus of a bar too narrow to hold them, over the picture's corner:
/// each with what is chosen in it, or (`shown`) the choices of one. No
/// higher than the picture (`height`): a long list scrolls.
fn pane(cx: &mut Cx<State>, page_id: u64, menus: &[Choices], shown: Pane, height: f64) -> Element {
    const ROW: f64 = 30.0;
    let theme = *cx.theme();
    let margin = theme.spacing.sm;
    let text = |text: &str, color: Color| Element::text(text, theme.typography.body, color);
    let line = |parts: Vec<Element>| {
        row(parts)
            .gap(theme.spacing.sm)
            .align(Align::Start, Align::Center)
            .height(ROW)
            .padding(Insets::symmetric(theme.spacing.md, 0.0))
            .radius(6.0)
            .cursor(CursorIcon::Pointer)
            .hovered(|el| el.fill(Color::rgba(255, 255, 255, 36)))
    };
    let quiet = Color::rgba(255, 255, 255, 170);
    let rows: Vec<Element> = match menus.iter().find(|menu| menu.pane == shown) {
        // One menu: the way back to them all, and its choices.
        Some(menu) => {
            let back = line(vec![
                text("\u{2039}", quiet),
                text(menu.name, Color::WHITE).bold(),
            ])
            .role(Role::Button)
            .a11y_label("All settings")
            .on_tap(cx, move |s: &mut State| {
                s.show_pane(page_id, Some(Pane::Menus))
            });
            let pane = menu.pane;
            let choices = menu.choices.iter().enumerate().map(|(i, choice)| {
                let mark = match menu.chosen == Some(i) {
                    true => "\u{2713}",
                    false => "",
                };
                line(vec![
                    text(mark, Color::WHITE).width(14.0),
                    text(choice, Color::WHITE)
                        .ellipsis(Ellipsis::End)
                        .shrink(1.0),
                ])
                .role(Role::ListItem)
                .a11y_label(choice.clone())
                .selected(menu.chosen == Some(i))
                .on_tap(cx, move |s: &mut State| s.pane_chosen(page_id, pane, i))
            });
            std::iter::once(back)
                .chain(choices.collect::<Vec<_>>())
                .collect()
        }
        // All of them, each with what it says.
        None => menus
            .iter()
            .map(|menu| {
                let pane = menu.pane;
                line(vec![
                    text(menu.name, Color::WHITE),
                    spacer(),
                    text(menu.said(), quiet).ellipsis(Ellipsis::End).shrink(1.0),
                    text("\u{203A}", quiet),
                ])
                .role(Role::Button)
                .a11y_label(format!("{}: {}", menu.name, menu.said()))
                .on_tap(cx, move |s: &mut State| s.show_pane(page_id, Some(pane)))
            })
            .collect(),
    };
    let panel = scroll(cx)
        .children(vec![column(rows).padding(Insets::uniform(4.0))])
        .width(232.0)
        .max_height((height - 2.0 * margin).max(ROW))
        .fill(Color::rgba(16, 16, 20, 240))
        .radius(8.0)
        .clip()
        // (A click on it isn't one on the picture under it.)
        .on_tap(cx, |_: &mut State| {})
        .role(Role::Group)
        .a11y_label("Playback settings");
    column(vec![row(vec![spacer(), panel])])
        .align(Align::End, Align::Stretch)
        .padding(Insets::uniform(margin))
}

/// What is under the picture: the seek bar, and under it play, where it
/// is and in which chapter, the sound, the subtitles, the quality, the
/// whole screen.
fn controls(
    state: &State,
    cx: &mut Cx<State>,
    page_id: u64,
    page: &MediaPage,
    player: &Player,
    menus: Vec<Choices>,
    fit: Fit,
) -> Element {
    let theme = *cx.theme();
    let icons = &state.icons;
    let video = &player.video;
    let length = video.duration().unwrap_or_default();
    let position = video.position();
    // A drag shows where it stands before the video is there.
    let played = page.scrub.unwrap_or_else(|| fraction(position, length));
    let buffered = fraction(video.buffered(), length);
    let at = length.as_secs_f64() * played;

    let play = if video.is_playing() && video.status() != VideoStatus::Ended {
        icon_button(&icons.pause, "Pause")
    } else {
        icon_button(&icons.play, "Play")
    }
    .on_tap(cx, move |s: &mut State| s.toggle_play(page_id));

    let time = match fit.length {
        true => format!(
            "{} / {}",
            format::duration(at),
            format::duration(length.as_secs_f64())
        ),
        false => format::duration(at),
    };
    let time = Element::text(time, theme.typography.caption, Color::WHITE);
    // The chapter it is in, after the time.
    let chapter = timeline::current(&page.chapters, at).map(|i| {
        Element::text(
            format!("•  {}", timeline::label(&page.chapters[i])),
            theme.typography.caption,
            Color::WHITE,
        )
        .ellipsis(Ellipsis::End)
        .max_width(260.0)
        .shrink(1.0)
    });

    let sound = if state.muted || state.volume == 0.0 {
        icon_button(&icons.muted, "Unmute")
    } else {
        icon_button(&icons.sound, "Mute")
    }
    .on_tap(cx, State::toggle_mute);
    let volume = if state.muted { 0.0 } else { state.volume };
    let volume = slider(cx, volume, |s: &mut State, v| s.set_volume(v))
        .width(VOLUME)
        .a11y_label(format!("Volume, {}%", (volume * 100.0).round()));

    let screen = if state.fullscreen {
        icon_button(&icons.reduce, "Leave full screen")
    } else {
        icon_button(&icons.enlarge, "Full screen")
    }
    .on_tap(cx, State::toggle_fullscreen);

    let mut parts = vec![play, time];
    // (A bar that narrow has no room to name the chapter either.)
    parts.extend(chapter.filter(|_| fit.slider));
    parts.extend([spacer(), sound]);
    parts.extend(fit.slider.then_some(volume));
    match fit.apart {
        true => {
            for choices in &menus {
                parts.push(menu(cx, page_id, page, choices));
            }
        }
        // One button for them all: see `pane`.
        false => parts.push(
            icon_button(&icons.menus, "Playback settings")
                .on_tap(cx, move |s: &mut State| s.toggle_pane(page_id)),
        ),
    }
    parts.push(screen);
    let buttons = row(parts)
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .height(CONTROLS);
    let seek = seek_bar(
        cx,
        page_id,
        played,
        buffered,
        &page.chapters,
        length.as_secs_f64(),
    );
    if let Some(hover) = page.hover {
        preview(state, cx, page, hover, length.as_secs_f64());
    }
    column(vec![seek, buttons])
        .padding(Insets::symmetric(theme.spacing.sm, 0.0))
        .height(BAR)
        .fill(BAR_COLOR)
}

/// What the seek bar has under the pointer, shown over it: the moment's
/// chapter, its picture where the media has a sheet of them, and its time.
fn preview(state: &State, cx: &mut Cx<State>, page: &MediaPage, hover: Hover, length: f64) {
    const WIDTH: f64 = 160.0;
    const HEIGHT: f64 = 90.0;
    const PAD: f64 = 4.0;
    let theme = *cx.theme();
    let at = hover.fraction * length;
    let line = theme.typography.caption * 1.3;
    let text = |text: String| {
        row(vec![
            Element::text(text, theme.typography.caption, Color::WHITE).ellipsis(Ellipsis::End),
        ])
        .align(Align::Center, Align::Center)
        .height(line)
    };
    // (What it holds, and how high each is: an overlay is placed by its
    // top left corner.)
    let mut parts = Vec::new();
    let mut heights = Vec::new();
    if let Some(i) = timeline::current(&page.chapters, at) {
        parts.push(text(timeline::label(&page.chapters[i])).bold());
        heights.push(line);
    }
    // The picture is cut out of the sheet when the pointer comes to
    // another one, not every time the view is built.
    let tile = page.sprites.as_ref().and_then(|sprites| {
        let sheet = state.images.get(&sprites.image)?;
        let (x, y) = sprites.tile(at)?;
        let mut last = page.preview.borrow_mut();
        if last.as_ref().map(|(from, _)| *from) != Some((x, y)) {
            *last = timeline::crop(&sheet, x, y, sprites.width, sprites.height)
                .map(|tile| ((x, y), Arc::new(tile)));
        }
        last.as_ref().map(|(_, tile)| tile.clone())
    });
    if let Some(tile) = tile {
        parts.push(image(&tile).width(WIDTH).height(HEIGHT).radius(2.0).clip());
        heights.push(HEIGHT);
    }
    parts.push(text(format::duration(at)));
    heights.push(line);
    let height = heights.iter().sum::<f64>() + PAD * (heights.len() + 1) as f64;
    let content = column(parts)
        .gap(PAD)
        .padding(Insets::uniform(PAD))
        .width(WIDTH + 2.0 * PAD)
        .fill(Color::rgba(0, 0, 0, 230))
        .radius(4.0)
        // (The pointer is the seek bar's, through it.)
        .hit_through();
    // Over the pointer, above the bar, within the window.
    let window = cx.window_size();
    let left =
        (hover.x - WIDTH / 2.0 - PAD).clamp(0.0, (window.width - WIDTH - 2.0 * PAD).max(0.0));
    let top = (hover.top - height - 6.0).max(0.0);
    cx.overlay(OverlaySpec::new(content, Anchor::At(Point::new(left, top))));
}

/// The chapters along a seek bar `length` seconds long: each kind in its
/// colour (the video's own content in none), and a mark where each starts.
fn chapter_layers(chapters: &[Chapter], length: f64, thickness: f64) -> Vec<Element> {
    if chapters.is_empty() || length <= 0.0 {
        return Vec::new();
    }
    // Where each starts and ends, within the video.
    let spans: Vec<(f64, f64)> = chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let end = chapters.get(i + 1).map_or(length, |next| next.position);
            (c.position.clamp(0.0, length), end.clamp(0.0, length))
        })
        .collect();
    let mut colours = vec![spacer().grow(spans[0].0)];
    let mut marks = vec![spacer().grow(spans[0].0)];
    for (chapter, (start, end)) in chapters.iter().zip(spans) {
        if start > 0.0 {
            marks.push(
                Element::boxed(BoxStyle::filled(Color::rgba(0, 0, 0, 204)))
                    .width(2.0)
                    .height(thickness),
            );
        }
        marks.push(spacer().grow(end - start));
        colours.push(match timeline::colour(&chapter.kind) {
            Some((r, g, b)) => Element::boxed(BoxStyle::filled(Color::rgba(r, g, b, 230)))
                .grow(end - start)
                .height(thickness),
            None => spacer().grow(end - start),
        });
    }
    vec![row(colours), row(marks)]
}

/// The seek bar: how much has played over how much is fetched, and the
/// chapters along it. A press or a drag moves the video.
fn seek_bar(
    cx: &mut Cx<State>,
    page_id: u64,
    played: f64,
    buffered: f64,
    chapters: &[Chapter],
    length: f64,
) -> Element {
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
    // As the site lays them: the chapters' colours under what has played,
    // their marks over it.
    let mut chapters = chapter_layers(chapters, length, THICKNESS);
    let marks = chapters.pop();
    let mut layers = vec![
        Element::boxed(BoxStyle::filled(Color::rgba(255, 255, 255, 46))),
        part(Color::rgba(255, 255, 255, 92), buffered.max(played)),
    ];
    layers.extend(chapters);
    layers.push(part(theme.palette.primary, played));
    layers.extend(marks);
    let track = Element::layers(layers)
        .height(THICKNESS)
        .radius(THICKNESS / 2.0)
        .clip();
    // A taller box around the thin track, to press.
    column(vec![track])
        .align(Align::Center, Align::Stretch)
        .height(SEEK)
        .role(Role::Slider)
        .a11y_label("Position")
        .cursor(CursorIcon::Pointer)
        .on_drag(cx, move |s: &mut State, at| s.scrub(page_id, at))
        // Where the pointer is over it: the moment shown in the preview.
        .on_pointer(cx, move |event: &PointerEvent, s: &mut State| {
            let over = event.kind != PointerEventKind::Leave && event.size.width > 0.0;
            let hover = over.then(|| Hover {
                fraction: (event.position.x / event.size.width).clamp(0.0, 1.0),
                x: event.window_position.x,
                top: event.window_position.y - event.position.y,
            });
            s.hover(page_id, hover);
        })
}

#[cfg(test)]
mod tests {
    use super::{Fit, fit};

    /// The menus of a video with several sounds and subtitles: sound,
    /// subtitles, speed, quality.
    const ALL: [f64; 4] = [150.0, 150.0, 92.0, 176.0];
    /// The time of a video of some minutes.
    const TIME: f64 = 100.0;

    #[test]
    fn the_controls_fit_the_bar_they_are_given() {
        let all = |slider| Fit {
            slider,
            apart: true,
            length: true,
        };
        let folded = |slider, length| Fit {
            slider,
            apart: false,
            length,
        };
        // Room for everything.
        assert_eq!(fit(1064.0, 8.0, TIME, &ALL), all(true));
        // Not for the volume's slider.
        assert_eq!(fit(860.0, 8.0, TIME, &ALL), all(false));
        // Nor for the menus as they would be: one button opens them, and
        // the slider has its room again.
        assert_eq!(fit(839.0, 8.0, TIME, &ALL), folded(true, true));
        // Then not.
        assert_eq!(fit(370.0, 8.0, TIME, &ALL), folded(false, true));
        // The narrowest a video is shown, in a window of the smallest
        // size: every button is there, and where the video is.
        assert_eq!(fit(304.0, 8.0, TIME, &ALL), folded(false, true));
        assert_eq!(fit(264.0, 8.0, TIME, &ALL), folded(false, false));
        // A long video's time takes more.
        assert_eq!(fit(304.0, 8.0, 130.0, &ALL), folded(false, false));
        // The usual two (speed, quality) keep the slider in a narrow bar.
        assert_eq!(fit(582.0, 8.0, TIME, &ALL[2..]), all(false));
        assert_eq!(fit(640.0, 8.0, TIME, &ALL[2..]), all(true));
    }
}
