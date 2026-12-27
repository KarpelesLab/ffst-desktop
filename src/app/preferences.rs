//! The preferences page: the signed-in user's settings (what is listed, how
//! videos play) and the languages they watch in.
//!
//! The settings are chosen in the page's menus and sent when saved; a
//! change to the languages is sent at once, and the list read again from
//! the platform, which is who orders it.

use stipple::prelude::*;

use super::{Loadable, PageKind, State};
use crate::api::{self, Api, Choice, Language, Profile, ProfileLanguage, Settings};

/// One of the profile's settings: a menu on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Contents,
    AutoplayNext,
    Autoskip,
    PlaybackQuality,
}

impl Setting {
    pub const ALL: [Setting; 4] = [
        Setting::Contents,
        Setting::AutoplayNext,
        Setting::Autoskip,
        Setting::PlaybackQuality,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Setting::Contents => "Content Rating",
            Setting::AutoplayNext => "Autoplay Next",
            Setting::Autoskip => "Skip Intro/Outro",
            Setting::PlaybackQuality => "Playback Quality",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Setting::Contents => "Choose what type of content you want to see.",
            Setting::AutoplayNext => "Automatically play the next video when the current one ends.",
            Setting::Autoskip => "Automatically skip intro and outro segments when available.",
            Setting::PlaybackQuality => {
                "Set your preferred video quality. Auto adjusts based on your connection."
            }
        }
    }

    /// Its values, as its menu lists them.
    pub fn choices(self) -> &'static [Choice] {
        match self {
            Setting::Contents => &api::CONTENTS,
            Setting::AutoplayNext => &api::AUTOPLAY_NEXT,
            Setting::Autoskip => &api::AUTOSKIP,
            Setting::PlaybackQuality => &api::PLAYBACK_QUALITY,
        }
    }

    fn of(self, settings: &Settings) -> &str {
        match self {
            Setting::Contents => &settings.contents,
            Setting::AutoplayNext => &settings.autoplay_next,
            Setting::Autoskip => &settings.autoskip,
            Setting::PlaybackQuality => &settings.playback_quality,
        }
    }

    fn of_mut(self, settings: &mut Settings) -> &mut String {
        match self {
            Setting::Contents => &mut settings.contents,
            Setting::AutoplayNext => &mut settings.autoplay_next,
            Setting::Autoskip => &mut settings.autoskip,
            Setting::PlaybackQuality => &mut settings.playback_quality,
        }
    }
}

/// What the platform said of the user's preferences.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preferences {
    /// The profile as the platform has it.
    pub profile: Profile,
    /// The languages they watch in, the preferred first.
    pub languages: Vec<ProfileLanguage>,
    /// Every language there is to add.
    pub all: Vec<Language>,
}

#[derive(Debug)]
pub struct PreferencesPage {
    pub preferences: Loadable<Preferences>,
    /// A menu for each of [`Setting::ALL`], showing what is chosen (saved
    /// or not yet).
    menus: [Select; 4],
    /// The settings are being saved.
    pub saving: bool,
    /// The menu of languages to add: those of [`addable`](Self::addable).
    pub add: Select,
    /// A change to the languages is on its way to the platform.
    pub busy: bool,
}

impl PreferencesPage {
    fn new() -> Self {
        PreferencesPage {
            preferences: Loadable::Loading,
            menus: std::array::from_fn(|_| Select::new(None)),
            saving: false,
            add: Select::new(None),
            busy: false,
        }
    }

    pub fn menu(&self, setting: Setting) -> &Select {
        &self.menus[setting as usize]
    }

    /// Show `settings` in the menus.
    fn show(&mut self, settings: &Settings) {
        for setting in Setting::ALL {
            let value = setting.of(settings);
            // (A value the app doesn't know shows as none chosen, and is
            // kept unless another is.)
            let at = setting.choices().iter().position(|(v, _)| *v == value);
            self.menus[setting as usize].set_selected(at);
        }
    }

    /// The settings as the menus have them.
    pub fn chosen(&self) -> Option<Settings> {
        let mut settings = self.preferences.ready()?.profile.settings.clone();
        for setting in Setting::ALL {
            let choice = self.menu(setting).selected();
            if let Some((value, _)) = choice.and_then(|i| setting.choices().get(i)) {
                *setting.of_mut(&mut settings) = (*value).to_owned();
            }
        }
        Some(settings)
    }

    /// Whether the menus say something the platform doesn't have yet.
    pub fn unsaved(&self) -> bool {
        let saved = self.preferences.ready().map(|p| &p.profile.settings);
        self.chosen().as_ref() != saved
    }

    /// The languages not among the user's yet.
    pub fn addable(&self) -> Vec<&Language> {
        let Some(preferences) = self.preferences.ready() else {
            return Vec::new();
        };
        preferences
            .all
            .iter()
            .filter(|l| {
                !preferences
                    .languages
                    .iter()
                    .any(|mine| mine.language == l.id)
            })
            .collect()
    }

    /// What a language is called: by its speakers, where that's known.
    pub fn name_of(&self, language: &str) -> String {
        self.preferences
            .ready()
            .and_then(|p| p.all.iter().find(|l| l.id == language))
            .map_or_else(|| language.to_owned(), |l| l.name.clone())
    }
}

/// The priority that puts the language at `index` before the one above it
/// (`up`) or after the one below: just past its neighbour's, which the
/// platform then spreads out again. `None` at the end of the list.
fn moved(languages: &[ProfileLanguage], index: usize, up: bool) -> Option<i64> {
    languages.get(index)?;
    match up {
        true => Some(languages.get(index.checked_sub(1)?)?.priority - 1),
        false => Some(languages.get(index + 1)?.priority + 1),
    }
}

/// The priority of a language added after all of `languages`.
fn after_all(languages: &[ProfileLanguage]) -> i64 {
    languages.iter().map(|l| l.priority).max().unwrap_or(0) + 1000
}

impl State {
    pub fn open_preferences(&mut self) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to see your preferences.");
            return;
        }
        if matches!(self.top().kind, PageKind::Preferences(_)) {
            return;
        }
        let id = self.push(PageKind::Preferences(PreferencesPage::new()));
        self.load_preferences(id);
    }

    fn preferences_page(&mut self, page_id: u64) -> Option<&mut PreferencesPage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Preferences(p)) => Some(p),
            _ => None,
        }
    }

    /// Ask the platform for all a preferences page shows.
    pub(super) fn load_preferences(&mut self, page_id: u64) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        if page.preferences.ready().is_none() {
            page.preferences = Loadable::Loading;
        }
        self.run(
            |api| {
                let profile = api.preferences()?;
                let languages = api.profile_languages(&profile.id)?;
                let all = api.languages()?;
                Ok(Preferences {
                    profile,
                    languages,
                    all,
                })
            },
            move |s, result| s.preferences_loaded(page_id, result),
        );
    }

    pub(crate) fn preferences_loaded(&mut self, page_id: u64, result: api::Result<Preferences>) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        match result {
            Ok(preferences) => {
                page.show(&preferences.profile.settings);
                page.add.set_selected(None);
                let profile = preferences.profile.id.clone();
                let settings = preferences.profile.settings.clone();
                page.preferences = Loadable::Ready(preferences);
                self.keep_settings(settings);
                // The lists were made without it if it wasn't known when
                // they were (the platform didn't answer at sign-in).
                if !profile.is_empty() && self.profile.as_deref() != Some(&profile) {
                    self.profile = Some(profile);
                    self.reload_lists();
                }
            }
            // What was loaded before still shows; say why it isn't new.
            Err(e) if page.preferences.ready().is_some() => {
                self.toast(e.message, ToastKind::Error);
            }
            Err(e) => page.preferences = Loadable::Failed(e.message),
        }
    }

    /// The menu of a setting on the preferences page showing, for its
    /// widget.
    pub fn preference_menu(&mut self, setting: Setting) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Preferences(p)) => &mut p.menus[setting as usize],
            _ => &mut self.spare_select,
        }
    }

    /// The menu of languages to add on the preferences page showing.
    pub fn language_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Preferences(p)) => &mut p.add,
            _ => &mut self.spare_select,
        }
    }

    /// Send the settings the menus of page `page_id` show.
    pub fn save_preferences(&mut self, page_id: u64) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        let Some(settings) = page.chosen() else {
            return;
        };
        if page.saving || !page.unsaved() {
            return;
        }
        page.saving = true;
        self.run(
            move |api| api.save_preferences(&settings),
            move |s, result| s.preferences_saved(page_id, result),
        );
    }

    pub(crate) fn preferences_saved(&mut self, page_id: u64, result: api::Result<Profile>) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        page.saving = false;
        let Some(preferences) = page.preferences.ready_mut() else {
            return;
        };
        match result {
            Ok(profile) => {
                let lists = profile.settings.contents != preferences.profile.settings.contents;
                // (An answer that doesn't say which profile is still its.)
                preferences.profile.settings = profile.settings;
                let settings = preferences.profile.settings.clone();
                page.show(&settings);
                // The videos play by them from now on.
                self.keep_settings(settings);
                self.toast("Your preferences are saved.", ToastKind::Success);
                // What is listed changed: the lists are made again.
                if lists {
                    self.reload_lists();
                }
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Load again, from their first page, the lists the user's content
    /// preferences filter: the feeds and the channels' videos.
    fn reload_lists(&mut self) {
        let ids: Vec<u64> = self.pages.iter().map(|p| p.id).collect();
        for id in ids {
            let Some(page) = self.page_mut(id) else {
                continue;
            };
            match &mut page.kind {
                PageKind::Feed(p) => p.videos.start_over(),
                PageKind::Channel(p) if p.channel.ready().is_some() => p.videos.start_over(),
                _ => continue,
            }
            self.load_videos(id);
        }
    }

    /// Make a change to the languages of page `page_id` (`change`, given
    /// the profile's id), then read them again.
    fn change_languages(
        &mut self,
        page_id: u64,
        change: impl FnOnce(&Api, &str) -> api::Result<()> + Send + 'static,
    ) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        let Some(preferences) = page.preferences.ready() else {
            return;
        };
        // One at a time: each is placed by what the list then is.
        if page.busy {
            return;
        }
        page.busy = true;
        let profile = preferences.profile.id.clone();
        self.run(
            move |api| {
                change(api, &profile)?;
                api.profile_languages(&profile)
            },
            move |s, result| s.languages_changed(page_id, result),
        );
    }

    pub(crate) fn languages_changed(
        &mut self,
        page_id: u64,
        result: api::Result<Vec<ProfileLanguage>>,
    ) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        page.busy = false;
        match result {
            Ok(languages) => {
                if let Some(preferences) = page.preferences.ready_mut() {
                    preferences.languages = languages;
                }
                // The menu's choices are others now.
                page.add.set_selected(None);
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Add the language the menu of page `page_id` has chosen, after the
    /// others.
    pub fn add_language(&mut self, page_id: u64) {
        let Some(page) = self.preferences_page(page_id) else {
            return;
        };
        let chosen = page
            .add
            .selected()
            .and_then(|i| page.addable().get(i).copied());
        let Some(language) = chosen.map(|l| l.id.clone()) else {
            return;
        };
        let Some(preferences) = page.preferences.ready() else {
            return;
        };
        let priority = after_all(&preferences.languages);
        self.change_languages(page_id, move |api, profile| {
            api.add_profile_language(profile, &language, priority)
        });
    }

    /// Take a language (by its [`ProfileLanguage::id`]) off the list.
    pub fn remove_language(&mut self, page_id: u64, id: String) {
        self.change_languages(page_id, move |api, profile| {
            api.remove_profile_language(profile, &id)
        });
    }

    /// Want a language's subtitles, or only its sound.
    pub fn toggle_language_subtitles(&mut self, page_id: u64, id: String) {
        let languages = self
            .preferences_page(page_id)
            .and_then(|p| p.preferences.ready())
            .map(|p| &p.languages);
        let Some(wanted) = languages
            .and_then(|all| all.iter().find(|l| l.id == id))
            .map(|l| !l.subtitles)
        else {
            return;
        };
        self.change_languages(page_id, move |api, profile| {
            api.set_language_subtitles(profile, &id, wanted)
        });
    }

    /// Move a language one place up the list, or down.
    pub fn move_language(&mut self, page_id: u64, id: String, up: bool) {
        let languages = self
            .preferences_page(page_id)
            .and_then(|p| p.preferences.ready())
            .map(|p| &p.languages);
        let Some(priority) = languages.and_then(|all| {
            let index = all.iter().position(|l| l.id == id)?;
            moved(all, index, up)
        }) else {
            return;
        };
        self.change_languages(page_id, move |api, profile| {
            api.move_profile_language(profile, &id, priority)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Account;
    use crate::auth::Kept;
    use crate::images::Images;

    fn languages(priorities: &[i64]) -> Vec<ProfileLanguage> {
        priorities
            .iter()
            .map(|p| ProfileLanguage {
                id: format!("mpl-{p}"),
                language: "en-US".into(),
                priority: *p,
                subtitles: true,
            })
            .collect()
    }

    #[test]
    fn a_move_takes_the_priority_just_past_its_neighbours() {
        let all = languages(&[1000, 2000, 3000]);
        assert_eq!(moved(&all, 1, true), Some(999));
        assert_eq!(moved(&all, 1, false), Some(3001));
        // Nowhere further to go.
        assert_eq!(moved(&all, 0, true), None);
        assert_eq!(moved(&all, 2, false), None);
        assert_eq!(moved(&all, 3, true), None);
        assert_eq!(after_all(&all), 4000);
        assert_eq!(after_all(&[]), 1000);
    }

    fn signed_in() -> State {
        let mut s = State::new(Images::new(0));
        s.account = Account::SignedIn {
            user: None,
            kept: Kept::SessionOnly,
        };
        s
    }

    fn page(s: &State) -> &PreferencesPage {
        match &s.top().kind {
            PageKind::Preferences(p) => p,
            other => panic!("not the preferences: {other:?}"),
        }
    }

    #[test]
    fn preferences_need_an_account() {
        let mut s = State::new(Images::new(0));
        s.open_preferences();
        assert_eq!(s.pages.len(), 1);
        assert_eq!(s.toasts.len(), 1);
    }

    #[test]
    fn the_menus_show_what_is_saved_and_say_when_they_differ() {
        let mut s = signed_in();
        s.open_preferences();
        s.open_preferences();
        assert_eq!(s.pages.len(), 2);
        let id = s.top().id;
        assert!(page(&s).chosen().is_none() && !page(&s).unsaved());
        s.preferences_loaded(
            id,
            Ok(Preferences {
                profile: Profile {
                    id: "mprf-1".into(),
                    settings: Settings {
                        contents: "kids".into(),
                        // A value from a later version of the platform.
                        playback_quality: "ultra".into(),
                        ..Settings::default()
                    },
                },
                ..Preferences::default()
            }),
        );
        assert_eq!(s.profile.as_deref(), Some("mprf-1"));
        assert_eq!(page(&s).menu(Setting::Contents).selected(), Some(1));
        assert_eq!(page(&s).menu(Setting::PlaybackQuality).selected(), None);
        assert!(!page(&s).unsaved());

        s.preference_menu(Setting::Autoskip).set_selected(Some(2));
        assert!(page(&s).unsaved());
        let chosen = page(&s).chosen().unwrap();
        assert_eq!(chosen.autoskip, "never");
        // What the app doesn't know is sent back as it came.
        assert_eq!(chosen.playback_quality, "ultra");

        s.preferences_saved(
            id,
            Ok(Profile {
                id: "mprf-1".into(),
                settings: chosen,
            }),
        );
        assert!(!page(&s).unsaved() && !page(&s).saving);

        // A failure to save leaves the menus as they were chosen.
        s.preference_menu(Setting::Contents).set_selected(Some(3));
        s.preferences_saved(id, Err(api::Error::new("No network")));
        assert!(page(&s).unsaved());
        assert_eq!(s.toasts.len(), 2);
    }

    #[test]
    fn changing_what_is_listed_starts_the_lists_over() {
        let mut s = signed_in();
        let home = s.pages[0].id;
        s.videos_loaded(
            home,
            0,
            Ok(api::Page {
                items: vec![api::Media {
                    key: "a".into(),
                    ..api::Media::default()
                }],
                pages: 1,
                total: 1,
            }),
        );
        s.open_preferences();
        let id = s.top().id;
        s.preferences_loaded(id, Ok(Preferences::default()));
        let listed = |s: &State| match &s.pages[0].kind {
            PageKind::Feed(p) => p.videos.items.len(),
            _ => unreachable!(),
        };
        // How videos play changes nothing to what is listed.
        let mut settings = Settings {
            autoplay_next: "never".into(),
            ..Settings::default()
        };
        let saved = |settings: &Settings| {
            Ok(Profile {
                id: String::new(),
                settings: settings.clone(),
            })
        };
        s.preferences_saved(id, saved(&settings));
        assert_eq!(listed(&s), 1);
        settings.contents = "all".into();
        s.preferences_saved(id, saved(&settings));
        assert_eq!(listed(&s), 0);
    }

    #[test]
    fn a_failure_to_load_shows_unless_something_was_loaded() {
        let mut s = signed_in();
        s.open_preferences();
        let id = s.top().id;
        s.preferences_loaded(id, Err(api::Error::new("No network")));
        assert_eq!(page(&s).preferences, Loadable::Failed("No network".into()));
        s.retry(id);
        assert_eq!(page(&s).preferences, Loadable::Loading);
        s.preferences_loaded(id, Ok(Preferences::default()));
        s.reload();
        s.preferences_loaded(id, Err(api::Error::new("No network")));
        assert!(page(&s).preferences.ready().is_some());
        assert_eq!(s.toasts.len(), 1);

        // Signed out, there are no preferences to show.
        s.sign_out();
        assert_eq!(s.pages.len(), 1);
    }
}
