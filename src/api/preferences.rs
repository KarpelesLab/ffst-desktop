//! The signed-in user's preferences: their media profile (what they want
//! listed, how videos play) and the languages they watch in, which decide
//! a video's sound and subtitles.

use klbfw::json;
use serde_json::Value;

use super::{Api, Result, Subtitle, SubtitleFormat, flag, list, number, optional, text};

/// One of a setting's values: what the platform calls it, and what the
/// page says.
pub type Choice = (&'static str, &'static str);

/// What is listed. The first of each is what the platform means by none.
pub const CONTENTS: [Choice; 4] = [
    ("standard", "Standard"),
    ("kids", "Kids"),
    ("adults", "Adults"),
    ("all", "All"),
];
/// Whether the next video starts by itself.
pub const AUTOPLAY_NEXT: [Choice; 3] = [("always", "Always"), ("ask", "Ask"), ("never", "Never")];
/// Whether intros and outros are skipped.
pub const AUTOSKIP: [Choice; 3] = [
    ("after_first_episode", "After first episode"),
    ("always", "Always"),
    ("never", "Never"),
];
pub const PLAYBACK_QUALITY: [Choice; 4] = [
    ("auto", "Auto"),
    ("low", "Low"),
    ("med", "Medium"),
    ("high", "High"),
];

/// A media profile's settings, each one of the values above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub contents: String,
    pub autoplay_next: String,
    pub autoskip: String,
    pub playback_quality: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            contents: CONTENTS[0].0.into(),
            autoplay_next: AUTOPLAY_NEXT[0].0.into(),
            autoskip: AUTOSKIP[0].0.into(),
            playback_quality: PLAYBACK_QUALITY[0].0.into(),
        }
    }
}

/// The signed-in user's media profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// `Media_Profile__`.
    pub id: String,
    pub settings: Settings,
}

/// A language of the platform.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Language {
    /// `Language__`: `en-US`.
    pub id: String,
    /// As its speakers call it.
    pub name: String,
}

/// A language a profile watches in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileLanguage {
    /// `Media_Profile_Language__`.
    pub id: String,
    /// `Language__`: `en-US`.
    pub language: String,
    /// Where it stands among the profile's: the lowest first.
    pub priority: i64,
    /// Subtitles in it are wanted; without, only its sound is.
    pub subtitles: bool,
}

impl Api {
    /// The signed-in user's media profile, with its settings.
    pub fn preferences(&self) -> Result<Profile> {
        let r = self.get("Media/Profile/@", json!({}))?;
        Ok(profile(r.data.as_ref().unwrap_or(&Value::Null)))
    }

    /// Change the signed-in user's settings; the profile as it then is.
    pub fn save_preferences(&self, settings: &Settings) -> Result<Profile> {
        let r = self
            .client
            .do_request("Media/Profile/@", "PATCH", settings_params(settings))?;
        Ok(profile(r.data.as_ref().unwrap_or(&Value::Null)))
    }

    /// The languages the platform knows.
    pub fn languages(&self) -> Result<Vec<Language>> {
        let r = self.get("Language", json!({ "results_per_page": 100 }))?;
        Ok(list(r.data.as_ref(), language))
    }

    /// The languages a profile watches in, the preferred first.
    pub fn profile_languages(&self, profile: &str) -> Result<Vec<ProfileLanguage>> {
        let r = self.get(&format!("Media/Profile/{profile}/Language"), json!({}))?;
        Ok(profile_languages(r.data.as_ref()))
    }

    /// Add a language to a profile, at `priority`, its subtitles wanted.
    pub fn add_profile_language(&self, profile: &str, language: &str, priority: i64) -> Result<()> {
        self.post(
            &format!("Media/Profile/{profile}/Language"),
            json!({ "Language__": language, "Priority": priority, "Allow_Subtitles": "Y" }),
        )?;
        Ok(())
    }

    /// Say whether subtitles in a profile's language (by its
    /// [`ProfileLanguage::id`]) are wanted.
    pub fn set_language_subtitles(&self, profile: &str, id: &str, wanted: bool) -> Result<()> {
        self.client.do_request(
            &format!("Media/Profile/{profile}/Language/{id}"),
            "PATCH",
            json!({ "Allow_Subtitles": if wanted { "Y" } else { "N" } }),
        )?;
        Ok(())
    }

    /// Put a profile's language at `priority`, and have the platform count
    /// the priorities afresh (so there is room between them again).
    pub fn move_profile_language(&self, profile: &str, id: &str, priority: i64) -> Result<()> {
        self.client.do_request(
            &format!("Media/Profile/{profile}/Language/{id}"),
            "PATCH",
            json!({ "Priority": priority }),
        )?;
        self.post(
            &format!("Media/Profile/{profile}/Language:reorder"),
            json!({}),
        )?;
        Ok(())
    }

    pub fn remove_profile_language(&self, profile: &str, id: &str) -> Result<()> {
        self.client.do_request(
            &format!("Media/Profile/{profile}/Language/{id}"),
            "DELETE",
            json!({}),
        )?;
        Ok(())
    }
}

/// What changing the settings sends: all four, as the site does.
fn settings_params(settings: &Settings) -> Value {
    json!({
        "Contents": settings.contents,
        "Autoplay_Next": settings.autoplay_next,
        "Autoskip": settings.autoskip,
        "Playback_Quality": settings.playback_quality,
    })
}

fn profile(v: &Value) -> Profile {
    let defaults = Settings::default();
    Profile {
        id: text(v, "Media_Profile__"),
        settings: Settings {
            contents: optional(v, "Contents").unwrap_or(defaults.contents),
            autoplay_next: optional(v, "Autoplay_Next").unwrap_or(defaults.autoplay_next),
            autoskip: optional(v, "Autoskip").unwrap_or(defaults.autoskip),
            playback_quality: optional(v, "Playback_Quality").unwrap_or(defaults.playback_quality),
        },
    }
}

fn language(v: &Value) -> Language {
    let id = text(v, "Language__");
    Language {
        name: optional(v, "Local_Name").unwrap_or_else(|| id.clone()),
        id,
    }
}

/// A profile's languages, as their own listing and as the answer to
/// watching a media (`Profile_Languages`) carry them: the preferred first.
pub(super) fn profile_languages(data: Option<&Value>) -> Vec<ProfileLanguage> {
    let mut languages = list(data, |v| ProfileLanguage {
        id: text(v, "Media_Profile_Language__"),
        language: text(v, "Language__"),
        priority: number(&v["Priority"]) as i64,
        subtitles: flag(&v["Allow_Subtitles"]),
    });
    languages.retain(|l| !l.language.is_empty());
    // (They come in this order already; where they don't say, as they come.)
    languages.sort_by_key(|l| l.priority);
    languages
}

// ---- What the languages decide ---------------------------------------------

/// The two letters a language goes by, whatever names it: `en-US` (the
/// platform's languages, a subtitle file's), `en`, or `eng` (what a
/// stream's sound may carry). `None` when it names none.
///
/// The site compares the first two letters of each, which is this for all
/// but the three-letter codes whose two-letter one isn't their start
/// (`jpn` is `ja`): those are looked up here.
pub fn language_code(tag: &str) -> Option<String> {
    let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
    let primary = primary.to_ascii_lowercase();
    let code = match primary.as_str() {
        "" => return None,
        "deu" | "ger" => "de",
        "spa" => "es",
        "fra" | "fre" => "fr",
        "nld" | "dut" => "nl",
        "pol" => "pl",
        "por" => "pt",
        "swe" => "sv",
        "tur" => "tr",
        "ara" => "ar",
        "jpn" => "ja",
        "zho" | "chi" => "zh",
        "ind" => "id",
        "ces" | "cze" => "cs",
        "ell" | "gre" => "el",
        "ukr" => "uk",
        "dan" => "da",
        other => return Some(other.chars().take(2).collect()),
    };
    Some(code.into())
}

/// Whether two names are of the same language.
fn same_language(a: &str, b: &str) -> bool {
    let a = language_code(a);
    a.is_some() && a == language_code(b)
}

/// Which of `tracks` (each by its language, where it says) the first of
/// `languages` that has one names: the sound to play, out of a stream's.
/// `None` when no track is in any of them.
pub fn preferred_track<'a>(
    languages: &[String],
    tracks: impl Iterator<Item = Option<&'a str>> + Clone,
) -> Option<usize> {
    languages.iter().find_map(|language| {
        tracks
            .clone()
            .position(|track| track.is_some_and(|track| same_language(track, language)))
    })
}

/// The languages of a profile as [`preferred_track`] takes them: every
/// one's sound is wanted, in their order.
pub fn sound_languages(languages: &[ProfileLanguage]) -> Vec<String> {
    languages.iter().map(|l| l.language.clone()).collect()
}

/// Which of a media's subtitle `tracks` to show to someone who watches in
/// `languages`, the sound playing being in `sound` (when it says): its
/// index, or `None` for no subtitles. As the site chooses:
///
/// - Sound in a language they want no subtitles with: none.
/// - Else the track in the first of their languages they want subtitles
///   in that has one (a typeset track before a plain one), or none.
/// - Someone with no languages (nobody signed in) gets the first track.
pub fn subtitle_for(
    languages: &[ProfileLanguage],
    sound: Option<&str>,
    tracks: &[Subtitle],
) -> Option<usize> {
    if tracks.is_empty() {
        return None;
    }
    if languages.is_empty() {
        return Some(0);
    }
    let heard =
        sound.and_then(|sound| languages.iter().find(|l| same_language(&l.language, sound)));
    if heard.is_some_and(|l| !l.subtitles) {
        return None;
    }
    languages.iter().filter(|l| l.subtitles).find_map(|l| {
        let of = |format: SubtitleFormat| {
            tracks
                .iter()
                .position(|t| t.format == format && same_language(&t.language, &l.language))
        };
        of(SubtitleFormat::Ass).or_else(|| of(SubtitleFormat::Srt))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watches(languages: &[(&str, bool)]) -> Vec<ProfileLanguage> {
        languages
            .iter()
            .enumerate()
            .map(|(i, (language, subtitles))| ProfileLanguage {
                id: format!("mpl-{i}"),
                language: (*language).into(),
                priority: i as i64 * 1000,
                subtitles: *subtitles,
            })
            .collect()
    }

    fn tracks(tracks: &[(&str, SubtitleFormat)]) -> Vec<Subtitle> {
        tracks
            .iter()
            .map(|(language, format)| Subtitle {
                title: String::new(),
                language: (*language).into(),
                format: *format,
                url: "https://x/s".into(),
            })
            .collect()
    }

    use SubtitleFormat::{Ass, Srt};

    #[test]
    fn a_profile_reads_its_settings_and_what_it_lacks_is_the_sites_default() {
        let p = profile(&json!({
            "Media_Profile__": "mprf-1", "Name": "Default", "Contents": "kids",
            "Autoplay_Next": "never", "Autoskip": null, "Playback_Quality": "med",
        }));
        assert_eq!(p.id, "mprf-1");
        assert_eq!(p.settings.contents, "kids");
        assert_eq!(p.settings.autoplay_next, "never");
        assert_eq!(p.settings.autoskip, "after_first_episode");
        assert_eq!(p.settings.playback_quality, "med");
        assert_eq!(profile(&json!({})).settings, Settings::default());
        assert_eq!(
            Settings::default(),
            Settings {
                contents: "standard".into(),
                autoplay_next: "always".into(),
                autoskip: "after_first_episode".into(),
                playback_quality: "auto".into(),
            }
        );
    }

    #[test]
    fn saving_sends_the_four_settings_under_the_platforms_names() {
        let sent = settings_params(&Settings {
            contents: "all".into(),
            ..Settings::default()
        });
        assert_eq!(
            sent,
            json!({
                "Contents": "all", "Autoplay_Next": "always",
                "Autoskip": "after_first_episode", "Playback_Quality": "auto",
            })
        );
    }

    /// As `GET Language` answers (anyone may ask), less what the app
    /// doesn't read.
    #[test]
    fn languages_are_named_as_their_speakers_do() {
        let data = json!([
            {"Language__": "de-DE", "Local_Name": "Deutsche", "Name_Short": "German", "Selected": false},
            {"Language__": "ja-JP", "Local_Name": null},
        ]);
        let all = list(Some(&data), language);
        assert_eq!(all[0].id, "de-DE");
        assert_eq!(all[0].name, "Deutsche");
        assert_eq!(all[1].name, "ja-JP");
    }

    #[test]
    fn a_profiles_languages_come_in_their_order_with_what_each_is_for() {
        let data = json!([
            {"Media_Profile_Language__": "mpl-2", "Media_Profile__": "mprf-1",
                "Language__": "en-US", "Priority": "2000", "Allow_Subtitles": "Y"},
            {"Media_Profile_Language__": "mpl-1", "Language__": "ja-JP",
                "Priority": 1000, "Allow_Subtitles": "N"},
            {"Media_Profile_Language__": "mpl-3", "Language__": null},
        ]);
        let languages = profile_languages(Some(&data));
        assert_eq!(languages.len(), 2);
        assert_eq!(
            (languages[0].id.as_str(), languages[0].language.as_str()),
            ("mpl-1", "ja-JP")
        );
        assert!(!languages[0].subtitles && languages[1].subtitles);
        assert_eq!(languages[1].priority, 2000);
        assert!(profile_languages(None).is_empty());
        assert!(profile_languages(Some(&json!({}))).is_empty());
    }

    /// Watching a media says which languages its viewer watches in, as
    /// the site's player is handed them.
    #[test]
    fn a_watch_answer_carries_the_viewers_languages() {
        let w = super::super::watch(&json!({
            "Urls": {"original": "https://x/master.m3u8"},
            "Profile_Languages": [
                {"Media_Profile_Language__": "mpl-1", "Media_Profile__": "mprf-1",
                    "Language__": "ja-JP", "Priority": 1000, "Allow_Subtitles": "N"},
                {"Media_Profile_Language__": "mpl-2", "Media_Profile__": "mprf-1",
                    "Language__": "en-US", "Priority": 2000, "Allow_Subtitles": "Y"},
            ],
        }))
        .unwrap();
        assert_eq!(sound_languages(&w.languages), ["ja-JP", "en-US"]);
        assert!(!w.languages[0].subtitles && w.languages[1].subtitles);
        // Nobody's, or none set.
        let w = super::super::watch(&json!({"Urls": {"original": "https://x/m"}})).unwrap();
        assert!(w.languages.is_empty());
    }

    #[test]
    fn a_language_goes_by_two_letters_however_it_is_named() {
        for (tag, code) in [
            ("en-US", "en"),
            ("EN", "en"),
            ("eng", "en"),
            ("jpn", "ja"),
            ("ja-JP", "ja"),
            ("fre", "fr"),
            ("zh_TW", "zh"),
            ("ita", "it"),
        ] {
            assert_eq!(language_code(tag).as_deref(), Some(code), "{tag}");
        }
        assert_eq!(language_code(""), None);
        assert_eq!(language_code(" "), None);
    }

    #[test]
    fn the_sound_is_the_first_wanted_language_the_stream_has() {
        let stream = [Some("eng"), None, Some("jpn"), Some("fra")];
        let choose = |languages: &[&str]| {
            let languages: Vec<String> = languages.iter().map(|l| l.to_string()).collect();
            preferred_track(&languages, stream.iter().copied())
        };
        assert_eq!(choose(&["ja-JP", "en-US"]), Some(2));
        assert_eq!(choose(&["de-DE", "fr-FR", "en-US"]), Some(3));
        // In none of them, or with none to go by: the stream's own choice.
        assert_eq!(choose(&["de-DE"]), None);
        assert_eq!(choose(&[]), None);
        assert_eq!(
            sound_languages(&watches(&[("ja-JP", false), ("en-US", true)])),
            ["ja-JP", "en-US"]
        );
    }

    #[test]
    fn with_no_languages_the_first_subtitles_show() {
        let both = tracks(&[("fr-FR", Srt), ("en-US", Ass)]);
        assert_eq!(subtitle_for(&[], Some("jpn"), &both), Some(0));
        assert_eq!(subtitle_for(&[], None, &both), Some(0));
        assert_eq!(subtitle_for(&[], None, &[]), None);
    }

    #[test]
    fn subtitles_follow_the_languages_wanted_in_their_order() {
        let both = tracks(&[("fr-FR", Srt), ("en-US", Ass), ("de-DE", Ass)]);
        // Japanese heard without subtitles, the rest read in English.
        let languages = watches(&[("ja-JP", false), ("en-US", true), ("fr-FR", true)]);
        assert_eq!(subtitle_for(&languages, Some("eng"), &both), Some(1));
        assert_eq!(subtitle_for(&languages, Some("ko"), &both), Some(1));
        // The sound doesn't say what it is in.
        assert_eq!(subtitle_for(&languages, None, &both), Some(1));
        // French before English.
        let languages = watches(&[("fr-FR", true), ("en-US", true)]);
        assert_eq!(subtitle_for(&languages, Some("ja"), &both), Some(0));
        // A language only heard isn't read.
        let languages = watches(&[("fr-FR", false), ("de-DE", true)]);
        assert_eq!(subtitle_for(&languages, Some("ja"), &both), Some(2));
    }

    #[test]
    fn no_subtitles_over_sound_understood_or_in_no_wanted_language() {
        let both = tracks(&[("fr-FR", Srt), ("en-US", Ass)]);
        let languages = watches(&[("ja-JP", false), ("en-US", true)]);
        assert_eq!(subtitle_for(&languages, Some("jpn"), &both), None);
        assert_eq!(subtitle_for(&languages, Some("ja-JP"), &both), None);
        // Sound in a language whose subtitles are wanted gets them.
        assert_eq!(subtitle_for(&languages, Some("en"), &both), Some(1));
        // Nothing to read in a language they asked for.
        let languages = watches(&[("ko-KR", true), ("ja-JP", false)]);
        assert_eq!(subtitle_for(&languages, Some("en"), &both), None);
        assert_eq!(subtitle_for(&languages, Some("en"), &[]), None);
    }

    #[test]
    fn a_typeset_track_comes_before_a_plain_one_of_the_same_language() {
        let both = tracks(&[("en-US", Srt), ("en-GB", Ass), ("en-US", Ass)]);
        let languages = watches(&[("en-US", true)]);
        assert_eq!(subtitle_for(&languages, None, &both), Some(1));
        let plain = tracks(&[("fr-FR", Ass), ("en-US", Srt)]);
        assert_eq!(subtitle_for(&languages, None, &plain), Some(1));
    }
}
