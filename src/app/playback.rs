//! Playing a media page's video: asking for its stream, the controls,
//! the subtitles, and the playback's details.

use std::sync::atomic::Ordering;

use stipple::platform::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
use stipple::prelude::*;
use stipple::video::VideoStatus;

use super::{Account, Hover, MediaPage, PageKind, Playback, State, VIDEO};
use crate::api::{self, Media};
use crate::player::{self, Level, Player, Quality};
use crate::timeline::{self, Skip};

/// A video opened, and what its media came with.
pub(crate) struct Opened {
    pub player: Player,
    /// The media's subtitle tracks, and the fonts they are typeset in.
    pub subtitles: Vec<api::Subtitle>,
    pub fonts: Vec<String>,
    /// The languages the viewer watches in: none for nobody.
    pub languages: Vec<api::ProfileLanguage>,
    pub chapters: Vec<api::manage::Chapter>,
    pub sprites: Option<api::Sprites>,
    /// The viewer's playback settings, when they had to be asked for.
    pub settings: Option<api::Settings>,
}

#[cfg(test)]
impl Opened {
    /// A video whose media came with nothing.
    pub fn bare(player: Player) -> Opened {
        Opened {
            player,
            subtitles: Vec::new(),
            fonts: Vec::new(),
            languages: Vec::new(),
            chapters: Vec::new(),
            sprites: None,
            settings: None,
        }
    }
}

/// The menus of a video's controls, where the bar is too narrow to hold
/// them apart and one button opens them: all of them, each saying what is
/// chosen, or the choices of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Menus,
    Audio,
    Subtitles,
    Speed,
    Quality,
}

/// What the system's media controls are told plays: the video open on the
/// page showing.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    /// The channel's name.
    pub artist: String,
    /// The media's picture, by its address.
    pub artwork: Option<String>,
    pub length: Option<Duration>,
    pub playing: bool,
    pub position: Duration,
    /// How fast it plays, 1 as recorded.
    pub rate: f64,
    /// Whether the playlist it plays through has a video before it, and
    /// one after.
    pub previous: bool,
    pub next: bool,
}

impl NowPlaying {
    /// The commands the controls offer for it: the site's (play, pause,
    /// seeking to a place and by ten seconds), and the playlist's ways
    /// where there is somewhere to go.
    pub fn commands(&self) -> Vec<MediaCommand> {
        let mut commands = vec![
            MediaCommand::Toggle,
            MediaCommand::Stop,
            MediaCommand::SeekTo(Duration::ZERO),
            MediaCommand::SeekForward(SEEK_STEP),
            MediaCommand::SeekBackward(SEEK_STEP),
        ];
        commands.extend(self.previous.then_some(MediaCommand::Previous));
        commands.extend(self.next.then_some(MediaCommand::Next));
        commands
    }
}

/// How far the system's controls skip, as the site has them.
const SEEK_STEP: Duration = Duration::from_secs(10);

/// The app in the system's media controls, and what they were last told
/// of the video: its description is sent again only when it changed.
pub(super) struct Published {
    session: MediaSession,
    described: Option<(NowPlaying, bool)>,
}

/// The track the subtitles come back to when they are turned on again:
/// the one the viewer `picked` here, else the one their languages ask for
/// (`wanted`), else the first; as its place in the subtitles menu, where
/// "off" is the first entry.
fn back_on(picked: Option<usize>, wanted: Option<usize>, tracks: usize) -> usize {
    let track = picked.or(wanted).filter(|i| *i < tracks).unwrap_or(0);
    track + 1
}

/// A subtitle track read, as the video takes it.
enum Loaded {
    Typeset(stipple::video::AssSubtitles),
    Cues(stipple::video::Subtitles),
}

/// Fetch and read a subtitle track, and for a typeset one the media's
/// fonts (side by side; one that doesn't come is done without, the
/// system's of that name standing in).
fn load_subtitles(track: &api::Subtitle, fonts: &[String]) -> Result<Loaded, String> {
    use stipple::video::{AssSubtitles, Subtitles};
    let fonts: Vec<_> = match track.format {
        api::SubtitleFormat::Ass => fonts
            .iter()
            .cloned()
            .map(|url| std::thread::spawn(move || player::file(&url)))
            .collect(),
        api::SubtitleFormat::Srt => Vec::new(),
    };
    let bytes = player::file(&track.url)?;
    Ok(match track.format {
        api::SubtitleFormat::Ass => {
            let mut script = AssSubtitles::parse(&bytes).map_err(|e| e.to_string())?;
            for font in fonts {
                if let Ok(Ok(font)) = font.join() {
                    script = script.font(font);
                }
            }
            Loaded::Typeset(script)
        }
        api::SubtitleFormat::Srt => {
            Loaded::Cues(Subtitles::parse_srt(&bytes).map_err(|e| e.to_string())?)
        }
    })
}

impl MediaPage {
    /// Whether a video follows this one in the playlist it plays through.
    fn has_next(&self) -> bool {
        let queue = self.queue.as_ref();
        queue.is_some_and(|queue| queue.neighbour(true).is_some())
    }
}

impl State {
    /// How videos play for whoever is signed in: their profile's settings
    /// once known, and until then, as for nobody, what the site means by
    /// none.
    pub fn settings(&self) -> api::Settings {
        match &self.settings {
            Some((api, settings)) if api.same_session(&self.api) => settings.clone(),
            _ => api::Settings::default(),
        }
    }

    /// The signed-in user's settings are these.
    pub(crate) fn keep_settings(&mut self, settings: api::Settings) {
        self.settings = Some((self.api.clone(), settings));
    }

    /// Play the media of page `page_id`: ask the platform for its stream
    /// (which counts the view), read it, and start. Asked again (after an
    /// error), it goes on from where the video was. `adult` says the
    /// viewer confirmed being one.
    pub fn play(&mut self, page_id: u64, adult: bool) {
        // While the sign-in an earlier run kept is being looked for, the
        // platform would take the viewer for nobody (no place to go on
        // from, none of their languages, nothing of their own): the video
        // waits, and starts once that answered (`start_held`).
        if matches!(self.account, Account::Restoring) {
            let Some(p) = self.media_page(page_id) else {
                return;
            };
            if p.player().is_none() {
                p.playback = Playback::Starting;
            }
            self.held.retain(|(held, _)| *held != page_id);
            self.held.push((page_id, adult));
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let options = (
            self.volume as f32,
            self.muted,
            self.speed.clone(),
            self.stage_pixels.load(Ordering::Relaxed),
        );
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        // A media being prepared has no stream to ask for yet.
        if p.media.ready().is_some_and(Media::not_ready) {
            return;
        }
        // A video opened anew starts as the viewer's settings say; one
        // asked for again keeps the quality it had.
        let fresh = p.player().is_none();
        let (resume, quality) = match p.player() {
            Some(player) => (Some(player.video.position()), player.quality()),
            None => (None, Quality::Auto),
        };
        // (The last player closes here.)
        p.playback = Playback::Starting;
        // What came with the last video isn't this one's.
        p.chapters.clear();
        p.sprites = None;
        p.hover = None;
        let (channel, key) = (p.channel.clone(), p.key.clone());
        let (volume, muted, speed, box_height) = options;
        // Their settings are asked for with the first video they play.
        let known = matches!(&self.settings, Some((api, _)) if api.same_session(&self.api));
        let wanted = self.settings().playback_quality;
        self.run(
            move |api| {
                let settings = match api.signed_in() && !known {
                    true => api.preferences().ok().map(|profile| profile.settings),
                    false => None,
                };
                let watch = api.watch(&channel, &key, adult)?;
                let files = (watch.subtitles.clone(), watch.fonts.clone());
                let chapters = watch.chapters.clone();
                let sprites = watch.sprites.clone();
                // Nobody's languages are nobody's: the stream's own sound,
                // and the first subtitles.
                let languages = match api.signed_in() {
                    true => watch.languages.clone(),
                    false => Vec::new(),
                };
                let start = resume.unwrap_or(Duration::from_secs_f64(watch.position.max(0.0)));
                // A video that opens on its publisher's logo starts after
                // it, as on the site (unless it goes on from further), and
                // so does one that starts over, left at its end.
                let beginning = timeline::after_intro(&chapters).unwrap_or(0.0);
                let beginning = Duration::from_secs_f64(beginning.max(0.0));
                let start = start.max(beginning);
                let report = {
                    let api = api.clone();
                    move |at: Duration, seconds: u64| {
                        let Some(session) = watch.session.clone() else {
                            return;
                        };
                        let (api, channel, key) = (api.clone(), channel.clone(), key.clone());
                        // Told on the side: nothing waits for the answer.
                        std::thread::spawn(move || {
                            let _ =
                                api.watched(&channel, &key, &session, at.as_secs_f64(), seconds);
                        });
                    }
                };
                let wanted = settings
                    .as_ref()
                    .map_or(wanted, |s| s.playback_quality.clone());
                let options = player::Options {
                    quality,
                    level: Level::of(&wanted).filter(|_| fresh),
                    box_height,
                    volume,
                    muted,
                    beginning,
                    languages: api::sound_languages(&languages),
                    speed,
                    notify: Box::new(move || {
                        handle.update(move |s: &mut State| s.playback_tick(page_id))
                    }),
                    report: Box::new(report),
                };
                let player =
                    Player::open(&watch.stream, start, options).map_err(api::Error::new)?;
                Ok(Opened {
                    player,
                    subtitles: files.0,
                    fonts: files.1,
                    languages,
                    chapters,
                    sprites,
                    settings,
                })
            },
            move |s, result| s.playback_ready(page_id, result),
        );
    }

    pub(crate) fn playback_ready(&mut self, page_id: u64, result: api::Result<Opened>) {
        let showing = self.top().id == page_id;
        let subtitles_off = self.subtitles_off;
        let rate = self.rate;
        if let Ok(Opened {
            settings: Some(settings),
            ..
        }) = &result
        {
            self.keep_settings(settings.clone());
        }
        // (A page closed meanwhile: the player closes with `result`.)
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        p.playback = match result {
            Ok(Opened {
                player,
                subtitles,
                fonts,
                languages,
                chapters,
                sprites,
                ..
            }) => {
                p.chapters = chapters;
                p.sprites = sprites;
                p.preview.take();
                p.skipped.clear();
                if showing {
                    player.video.play();
                }
                // Subtitles show unless the viewer turned them off: the
                // track their languages ask for (see `api::subtitle_for`).
                let wanted = api::subtitle_for(&languages, player.sound_language(), &subtitles);
                let first = wanted.filter(|_| !subtitles_off).map_or(0, |i| i + 1);
                p.subtitle.set_selected(Some(first));
                p.subtitle_wanted = wanted;
                p.subtitle_picked = None;
                p.languages = languages;
                p.subtitles = subtitles;
                p.fonts = fonts;
                p.audio.set_selected(player.sound());
                player.video.set_playback_rate(rate);
                p.speed.set_selected(Some(player::rate_index(rate)));
                p.quality.set_selected(Some(match player.quality() {
                    Quality::Auto => 0,
                    Quality::Fixed(i) => i + 1,
                }));
                Playback::Playing(player)
            }
            Err(e) => Playback::Failed {
                adults_only: e.adults_only(),
                message: e.message,
            },
        };
        self.show_subtitles(page_id);
    }

    /// Play or pause; at the end, play again from the start.
    pub fn toggle_play(&mut self, page_id: u64) {
        let Some(player) = self.media_page(page_id).and_then(|p| p.player()) else {
            return;
        };
        if player.video.is_playing() {
            player.video.pause();
        } else {
            player.video.play();
        }
    }

    /// The seek bar was pressed or dragged to `fraction` of the video. The
    /// video goes there once the drag has stood still a moment: every move
    /// of a drag would otherwise fetch a segment nobody stays to watch.
    pub fn scrub(&mut self, page_id: u64, fraction: f64) {
        let handle = self.handle.clone();
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        p.scrub = Some(fraction.clamp(0.0, 1.0));
        p.scrubs += 1;
        let count = p.scrubs;
        match handle {
            Some(handle) => {
                handle.after(Duration::from_millis(150), move |s: &mut State| {
                    s.scrub_settled(page_id, count);
                });
            }
            None => self.scrub_settled(page_id, count),
        }
    }

    /// The pointer is over the seek bar of page `page_id`, at `hover`, or
    /// left it.
    pub fn hover(&mut self, page_id: u64, hover: Option<Hover>) {
        if let Some(p) = self.media_page(page_id) {
            p.hover = hover;
        }
    }

    fn scrub_settled(&mut self, page_id: u64, count: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        if p.scrubs != count {
            return;
        }
        let Some(fraction) = p.scrub.take() else {
            return;
        };
        if let Some(player) = p.player()
            && let Some(length) = player.video.duration()
        {
            player.video.seek(length.mul_f64(fraction));
        }
    }

    /// Move `seconds` on (or back) in the video.
    pub fn seek_by(&mut self, page_id: u64, seconds: f64) {
        let Some(player) = self.media_page(page_id).and_then(|p| p.player()) else {
            return;
        };
        let length = player.video.duration().unwrap_or(Duration::MAX);
        let at = (player.video.position().as_secs_f64() + seconds).max(0.0);
        player.video.seek(Duration::from_secs_f64(at).min(length));
    }

    /// The way past the opening or the ending playing on page `page_id`,
    /// when there is one: what its Skip button offers.
    pub fn skip_offered(&self, page_id: u64) -> Option<Skip> {
        let page = self.pages.iter().find(|p| p.id == page_id)?;
        let PageKind::Media(p) = &page.kind else {
            return None;
        };
        let video = &p.player()?.video;
        let ended = video.status() == VideoStatus::Ended;
        timeline::skip(&p.chapters, video.position().as_secs_f64(), p.has_next()).or_else(|| {
            // Left at its end with a video after it: the way there.
            let setting = self.settings().autoplay_next;
            timeline::at_end(&setting, p.has_next()).filter(|_| ended)
        })
    }

    /// Take the way past what plays on page `page_id`.
    pub fn skip(&mut self, page_id: u64) {
        match self.skip_offered(page_id) {
            Some(Skip::Opening(to) | Skip::Ending(to)) => {
                if let Some(player) = self.media_page(page_id).and_then(|p| p.player()) {
                    player.video.seek(Duration::from_secs_f64(to));
                }
            }
            Some(Skip::Next) => self.queue_step(page_id, true),
            None => {}
        }
    }

    /// The video of page `page_id` says something changed (four times a
    /// second at most while it plays): what follows its position is seen
    /// to.
    pub(crate) fn playback_tick(&mut self, page_id: u64) {
        self.autoskip(page_id);
        // (The playlists': at its end, the next video.)
        self.playback_changed(page_id);
        self.publish();
    }

    /// What the system's media controls should say plays: the video open
    /// on the page showing, or being opened there (paused at its start
    /// until it is: a playlist going on to its next video stays in the
    /// controls). `None` when the page showing has none. (A video left
    /// under another page is paused, and stays so.)
    pub fn now_playing(&self) -> Option<NowPlaying> {
        let PageKind::Media(p) = &self.top().kind else {
            return None;
        };
        let video = match &p.playback {
            Playback::Playing(player) => Some(&player.video),
            Playback::Starting => None,
            _ => return None,
        };
        let media = p.media.ready();
        let channel = media.and_then(|m| m.channel.as_ref());
        let queue = p.queue.as_ref();
        let told = media
            .map(|m| Duration::from_secs_f64(m.duration.max(0.0)))
            .filter(|length| !length.is_zero());
        Some(NowPlaying {
            title: media.map(|m| m.name.clone()).unwrap_or_default(),
            artist: channel.map(|c| c.name.clone()).unwrap_or_default(),
            artwork: media.and_then(|m| m.poster.clone().or_else(|| m.thumbnail.clone())),
            length: video.and_then(|v| v.duration()).or(told),
            playing: video.is_some_and(|v| v.is_playing() && v.status() != VideoStatus::Ended),
            position: video.map(|v| v.position()).unwrap_or_default(),
            rate: video.map_or(1.0, |v| f64::from(v.playback_rate())),
            previous: queue.is_some_and(|q| q.neighbour(false).is_some()),
            next: p.has_next(),
        })
    }

    /// Tell the system's media controls what plays ([`now_playing`]
    /// (Self::now_playing)), take the app out of them when nothing does.
    /// Called whenever that may have changed: each time the video says so
    /// and each time the window is drawn.
    pub fn publish(&self) {
        // (The tests have no system to tell.)
        if self.handle.is_none() {
            return;
        }
        let mut held = self.session.borrow_mut();
        let Some(now) = self.now_playing() else {
            // (Dropped, the session leaves the controls.)
            *held = None;
            return;
        };
        if held.is_none() {
            // Where the system has no such controls, there is nothing to say.
            *held = MediaSession::new().ok().map(|session| Published {
                session,
                described: None,
            });
        }
        let Some(published) = held.as_mut() else {
            return;
        };
        // Its picture, once it is there: asked for like any other.
        let artwork = now.artwork.as_ref().and_then(|url| self.images.get(url));
        // (What the position doesn't change: the rest is sent each time,
        // which the session takes as nothing new while it plays on.)
        let described = NowPlaying {
            playing: false,
            position: Duration::ZERO,
            rate: 1.0,
            ..now.clone()
        };
        let described = (described, artwork.is_some());
        if published.described.as_ref() != Some(&described) {
            let mut metadata = MediaMetadata::new(now.title.clone()).artist(now.artist.clone());
            if let Some(length) = now.length {
                metadata = metadata.duration(length);
            }
            if let Some(artwork) = artwork {
                metadata = metadata.artwork(artwork);
            }
            published.session.set_metadata(metadata);
            published.session.set_commands(&now.commands());
            published.described = Some(described);
        }
        let state = match now.playing {
            true => PlaybackState::Playing,
            false => PlaybackState::Paused,
        };
        published
            .session
            .set_playback(state, now.position, now.rate);
    }

    /// Whether the app is in the system's media controls.
    #[cfg(test)]
    pub fn published(&self) -> bool {
        self.session.borrow().is_some()
    }

    /// The system's media controls, a media key or a headset asked for
    /// `command`: it is the video's on the page showing.
    pub fn media_command(&mut self, command: MediaCommand) {
        let id = self.top().id;
        // (The playlist's ways need no video open: one may be on its way.)
        match command {
            MediaCommand::Next => self.queue_step(id, true),
            MediaCommand::Previous => self.queue_step(id, false),
            _ => {}
        }
        if let Some(player) = self.media_page(id).and_then(|p| p.player()) {
            let video = &player.video;
            match command {
                MediaCommand::Play => video.play(),
                MediaCommand::Pause | MediaCommand::Stop => video.pause(),
                MediaCommand::Toggle => self.toggle_play(id),
                MediaCommand::SeekTo(at) => video.seek(at.min(video.duration().unwrap_or(at))),
                MediaCommand::SeekForward(by) => self.seek_by(id, by.as_secs_f64()),
                MediaCommand::SeekBackward(by) => self.seek_by(id, -by.as_secs_f64()),
                _ => {}
            }
        }
        self.publish();
    }

    /// Whether the next video of a playlist starts by itself when one
    /// ends: the viewer's setting, which the playlists go by.
    pub fn autoplays_next(&self) -> bool {
        timeline::autoplays_next(&self.settings().autoplay_next)
    }

    /// Take the video playing on page `page_id` past the opening or the
    /// ending it is in, when the viewer's settings say to without asking
    /// (see [`timeline::autoskips`]). Once for each: one gone back to
    /// plays. Only for a viewer whose settings are known: nobody chose to
    /// have anything skipped for whoever isn't signed in, and the site
    /// skips nothing by itself.
    fn autoskip(&mut self, page_id: u64) {
        if !matches!(&self.settings, Some((api, _)) if api.same_session(&self.api)) {
            return;
        }
        let setting = self.settings().autoskip;
        let next = self.autoplays_next();
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let Some(player) = p.player() else {
            return;
        };
        let place = p.queue.as_ref().and_then(|queue| queue.at);
        if !player.video.is_playing() || !timeline::autoskips(&setting, place) {
            return;
        }
        let at = player.video.position().as_secs_f64();
        let Some(chapter) = timeline::current(&p.chapters, at) else {
            return;
        };
        if p.skipped.contains(&chapter) {
            return;
        }
        match timeline::skip(&p.chapters, at, p.has_next()) {
            Some(Skip::Opening(to) | Skip::Ending(to)) => {
                player.video.seek(Duration::from_secs_f64(to));
                p.skipped.push(chapter);
            }
            // The ending is all that is left: on to the next video, where
            // that starts by itself.
            Some(Skip::Next) if next => {
                p.skipped.push(chapter);
                self.queue_step(page_id, true);
            }
            _ => {}
        }
    }

    /// Every video open plays at the volume and silence the state says.
    fn apply_sound(&self) {
        for page in &self.pages {
            if let PageKind::Media(p) = &page.kind
                && let Some(player) = p.player()
            {
                player.video.set_volume(self.volume as f32);
                player.video.set_muted(self.muted);
            }
        }
    }

    pub fn set_volume(&mut self, volume: f64) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = self.volume == 0.0;
        self.apply_sound();
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        // Unmuting at no volume would change nothing to the ear.
        if !self.muted && self.volume == 0.0 {
            self.volume = 0.5;
        }
        self.apply_sound();
    }

    /// Give the window the whole screen, or take it back. In it a video
    /// playing is all the window shows, and has the keyboard.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        if let Some(handle) = &self.handle {
            handle.window(WindowRequest::Fullscreen(fullscreen));
            handle.focus(WindowId::PRIMARY, VIDEO);
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        self.set_fullscreen(!self.fullscreen);
    }

    /// The quality menu of page `page_id` chose: play that rendition.
    pub fn quality_chosen(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let quality = match p.quality.selected() {
            Some(0) | None => Quality::Auto,
            Some(i) => Quality::Fixed(i - 1),
        };
        if let Some(player) = p.player() {
            player.set_quality(quality);
        }
    }

    /// The speed menu of page `page_id` chose: play at that speed, this
    /// video and the ones after it.
    pub fn speed_chosen(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let rate = player::RATES[p.speed.selected().unwrap_or(1).min(player::RATES.len() - 1)];
        if let Some(player) = p.player() {
            player.video.set_playback_rate(rate);
        }
        self.rate = rate;
    }

    /// The subtitles menu of page `page_id` chose. Turning them off, or on
    /// again, is kept for the videos after this one.
    pub fn subtitle_chosen(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let off = matches!(p.subtitle.selected(), Some(0) | None);
        if let Some(track) = p.subtitle.selected().and_then(|i| i.checked_sub(1)) {
            p.subtitle_picked = Some(track);
        }
        self.subtitles_off = off;
        self.show_subtitles(page_id);
    }

    /// The sound menu of page `page_id` chose: play that sound, and the
    /// subtitles that go with it, unless the viewer chose theirs or wants
    /// none.
    pub fn audio_chosen(&mut self, page_id: u64) {
        let follow = !self.subtitles_off;
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let Some(player) = p.player() else {
            return;
        };
        if let Some(sound) = p.audio.selected() {
            player.set_sound(sound);
        }
        let wanted = api::subtitle_for(&p.languages, player.sound_language(), &p.subtitles);
        p.subtitle_wanted = wanted;
        if follow && p.subtitle_picked.is_none() {
            p.subtitle.set_selected(Some(wanted.map_or(0, |i| i + 1)));
            self.show_subtitles(page_id);
        }
    }

    /// Play the next of the sounds of page `page_id`, the first after the
    /// last, and say which.
    pub fn next_audio(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let Some(player) = p.player() else {
            return;
        };
        let sounds = player.sounds();
        if sounds.len() < 2 {
            return;
        }
        let next = player.sound().map_or(0, |i| (i + 1) % sounds.len());
        let said = format!("Audio: {}", sounds[next].label(next));
        p.audio.set_selected(Some(next));
        self.audio_chosen(page_id);
        self.toast(said, ToastKind::Info);
    }

    /// Turn the subtitles of page `page_id` off, or on again.
    pub fn toggle_subtitles(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        if p.subtitles.is_empty() {
            return;
        }
        let next = match p.subtitle.selected() {
            Some(0) | None => back_on(p.subtitle_picked, p.subtitle_wanted, p.subtitles.len()),
            Some(_) => 0,
        };
        p.subtitle.set_selected(Some(next));
        self.subtitle_chosen(page_id);
    }

    /// Show what the subtitles menu of page `page_id` says: nothing, or a
    /// track, fetched with the media's fonts if it is typeset with them.
    fn show_subtitles(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        p.subtitle_choices += 1;
        let choice = p.subtitle_choices;
        let Some(video) = p.player().map(|player| player.video.clone()) else {
            return;
        };
        let track = match p.subtitle.selected() {
            Some(i) if i > 0 => p.subtitles.get(i - 1).cloned(),
            _ => None,
        };
        let Some(track) = track else {
            // (Letting go of one kind lets go of the other.)
            video.set_subtitles(None);
            return;
        };
        let fonts = p.fonts.clone();
        self.run(
            move |_| load_subtitles(&track, &fonts),
            move |s, loaded| {
                let Some(p) = s.media_page(page_id) else {
                    return;
                };
                if p.subtitle_choices != choice {
                    return;
                }
                match loaded {
                    Ok(Loaded::Typeset(script)) => video.set_ass_subtitles(Some(script)),
                    Ok(Loaded::Cues(cues)) => video.set_subtitles(Some(cues)),
                    Err(why) => {
                        p.subtitle.set_selected(Some(0));
                        s.toast(
                            format!("The subtitles couldn't be shown: {why}"),
                            ToastKind::Error,
                        );
                    }
                }
            },
        );
    }

    /// Show `pane` of the menus of page `page_id` over its picture, or
    /// (`None`) put them away.
    pub fn show_pane(&mut self, page_id: u64, pane: Option<Pane>) {
        if let Some(p) = self.media_page(page_id) {
            p.folded = pane;
        }
    }

    /// Open the menus of page `page_id`, or put them away.
    pub fn toggle_pane(&mut self, page_id: u64) {
        if let Some(p) = self.media_page(page_id) {
            p.folded = match p.folded {
                Some(_) => None,
                None => Some(Pane::Menus),
            };
        }
    }

    /// The picture of page `page_id` was pressed: that puts its menus
    /// away when they are open, and else plays or pauses.
    pub fn picture_pressed(&mut self, page_id: u64) {
        match self.media_page(page_id).and_then(|p| p.folded.take()) {
            Some(_) => {}
            None => self.toggle_play(page_id),
        }
    }

    /// `choice` was picked in the menu `pane` shows of page `page_id`: as
    /// if in the menu itself, and the menus are put away.
    pub fn pane_chosen(&mut self, page_id: u64, pane: Pane, choice: usize) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        p.folded = None;
        let menu = match pane {
            Pane::Menus => return,
            Pane::Audio => &mut p.audio,
            Pane::Subtitles => &mut p.subtitle,
            Pane::Speed => &mut p.speed,
            Pane::Quality => &mut p.quality,
        };
        if menu.selected() == Some(choice) {
            return;
        }
        menu.set_selected(Some(choice));
        match pane {
            Pane::Menus => {}
            Pane::Audio => self.audio_chosen(page_id),
            Pane::Subtitles => self.subtitle_chosen(page_id),
            Pane::Speed => self.speed_chosen(page_id),
            Pane::Quality => self.quality_chosen(page_id),
        }
    }

    /// Show the playback's details over the picture of page `page_id`, or
    /// put them away.
    pub fn toggle_stats(&mut self, page_id: u64) {
        if let Some(p) = self.media_page(page_id) {
            p.stats = !p.stats;
        }
    }

    /// The playback's details of page `page_id`: what plays, how it is
    /// decoded and how it arrives, a name and a value a line.
    pub fn stats(&self, page_id: u64) -> Vec<(&'static str, String)> {
        let Some(PageKind::Media(p)) = self.pages.iter().find(|p| p.id == page_id).map(|p| &p.kind)
        else {
            return Vec::new();
        };
        let Some(player) = p.player() else {
            return Vec::new();
        };
        let video = &player.video;
        let seconds = |d: Duration| format!("{:.1} s", d.as_secs_f64());
        let position = video.position();
        let rendition = match player.rendition() {
            Some(v) => format!(
                "{}x{} {}, up to {} kb/s ({})",
                v.width,
                v.height,
                v.codec.name(),
                v.bandwidth / 1000,
                match player.quality() {
                    Quality::Auto => "chosen for you",
                    Quality::Fixed(_) => "your choice",
                }
            ),
            None => "none yet".into(),
        };
        let size = video.size();
        let sound = match video.sound() {
            stipple::video::VideoSound::Plays { codec } => codec,
            stipple::video::VideoSound::None => "none".into(),
            stipple::video::VideoSound::Silent { reason } => format!("silent ({reason})"),
            other => format!("{other:?}"),
        };
        let track = match (player.sound(), player.sounds()) {
            (Some(i), sounds) => format!("{}, {} of {}", sounds[i].label(i), i + 1, sounds.len()),
            _ => "the picture's own".into(),
        };
        let subtitles = match p.subtitle.selected() {
            Some(i) if i > 0 => p.subtitles.get(i - 1).map(|t| {
                let format = match t.format {
                    api::SubtitleFormat::Ass => format!("ASS, {} fonts", p.fonts.len()),
                    api::SubtitleFormat::Srt => "SRT".into(),
                };
                format!("{} ({format})", t.label())
            }),
            _ => None,
        };
        let chapter = match timeline::current(&p.chapters, position.as_secs_f64()) {
            Some(i) => format!(
                "{} ({}, {} of {})",
                timeline::label(&p.chapters[i]),
                p.chapters[i].kind,
                i + 1,
                p.chapters.len()
            ),
            None if p.chapters.is_empty() => "none marked".into(),
            None => "before the first".into(),
        };
        vec![
            ("Video", format!("@{}/{}", p.channel, p.key)),
            ("Status", format!("{:?}", video.status())),
            (
                "Position",
                format!(
                    "{} of {}",
                    seconds(position),
                    seconds(video.duration().unwrap_or_default())
                ),
            ),
            (
                "Fetched ahead",
                seconds(video.buffered().saturating_sub(position)),
            ),
            ("Rendition", rendition),
            ("Picture", format!("{}x{}", size.width, size.height)),
            (
                "Shown in",
                format!(
                    "a box {} pixels high",
                    self.stage_pixels.load(Ordering::Relaxed)
                ),
            ),
            ("Decoder", video.decoder().to_owned()),
            ("Sound", sound),
            ("Sound track", track),
            (
                "Volume",
                match self.muted {
                    true => "muted".into(),
                    false => format!("{:.0}%", self.volume * 100.0),
                },
            ),
            (
                "Connection",
                match player.speed() {
                    0 => "not measured yet".into(),
                    speed => format!("{:.1} Mb/s", speed as f64 / 1e6),
                },
            ),
            ("Speed", player::rate_label(video.playback_rate())),
            ("Subtitles", subtitles.unwrap_or_else(|| "none".into())),
            ("Chapter", chapter),
            (
                "App",
                format!(
                    "ffst-desktop {} on {}",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS
                ),
            ),
        ]
    }

    /// Put the playback's details of page `page_id` on the clipboard.
    pub fn copy_stats(&mut self, page_id: u64) {
        let text: String = self
            .stats(page_id)
            .iter()
            .map(|(name, value)| format!("{name}: {value}\n"))
            .collect();
        use stipple::platform::clipboard::{ClipboardContent, ClipboardKind};
        stipple::core::write_clipboard(ClipboardKind::Clipboard, ClipboardContent::from_text(text));
        self.toast("Copied.", ToastKind::Info);
    }

    /// The subtitles menu of the media page showing, for its widget.
    pub fn subtitle_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.subtitle,
            _ => &mut self.spare_select,
        }
    }

    /// The sound menu of the media page showing, for its widget.
    pub fn audio_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.audio,
            _ => &mut self.spare_select,
        }
    }

    /// The speed menu of the media page showing, for its widget.
    pub fn speed_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.speed,
            _ => &mut self.spare_select,
        }
    }

    /// The quality menu of the media page showing, for its widget.
    pub fn quality_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.quality,
            _ => &mut self.spare_select,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_come_back_to_the_viewers_track() {
        // What they picked here, before what their languages ask for.
        assert_eq!(back_on(Some(2), Some(1), 3), 3);
        assert_eq!(back_on(None, Some(1), 3), 2);
        // Neither: the first.
        assert_eq!(back_on(None, None, 3), 1);
        // (A track the media no longer has.)
        assert_eq!(back_on(Some(5), None, 3), 1);
    }
}
