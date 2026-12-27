//! What stands along a video's length: its chapters, and which of them a
//! viewer is taken past. The rules are the site's player's
//! (`VideoPlayer.vue`, `VideoTimeline.vue`), kept here apart from what
//! draws them and what acts on them.
//!
//! Chapters come in the video's order, each starting where it says and
//! lasting until the next one starts.

use stipple::prelude::{PhysicalSize, Pixmap};

use crate::api::manage::{CHAPTER_TYPES, Chapter};

/// The part of `sheet` that is `width` by `height` pixels from (`x`, `y`):
/// one preview picture out of a media's sheet of them
/// ([`Sprites::tile`](crate::api::Sprites::tile)). `None` when the sheet
/// doesn't reach that far.
///
/// (Stipple shows a whole picture or none: it has nothing that shows a
/// part of one.)
pub fn crop(sheet: &Pixmap, x: u32, y: u32, width: u32, height: u32) -> Option<Pixmap> {
    let size = sheet.size();
    if width == 0 || height == 0 || x + width > size.width || y + height > size.height {
        return None;
    }
    let (stride, row) = (sheet.stride(), width as usize * 4);
    let mut data = Vec::with_capacity(row * height as usize);
    for line in y..y + height {
        let start = line as usize * stride + x as usize * 4;
        data.extend_from_slice(&sheet.as_bytes()[start..start + row]);
    }
    Some(Pixmap::from_rgba8(PhysicalSize::new(width, height), data))
}

/// The chapter playing at `at` seconds: the last that starts at or before
/// it. `None` before the first one starts.
pub fn current(chapters: &[Chapter], at: f64) -> Option<usize> {
    chapters.iter().rposition(|c| at >= c.position)
}

/// What a chapter is called where it shows: its name, or what it is.
pub fn label(chapter: &Chapter) -> String {
    if !chapter.name.trim().is_empty() {
        return chapter.name.trim().to_owned();
    }
    CHAPTER_TYPES
        .iter()
        .find(|(kind, _)| *kind == chapter.kind)
        .map_or(chapter.kind.as_str(), |(_, name)| name)
        .to_owned()
}

/// The colour a chapter of this kind has on the seek bar, as red, green
/// and blue: none for the video's own content, the site's for the rest.
pub fn colour(kind: &str) -> Option<(u8, u8, u8)> {
    Some(match kind {
        "content" => return None,
        "opening" => (0xfb, 0xbf, 0x24),
        "ending" => (0xf8, 0x71, 0x71),
        "ads" => (0xfb, 0x92, 0x3c),
        "sponsor" => (0xa7, 0x8b, 0xfa),
        "self_promo" => (0x60, 0xa5, 0xfa),
        "prev_ep_summary" | "next_ep_summary" => (0x94, 0xa3, 0xb8),
        "intro_logo" => (0x10, 0xb9, 0x81),
        _ => (0x6b, 0x72, 0x80),
    })
}

/// Where a video that starts on its publisher's logo really starts: the
/// first chapter after the logos it opens with. `None` when it doesn't
/// open with one, or is nothing else.
pub fn after_intro(chapters: &[Chapter]) -> Option<f64> {
    if chapters.first()?.kind != "intro_logo" {
        return None;
    }
    chapters
        .iter()
        .find(|c| c.kind != "intro_logo")
        .map(|c| c.position)
}

/// Where skipping the opening that is chapter `opening` leads: the start
/// of what follows it, past the openings that follow it at once (within
/// five seconds of its end). `None` when the video ends on it.
pub fn past_opening(chapters: &[Chapter], opening: usize) -> Option<f64> {
    let mut target = chapters.get(opening + 1)?;
    let end = target.position;
    for (i, chapter) in chapters.iter().enumerate().skip(opening + 1) {
        if chapter.kind == "opening" && chapter.position - end <= 5.0 {
            if let Some(next) = chapters.get(i + 1) {
                target = next;
            }
        } else if chapter.kind != "opening" {
            target = chapter;
            break;
        }
    }
    Some(target.position)
}

/// Where skipping the ending that is chapter `ending` leads: the first
/// chapter after it that isn't the next episode's summary. `None` when
/// nothing else follows: the video is over but for that.
pub fn past_ending(chapters: &[Chapter], ending: usize) -> Option<f64> {
    chapters
        .iter()
        .skip(ending + 1)
        .find(|c| c.kind != "next_ep_summary")
        .map(|c| c.position)
}

/// A way past what plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skip {
    /// Past the opening, to this many seconds.
    Opening(f64),
    /// Past the ending, to this many seconds.
    Ending(f64),
    /// To the next video: the ending is all that is left of this one.
    Next,
}

impl Skip {
    /// What its button says.
    pub fn label(self) -> &'static str {
        match self {
            Skip::Opening(_) => "Skip Opening",
            Skip::Ending(_) => "Skip Ending",
            Skip::Next => "Next Episode",
        }
    }
}

/// The way past what plays at `at` seconds, when it is an opening or an
/// ending: what the Skip button offers. `has_next` says a video follows
/// this one (in the playlist it plays through).
pub fn skip(chapters: &[Chapter], at: f64, has_next: bool) -> Option<Skip> {
    let i = current(chapters, at)?;
    match chapters[i].kind.as_str() {
        "opening" => past_opening(chapters, i).map(Skip::Opening),
        "ending" => match past_ending(chapters, i) {
            Some(to) => Some(Skip::Ending(to)),
            None => has_next.then_some(Skip::Next),
        },
        _ => None,
    }
}

/// Whether the next video of a playlist starts by itself when one ends,
/// by the profile's `Autoplay_Next` setting: it does unless that says
/// `ask` or `never`.
pub fn autoplays_next(setting: &str) -> bool {
    !matches!(setting, "ask" | "never")
}

/// What a video that ended offers when the next one didn't start by
/// itself: the way to it, where the setting is to ask.
pub fn at_end(setting: &str, has_next: bool) -> Option<Skip> {
    (setting == "ask" && has_next).then_some(Skip::Next)
}

/// Whether openings and endings are skipped without asking, by the
/// profile's `Autoskip` setting: `always`, `never`, or
/// `after_first_episode`, which skips them in every video of a playlist
/// played through but its first (`place`: where in the playlist the video
/// is, `None` for one played alone).
pub fn autoskips(setting: &str, place: Option<usize>) -> bool {
    match setting {
        "always" => true,
        "after_first_episode" => place.is_some_and(|place| place > 0),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters(list: &[(&str, f64)]) -> Vec<Chapter> {
        list.iter()
            .map(|(kind, position)| Chapter {
                kind: (*kind).to_owned(),
                position: *position,
                ..Chapter::default()
            })
            .collect()
    }

    /// An episode as the site's publishers mark them.
    fn episode() -> Vec<Chapter> {
        chapters(&[
            ("intro_logo", 0.0),
            ("prev_ep_summary", 6.0),
            ("opening", 60.0),
            ("content", 150.0),
            ("ending", 1300.0),
            ("next_ep_summary", 1390.0),
        ])
    }

    #[test]
    fn a_picture_is_cut_out_of_the_sheet() {
        // A sheet of 3 by 2 pictures, 2 by 2 pixels each, every pixel
        // saying where it is.
        let mut sheet = Pixmap::new(PhysicalSize::new(6, 4));
        for (i, pixel) in sheet.as_bytes_mut().chunks_mut(4).enumerate() {
            pixel.copy_from_slice(&[(i % 6) as u8, (i / 6) as u8, 0, 255]);
        }
        let tile = crop(&sheet, 4, 2, 2, 2).unwrap();
        assert_eq!(tile.size(), PhysicalSize::new(2, 2));
        assert_eq!(tile.pixel(0, 0), Some([4, 2, 0, 255]));
        assert_eq!(tile.pixel(1, 1), Some([5, 3, 0, 255]));
        // A sheet smaller than it was said to be.
        assert!(crop(&sheet, 6, 0, 2, 2).is_none());
        assert!(crop(&sheet, 4, 3, 2, 2).is_none());
        assert!(crop(&sheet, 0, 0, 0, 2).is_none());
    }

    #[test]
    fn the_chapter_playing_is_the_last_that_started() {
        let c = episode();
        assert_eq!(current(&c, 0.0), Some(0));
        assert_eq!(current(&c, 59.9), Some(1));
        assert_eq!(current(&c, 60.0), Some(2));
        assert_eq!(current(&c, 5000.0), Some(5));
        // Nothing is marked before the first one starts.
        assert_eq!(current(&chapters(&[("content", 10.0)]), 9.0), None);
        assert_eq!(current(&[], 3.0), None);
    }

    #[test]
    fn a_chapter_goes_by_its_name_or_by_what_it_is() {
        let mut c = episode();
        assert_eq!(label(&c[2]), "Opening");
        assert_eq!(label(&c[1]), "Previous Episode Summary");
        c[3].name = " The heist ".into();
        assert_eq!(label(&c[3]), "The heist");
        c[3] = Chapter {
            kind: "interlude".into(),
            ..Chapter::default()
        };
        assert_eq!(label(&c[3]), "interlude");
        assert_eq!(colour("content"), None);
        assert_eq!(colour("opening"), Some((0xfb, 0xbf, 0x24)));
        assert_eq!(colour("interlude"), Some((0x6b, 0x72, 0x80)));
    }

    #[test]
    fn a_video_starts_after_the_logos_it_opens_with() {
        assert_eq!(after_intro(&episode()), Some(6.0));
        let two = chapters(&[("intro_logo", 0.0), ("intro_logo", 4.0), ("content", 9.0)]);
        assert_eq!(after_intro(&two), Some(9.0));
        // A logo later on is part of the video; one that is all of it too.
        let later = chapters(&[("content", 0.0), ("intro_logo", 4.0), ("content", 9.0)]);
        assert_eq!(after_intro(&later), None);
        assert_eq!(after_intro(&chapters(&[("intro_logo", 0.0)])), None);
        assert_eq!(after_intro(&[]), None);
    }

    #[test]
    fn skipping_an_opening_leads_to_what_follows_it() {
        let c = episode();
        assert_eq!(skip(&c, 61.0, false), Some(Skip::Opening(150.0)));
        // Two openings on end are skipped as one, from either.
        let two = chapters(&[
            ("content", 0.0),
            ("opening", 30.0),
            ("opening", 120.0),
            ("content", 200.0),
        ]);
        assert_eq!(skip(&two, 31.0, false), Some(Skip::Opening(200.0)));
        assert_eq!(skip(&two, 121.0, false), Some(Skip::Opening(200.0)));
        // An opening the video ends on has nothing to skip to.
        let last = chapters(&[("content", 0.0), ("opening", 30.0)]);
        assert_eq!(skip(&last, 31.0, true), None);
        // Nothing to skip in the content.
        assert_eq!(skip(&c, 200.0, true), None);
        assert_eq!(skip(&[], 200.0, true), None);
    }

    #[test]
    fn skipping_an_ending_leads_past_the_next_episodes_summary() {
        let after = chapters(&[
            ("content", 0.0),
            ("ending", 100.0),
            ("next_ep_summary", 190.0),
            ("content", 220.0),
        ]);
        assert_eq!(skip(&after, 101.0, false), Some(Skip::Ending(220.0)));
        // Nothing but the summary after it: the next video, if there is
        // one, and else nothing.
        let c = episode();
        assert_eq!(skip(&c, 1301.0, true), Some(Skip::Next));
        assert_eq!(skip(&c, 1301.0, false), None);
        assert_eq!(Skip::Next.label(), "Next Episode");
    }

    #[test]
    fn the_profile_says_whether_the_next_video_starts_by_itself() {
        assert!(autoplays_next("always"));
        assert!(autoplays_next(""));
        assert!(!autoplays_next("ask"));
        assert!(!autoplays_next("never"));
        // Asking is a button where the video ended, when one follows.
        assert_eq!(at_end("ask", true), Some(Skip::Next));
        assert_eq!(at_end("ask", false), None);
        assert_eq!(at_end("never", true), None);
        assert_eq!(at_end("always", true), None);
    }

    #[test]
    fn the_profile_says_whether_skipping_waits_to_be_asked() {
        assert!(autoskips("always", None));
        assert!(!autoskips("never", Some(4)));
        // The first of a playlist shows its opening; the rest don't.
        assert!(!autoskips("after_first_episode", None));
        assert!(!autoskips("after_first_episode", Some(0)));
        assert!(autoskips("after_first_episode", Some(1)));
        assert!(!autoskips("", Some(1)));
    }
}
