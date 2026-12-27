//! The preferences page: what is listed, how videos play, and the languages
//! watched in.

use stipple::prelude::*;

use super::{PAD, caption, failure, loading};
use crate::api::ProfileLanguage;
use crate::app::{Loadable, PreferencesPage, Setting, State};

/// How wide the page's cards get.
const WIDTH: f64 = 640.0;

pub fn view(cx: &mut Cx<State>, page_id: u64, page: &PreferencesPage) -> Element {
    let theme = *cx.theme();
    let preferences = match &page.preferences {
        Loadable::Loading => return loading(cx),
        Loadable::Failed(error) => return failure(cx, error, page_id),
        Loadable::Ready(preferences) => preferences,
    };

    let content = panel(cx).children(vec![
        section(cx, "Content"),
        setting(cx, page, Setting::Contents),
    ]);

    let save = match (page.saving, page.unsaved()) {
        (true, _) => button(cx, "Saving…").disabled(true).opacity(0.5),
        (false, false) => button(cx, "Save").disabled(true).opacity(0.5),
        (false, true) => {
            button(cx, "Save").on_tap(cx, move |s: &mut State| s.save_preferences(page_id))
        }
    };
    let playback = panel(cx).children(vec![
        section(cx, "Playback Settings"),
        setting(cx, page, Setting::AutoplayNext),
        setting(cx, page, Setting::Autoskip),
        setting(cx, page, Setting::PlaybackQuality),
        row(vec![spacer(), save]),
    ]);

    let mut languages = vec![
        section(cx, "Language Preferences"),
        caption(
            cx,
            "Set your preferred languages for audio and subtitles. \
             Languages at the top have higher priority.",
        ),
    ];
    if preferences.languages.is_empty() {
        languages.push(
            column(vec![
                label(cx, "No language preferences set."),
                caption(
                    cx,
                    "Add languages to customize your audio and subtitle preferences.",
                ),
            ])
            .gap(2.0)
            .align(Align::Start, Align::Center)
            .padding(Insets::symmetric(0.0, theme.spacing.md)),
        );
    }
    let count = preferences.languages.len();
    for (index, language) in preferences.languages.iter().enumerate() {
        languages.push(language_row(cx, page_id, page, language, index, count));
    }
    languages.push(divider(cx));
    languages.push(add_row(cx, page_id, page));
    languages.push(
        column(vec![
            caption(
                cx,
                "Subtitles: audio and subtitles are selected for this language if available.",
            ),
            caption(
                cx,
                "Audio only: only audio is selected for this language (no subtitles).",
            ),
        ])
        .gap(2.0),
    );
    let languages = panel(cx).children(languages);

    let body = column(vec![
        heading(cx, "Preferences"),
        content,
        playback,
        languages,
    ])
    .gap(theme.spacing.lg)
    .max_width(WIDTH)
    .padding(Insets::uniform(PAD));
    scroll(cx)
        .children(vec![column(vec![body]).align(Align::Start, Align::Center)])
        .grow(1.0)
}

/// A card's title.
fn section(cx: &Cx<State>, title: &str) -> Element {
    let theme = cx.theme();
    Element::text(title, theme.typography.title, theme.palette.text).bold()
}

/// A setting: its name, its menu, and what it is for.
fn setting(cx: &mut Cx<State>, page: &PreferencesPage, setting: Setting) -> Element {
    let theme = *cx.theme();
    let choices: Vec<&str> = setting.choices().iter().map(|(_, name)| *name).collect();
    let menu = select(cx, &choices, page.menu(setting), move |s: &mut State| {
        s.preference_menu(setting)
    })
    .width(220.0)
    .a11y_label(setting.label());
    column(vec![
        row(vec![label(cx, setting.label()).bold(), spacer(), menu])
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center),
        caption(cx, setting.description()),
    ])
    .gap(theme.spacing.xs)
}

/// One of the user's languages: where it stands, what it is, whether its
/// subtitles are wanted, and what moves or removes it.
fn language_row(
    cx: &mut Cx<State>,
    page_id: u64,
    page: &PreferencesPage,
    language: &ProfileLanguage,
    index: usize,
    count: usize,
) -> Element {
    let theme = *cx.theme();
    let name = page.name_of(&language.language);
    // One change at a time: see `State::change_languages`.
    let idle = !page.busy;
    let act = |cx: &mut Cx<State>,
               text: &str,
               what: String,
               variant: Variant,
               enabled: bool,
               act: fn(&mut State, u64, String)| {
        let el = Button::new(text).variant(variant).view(cx).a11y_label(what);
        let id = language.id.clone();
        match enabled {
            true => el.on_tap(cx, move |s: &mut State| act(s, page_id, id.clone())),
            false => el.disabled(true).opacity(0.4),
        }
    };
    let subtitles = Toggle::switch(format!("Subtitles in {name}"), language.subtitles)
        .label_visible(false)
        .view(cx);
    let subtitles = match idle {
        true => {
            let id = language.id.clone();
            subtitles.on_tap(cx, move |s: &mut State| {
                s.toggle_language_subtitles(page_id, id.clone())
            })
        }
        false => subtitles.disabled(true).opacity(0.4),
    };
    let subtitles = row(vec![
        caption(
            cx,
            if language.subtitles {
                "Subtitles"
            } else {
                "Audio only"
            },
        ),
        subtitles,
    ])
    .gap(theme.spacing.sm)
    .align(Align::Start, Align::Center);
    let up = act(
        cx,
        "Up",
        format!("Move {name} up"),
        Variant::Ghost,
        idle && index > 0,
        |s, page, id| s.move_language(page, id, true),
    );
    let down = act(
        cx,
        "Down",
        format!("Move {name} down"),
        Variant::Ghost,
        idle && index + 1 < count,
        |s, page, id| s.move_language(page, id, false),
    );
    let remove = act(
        cx,
        "Remove",
        format!("Remove {name}"),
        Variant::Secondary,
        idle,
        State::remove_language,
    );
    row(vec![
        caption(cx, format!("{}", index + 1)).width(18.0),
        row(vec![
            label(cx, name).bold(),
            caption(cx, format!("({})", language.language)),
        ])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
        .grow(1.0),
        subtitles,
        up,
        down,
        remove,
    ])
    .gap(theme.spacing.sm)
    .align(Align::Start, Align::Center)
}

/// The menu of the languages not listed yet, and the button that adds the
/// one chosen.
fn add_row(cx: &mut Cx<State>, page_id: u64, page: &PreferencesPage) -> Element {
    let theme = *cx.theme();
    let choices: Vec<String> = page
        .addable()
        .iter()
        .map(|l| format!("{} ({})", l.name, l.id))
        .collect();
    if choices.is_empty() {
        return caption(cx, "Every language is on your list.");
    }
    let menu = select(cx, &choices, &page.add, |s: &mut State| s.language_menu())
        .width(260.0)
        .a11y_label("Language to add");
    let add = match (page.busy, page.add.selected()) {
        (true, _) => button(cx, "Add").disabled(true).opacity(0.5),
        (false, None) => button(cx, "Add").disabled(true).opacity(0.5),
        (false, Some(_)) => {
            button(cx, "Add").on_tap(cx, move |s: &mut State| s.add_language(page_id))
        }
    };
    row(vec![label(cx, "Add a language"), spacer(), menu, add])
        .gap(theme.spacing.sm)
        .align(Align::Start, Align::Center)
}
