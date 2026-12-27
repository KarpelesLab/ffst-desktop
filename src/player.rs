//! Plays a media's stream.
//!
//! The platform serves a video as HLS: a playlist of renditions (sizes and
//! codecs), each a list of fragmented MP4 segments, with the sound as a
//! rendition of its own. Stipple's [`Video`] plays segments it is fed and
//! says which it needs next; what is here reads the playlists, chooses the
//! rendition, fetches what is asked for and feeds it:
//!
//! - a thread per track (picture, sound) fetches, so the sound never waits
//!   behind a large picture segment;
//! - another watches the video four times a second: it has the window
//!   drawn again when what it shows has changed, reports the viewing to
//!   the platform, and asks again for data a stalled video still waits for.
//!
//! Nothing of this touches the app's state: the page keeps a [`Player`]
//! and reads it when it draws.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use stipple::video::{
    StreamOptions, StreamTrack, Video, VideoError, VideoFeed, VideoOptions, VideoStatus,
};

use crate::hls::{self, Master, Playlist, Sound, Variant};

/// How far ahead of the position segments are fetched.
const AHEAD: Duration = Duration::from_secs(15);
/// A place asked for this close to the end of the segment just fed means
/// the one after it: the playlist's times and the segments' own differ by
/// rounding.
const SLACK: Duration = Duration::from_millis(500);
/// How often the watching thread looks.
const TICK: Duration = Duration::from_millis(250);
/// How often a viewing in progress is reported.
const REPORT: Duration = Duration::from_secs(10);
/// A video waiting for data this long with nothing being fetched is asked
/// again what it needs.
const STALLED: Duration = Duration::from_secs(3);
/// With no speed measured yet, start no larger than this: the first
/// picture comes sooner, and the second segment is already chosen by what
/// the first measured.
const FIRST_HEIGHT: u32 = 480;

/// The speeds there are to play at, as on the site: times the speed the
/// video was recorded at.
pub const RATES: [f32; 4] = [0.75, 1.0, 1.25, 1.5];

/// What a speed goes by in its menu: `1.25x`.
pub fn rate_label(rate: f32) -> String {
    format!("{rate}x")
}

/// Which of [`RATES`] `rate` is: the nearest.
pub fn rate_index(rate: f32) -> usize {
    let off = |i: &usize| (RATES[*i] - rate).abs();
    (0..RATES.len())
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .unwrap_or(1)
}

/// Which rendition to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    /// The one that fits the picture's box and the connection.
    #[default]
    Auto,
    /// One of [`Player::renditions`].
    Fixed(usize),
}

/// How good a picture a viewer's settings ask for, whatever the video's
/// renditions are: the profile's `Playback_Quality`, when it isn't `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Low,
    Medium,
    High,
}

impl Level {
    /// The setting as the platform says it. `None` for `auto`, and for
    /// what isn't one of its values.
    pub fn of(setting: &str) -> Option<Level> {
        match setting {
            "low" => Some(Level::Low),
            "med" => Some(Level::Medium),
            "high" => Some(Level::High),
            _ => None,
        }
    }

    /// The tallest picture it takes, in lines.
    fn ceiling(self) -> u32 {
        match self {
            Level::Low => 360,
            Level::Medium => 720,
            Level::High => u32::MAX,
        }
    }
}

/// The rendition a `level` means among `variants` (in the player's order,
/// see [`sorted`]): the tallest within its ceiling, in the codec cheapest
/// to decode; the smallest there is when all are over it.
fn at_level(variants: &[Variant], level: Level) -> Option<usize> {
    let within = variants
        .iter()
        .map(|v| v.height)
        .filter(|height| *height <= level.ceiling())
        .max();
    match within {
        Some(height) => variants.iter().position(|v| v.height == height),
        None => (!variants.is_empty()).then_some(0),
    }
}

/// What a player is opened with.
pub struct Options {
    pub quality: Quality,
    /// With [`Quality::Auto`], the level the first rendition is fixed at
    /// instead: the viewer's setting, which the quality menu then shows
    /// and changes like a choice of theirs.
    pub level: Option<Level>,
    /// How high the box the picture will show in is, in pixels.
    pub box_height: u32,
    pub volume: f32,
    pub muted: bool,
    /// Where the video begins when it starts over rather than where it
    /// was asked to (see [`starts_at`]): past its publisher's logo.
    pub beginning: Duration,
    /// The languages the viewer listens in, the preferred first: the
    /// sound is the first of them the stream has, else the stream's own
    /// choice.
    pub languages: Vec<String>,
    /// The connection's speed in bits a second as the last player measured
    /// it (0: not yet), kept up to date by this one.
    pub speed: Arc<AtomicU64>,
    /// Called when the window should be drawn again.
    pub notify: Box<dyn Fn() + Send + Sync>,
    /// Called with the position and the seconds spent playing, every ten
    /// seconds of playing and when playing stops.
    pub report: Box<dyn Fn(Duration, u64) + Send>,
}

/// A stream playing: its video, and the threads that feed it.
pub struct Player {
    pub video: Video,
    shared: Arc<Shared>,
    /// The picture's thread and the sound's, to ask for another rendition
    /// through.
    picture: Sender<Job>,
    sound: Sender<Job>,
    /// Stops the watching thread when dropped.
    stop: Option<Sender<()>>,
    watcher: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

/// What the player's threads share.
struct Shared {
    feed: VideoFeed,
    /// The renditions, smallest first.
    variants: Vec<Variant>,
    /// The sounds there are to choose from, when the sound is apart (none
    /// when it isn't), and which of them plays.
    sounds: Vec<Sound>,
    sound: AtomicUsize,
    quality: Mutex<Quality>,
    /// The height of the box the picture shows in, in pixels.
    box_height: AtomicU32,
    speed: Arc<AtomicU64>,
    /// The rendition of the last segment fed (`usize::MAX`: none yet).
    playing: AtomicUsize,
    /// Renditions this build can't decode.
    unusable: Mutex<Vec<bool>>,
    playlists: Mutex<HashMap<String, Arc<Playlist>>>,
    inits: Mutex<HashMap<String, Arc<[u8]>>>,
    /// Why it stopped feeding, when it did.
    error: Mutex<Option<String>>,
    /// Fetches in progress.
    busy: AtomicUsize,
    /// Tracks whose last segment is fed.
    finished: [AtomicBool; 2],
    /// Tracks to feed again whatever was fed last.
    again: [AtomicBool; 2],
    stopped: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn slot(track: StreamTrack) -> usize {
    usize::from(track == StreamTrack::Audio)
}

/// A fetch that failed: whether trying again could help, and why.
struct Failed {
    again: bool,
    why: String,
}

fn get(url: &str) -> Result<Vec<u8>, Failed> {
    let failed = |again: bool, why: String| Failed { again, why };
    let response = rsurl::Request::get(url)
        .map_err(|e| failed(false, e.to_string()))?
        .connect_timeout(Duration::from_secs(10))
        .max_time(Duration::from_secs(60))
        .send()
        .map_err(|e| failed(true, e.to_string()))?;
    match response.status {
        200 => Ok(response.body),
        // Gone, or not ours to have: the same again won't change it.
        status @ 400..=499 => Err(failed(false, format!("the server answered {status}"))),
        status => Err(failed(true, format!("the server answered {status}"))),
    }
}

/// A file that comes with a media (its subtitles, a font), fetched whole.
pub fn file(url: &str) -> Result<Vec<u8>, String> {
    get(url).map_err(|e| e.why)
}

fn get_text(url: &str) -> Result<String, String> {
    let bytes = get(url).map_err(|e| e.why)?;
    String::from_utf8(bytes).map_err(|_| "This isn't a playlist.".to_owned())
}

/// The order renditions are listed and chosen in: by size, and at one size
/// the cheapest to decode first.
fn sorted(mut variants: Vec<Variant>) -> Vec<Variant> {
    variants.sort_by_key(|v| (v.height, v.codec, v.bandwidth));
    variants
}

/// The rendition to fetch next: the one asked for, or for
/// [`Quality::Auto`] the smallest that fills a box `box_height` pixels
/// high among those a connection of `speed` bits a second carries with
/// room to spare, the largest of them if none fills it.
fn choose(
    variants: &[Variant],
    unusable: &[bool],
    quality: Quality,
    speed: u64,
    box_height: u32,
) -> Option<usize> {
    let usable = |i: &usize| !unusable.get(*i).copied().unwrap_or(false);
    if let Quality::Fixed(i) = quality
        && i < variants.len()
        && usable(&i)
    {
        return Some(i);
    }
    let all: Vec<usize> = (0..variants.len()).filter(usable).collect();
    let lightest = *all.iter().min_by_key(|i| variants[**i].bandwidth)?;
    let (affordable, wanted): (Vec<usize>, u32) = if speed == 0 {
        (all, box_height.min(FIRST_HEIGHT))
    } else {
        // A rendition's bandwidth is its peak; keep three tenths in hand.
        let fits = |i: &usize| variants[*i].bandwidth.saturating_mul(10) <= speed.saturating_mul(7);
        (all.into_iter().filter(fits).collect(), box_height)
    };
    if let Some(i) = affordable.iter().find(|i| variants[**i].height >= wanted) {
        // With no speed known, not one that overshoots the first height.
        if speed != 0 || variants[*i].height <= FIRST_HEIGHT {
            return Some(*i);
        }
    }
    // None fills the box: the largest, in its cheapest codec.
    let limit = if speed == 0 { FIRST_HEIGHT } else { u32::MAX };
    let tallest = affordable
        .iter()
        .map(|i| variants[*i].height)
        .filter(|h| *h <= limit)
        .max();
    match tallest {
        Some(height) => affordable
            .into_iter()
            .find(|i| variants[*i].height == height),
        None => Some(lightest),
    }
}

/// The names renditions go by in the quality menu: their height, and the
/// codec where two share one.
fn labels(variants: &[Variant]) -> Vec<String> {
    variants
        .iter()
        .map(|v| {
            let shared = variants.iter().filter(|o| o.height == v.height).count() > 1;
            if shared && !v.codec.name().is_empty() {
                format!("{}p {}", v.height, v.codec.name())
            } else {
                format!("{}p", v.height)
            }
        })
        .collect()
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    fn fail(&self, why: impl Into<String>) {
        if self.stopped() {
            return;
        }
        *lock(&self.error) = Some(why.into());
        (self.notify)();
    }

    /// Fetch `url`, trying a few times over what may pass.
    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut wait = Duration::from_millis(400);
        let mut tries = 0;
        loop {
            if self.stopped() {
                return Err("stopped".into());
            }
            match get(url) {
                Ok(bytes) => return Ok(bytes),
                Err(e) if !e.again || tries == 3 => return Err(e.why),
                Err(_) => {}
            }
            tries += 1;
            std::thread::sleep(wait);
            wait *= 2;
        }
    }

    fn playlist(&self, url: &str) -> Result<Arc<Playlist>, String> {
        if let Some(list) = lock(&self.playlists).get(url) {
            return Ok(list.clone());
        }
        let text = String::from_utf8(self.fetch(url)?).map_err(|_| "This isn't a playlist.")?;
        let list = Arc::new(hls::playlist(&text, url)?);
        lock(&self.playlists).insert(url.to_owned(), list.clone());
        Ok(list)
    }

    fn init(&self, url: &str) -> Result<Arc<[u8]>, String> {
        if let Some(bytes) = lock(&self.inits).get(url) {
            return Ok(bytes.clone());
        }
        let bytes: Arc<[u8]> = self.fetch(url)?.into();
        lock(&self.inits).insert(url.to_owned(), bytes.clone());
        Ok(bytes)
    }

    /// A segment of `bytes` took `took` to fetch: what that says of the
    /// connection, averaged with what was known.
    fn measured(&self, bytes: usize, took: Duration) {
        // Too small to say: mostly the time to connect.
        if bytes < 64 * 1024 {
            return;
        }
        let sample = (bytes as f64 * 8.0 / took.as_secs_f64().max(0.001)) as u64;
        let known = self.speed.load(Ordering::Relaxed);
        let speed = if known == 0 {
            sample
        } else {
            (known * 2 + sample) / 3
        };
        self.speed.store(speed.max(1), Ordering::Relaxed);
    }

    fn choose(&self) -> Option<usize> {
        choose(
            &self.variants,
            &lock(&self.unusable),
            *lock(&self.quality),
            self.speed.load(Ordering::Relaxed),
            self.box_height.load(Ordering::Relaxed),
        )
    }

    /// `track`'s last segment is fed; when every track's is, so is the
    /// stream.
    fn finish(&self, track: StreamTrack) {
        self.finished[slot(track)].store(true, Ordering::Relaxed);
        let sound_done = self.sounds.is_empty() || self.finished[1].load(Ordering::Relaxed);
        if self.finished[0].load(Ordering::Relaxed) && sound_done {
            self.feed.end();
        }
    }
}

/// What a track's thread is asked: feed from a place on, or (a new
/// rendition was chosen) what is already fed between two places again.
enum Job {
    Need(Duration),
    Refill { from: Duration, until: Duration },
}

/// What a track's thread remembers of what it fed.
#[derive(Default)]
struct Fed {
    /// The init segment in effect.
    init: Option<String>,
    /// Where the last segment fed starts and ends, by its playlist.
    last: Option<(Duration, Duration)>,
}

/// One track's thread: serve what the video asks for until it closes.
fn serve(shared: Arc<Shared>, track: StreamTrack, jobs: Receiver<Job>) {
    let mut fed = Fed::default();
    // The video closing drops the sender it asks through.
    while let Ok(mut job) = jobs.recv() {
        // A place asked for since replaces the ones before it: after a
        // seek, where the video was no longer matters.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        if shared.stopped() {
            return;
        }
        shared.busy.fetch_add(1, Ordering::Relaxed);
        let done = match job {
            Job::Need(from) => feed_at(&shared, track, &mut fed, from, false).map(|_| ()),
            Job::Refill { from, until } => refill(&shared, track, &mut fed, &jobs, from, until),
        };
        shared.busy.fetch_sub(1, Ordering::Relaxed);
        if let Err(why) = done {
            shared.fail(why);
        }
        (shared.notify)();
    }
}

/// Feed again, in the rendition now chosen, the segments after the one
/// `from` is in up to the one `until` is in, unless something else is
/// asked meanwhile.
fn refill(
    shared: &Shared,
    track: StreamTrack,
    fed: &mut Fed,
    jobs: &Receiver<Job>,
    from: Duration,
    until: Duration,
) -> Result<(), String> {
    // Not the segment playing: the video keeps that one.
    let mut at = match feed_at(shared, track, fed, from, true)? {
        Some(end) => end,
        None => return Ok(()),
    };
    while at < until && !shared.stopped() {
        // (Peeking isn't possible: a job taken here is served here.)
        if let Ok(job) = jobs.try_recv() {
            return match job {
                Job::Need(from) => feed_at(shared, track, fed, from, false).map(|_| ()),
                Job::Refill { from, until } => refill(shared, track, fed, jobs, from, until),
            };
        }
        fed.last = None;
        at = match feed_at(shared, track, fed, at, false)? {
            Some(end) => end,
            None => break,
        };
    }
    Ok(())
}

/// Fetch and feed the segment of `track` that `from` is in (`skip`: the one
/// after it instead, fetching nothing for `from` itself). Says where what
/// it fed ends; `None` when there was nothing to feed.
fn feed_at(
    shared: &Shared,
    track: StreamTrack,
    fed: &mut Fed,
    mut from: Duration,
    skip: bool,
) -> Result<Option<Duration>, String> {
    if shared.again[slot(track)].swap(false, Ordering::Relaxed) {
        fed.last = None;
    }
    loop {
        // The rendition, and its playlist.
        let (variant, url) = match track {
            StreamTrack::Audio => {
                let sound = shared.sounds.get(shared.sound.load(Ordering::Relaxed));
                (usize::MAX, sound.ok_or("no sound")?.url.clone())
            }
            _ => {
                let i = shared
                    .choose()
                    .ok_or("None of this video's formats can be played here.")?;
                (i, shared.variants[i].url.clone())
            }
        };
        let list = shared.playlist(&url)?;
        if skip {
            match list.index_at(from) {
                Some(i) => return Ok(Some(list.segments[i].end())),
                None => return Ok(None),
            }
        }
        // Just fed? Then it has this, or means what comes after it.
        if let Some((start, end)) = fed.last
            && start <= from
            && from < end
        {
            if from + SLACK < end {
                return Ok(None);
            }
            from = end;
        }
        let Some(index) = list.index_at(from) else {
            shared.finish(track);
            return Ok(None);
        };
        if fed.init.as_deref() != Some(list.init.as_str()) {
            let bytes = shared.init(&list.init)?;
            match shared.feed.track(track).init(bytes) {
                Ok(()) => fed.init = Some(list.init.clone()),
                // Not a codec this build plays: another rendition, then.
                Err(VideoError::Unsupported(_)) if track == StreamTrack::Video => {
                    lock(&shared.unusable)[variant] = true;
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        let segment = &list.segments[index];
        let started = Instant::now();
        let bytes = shared.fetch(&segment.url)?;
        if shared.stopped() {
            return Ok(None);
        }
        if track == StreamTrack::Video {
            shared.measured(bytes.len(), started.elapsed());
        }
        shared
            .feed
            .track(track)
            .segment(segment.start, bytes)
            .map_err(|e| e.to_string())?;
        fed.last = Some((segment.start, segment.end()));
        if track == StreamTrack::Video {
            shared.playing.store(variant, Ordering::Relaxed);
        }
        if index + 1 == list.segments.len() {
            shared.finish(track);
        }
        return Ok(Some(segment.end()));
    }
}

/// Have the video ask through `jobs`: asking starts over, so what it still
/// waits for is asked again.
fn listen(feed: &VideoFeed, jobs: &[Sender<Job>; 2]) {
    let jobs = jobs.clone();
    feed.on_need(move |track, from| {
        let _ = jobs[slot(track)].send(Job::Need(from));
    });
}

/// The watching thread: see the top of the file.
fn watch(
    video: Video,
    shared: Arc<Shared>,
    jobs: [Sender<Job>; 2],
    stop: Receiver<()>,
    report: Box<dyn Fn(Duration, u64) + Send>,
) {
    let mut shown = None;
    let mut played = Duration::ZERO;
    let mut reported = (Instant::now(), None::<Duration>);
    let mut was_playing = false;
    let mut waiting_since = None::<Instant>;
    let mut last = Instant::now();
    let tell = |played: Duration, reported: &mut (Instant, Option<Duration>)| {
        let position = video.position();
        if reported.1 != Some(position) {
            report(position, played.as_secs());
        }
        *reported = (Instant::now(), Some(position));
    };
    // (Until the player is dropped, and its end of `stop` with it.)
    while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(TICK) {
        let now = Instant::now();
        let status = video.status();
        let playing = status == VideoStatus::Playing;
        if playing {
            played += now - last;
        }
        last = now;

        // Draw again when what the page shows of the video has changed
        // (the picture itself draws without it).
        let state = (
            status.clone(),
            video.position().as_millis() / 250,
            video.buffered().as_secs(),
            video.size(),
            shared.playing.load(Ordering::Relaxed),
            lock(&shared.error).is_some(),
        );
        if shown.as_ref() != Some(&state) {
            shown = Some(state);
            (shared.notify)();
        }

        // The viewing, to the platform.
        if (playing && now - reported.0 >= REPORT) || (was_playing && !playing) {
            tell(played, &mut reported);
        }
        was_playing = playing;

        // Waiting for data nobody is fetching: ask again.
        let waits = matches!(status, VideoStatus::Buffering | VideoStatus::Loading);
        let idle = shared.busy.load(Ordering::Relaxed) == 0 && lock(&shared.error).is_none();
        match (waits && idle, waiting_since) {
            (false, _) => waiting_since = None,
            (true, None) => waiting_since = Some(now),
            (true, Some(since)) if now - since >= STALLED => {
                for again in &shared.again {
                    again.store(true, Ordering::Relaxed);
                }
                listen(&shared.feed, &jobs);
                waiting_since = Some(now);
            }
            _ => {}
        }
    }
    if was_playing {
        tell(played, &mut reported);
    }
}

/// Where a video `length` long starts when asked to start at `start`:
/// there, unless that is within its last ten seconds (not from the
/// credits: a video left at its end starts over), and then at its
/// `beginning`, as one never watched does.
fn starts_at(start: Duration, beginning: Duration, length: Duration) -> Duration {
    let leaves_some = |at: &Duration| *at + Duration::from_secs(10) < length;
    let mut places = [start, beginning].into_iter();
    places.find(leaves_some).unwrap_or(Duration::ZERO)
}

impl Player {
    /// Read the stream at `url` and start feeding a video from it, paused
    /// at `start`. This fetches the playlists: call it off the UI thread.
    pub fn open(url: &str, start: Duration, options: Options) -> Result<Player, String> {
        let master: Master = hls::master(&get_text(url)?, url)?;
        Player::start(master, start, options)
    }

    /// [`open`](Self::open), the stream's playlist already read.
    fn start(master: Master, start: Duration, options: Options) -> Result<Player, String> {
        // The sounds that go with the picture, and which the viewer's
        // languages ask for.
        let (sounds, sound) = match master.variants.first() {
            Some(variant) => {
                let wanted = master.sound_in(variant, &options.languages);
                let sounds = master.sounds_of(variant);
                let sound = sounds.iter().position(|s| Some(*s) == wanted);
                (sounds.into_iter().cloned().collect(), sound.unwrap_or(0))
            }
            None => (Vec::new(), 0),
        };
        let variants = sorted(master.variants);
        let unusable = vec![false; variants.len()];
        let quality = match (options.quality, options.level) {
            (Quality::Auto, Some(level)) => {
                at_level(&variants, level).map_or(Quality::Auto, Quality::Fixed)
            }
            (quality, _) => quality,
        };
        let first = choose(
            &variants,
            &unusable,
            quality,
            options.speed.load(Ordering::Relaxed),
            options.box_height,
        )
        .ok_or("This video has nothing to play.")?;
        // The playlists say how long it is; a segment doesn't.
        let list = hls::playlist(&get_text(&variants[first].url)?, &variants[first].url)?;
        let length = list.length();

        let (video, feed) = Video::open_stream(
            StreamOptions::new()
                .duration(length)
                .separate_audio(!sounds.is_empty())
                .ahead(AHEAD),
            VideoOptions::new().muted(options.muted),
        )
        .map_err(|e| e.to_string())?;
        video.set_volume(options.volume);

        let shared = Arc::new(Shared {
            feed: feed.clone(),
            playlists: Mutex::new(HashMap::from([(
                variants[first].url.clone(),
                Arc::new(list),
            )])),
            variants,
            sounds,
            sound: AtomicUsize::new(sound),
            quality: Mutex::new(quality),
            box_height: AtomicU32::new(options.box_height.max(1)),
            speed: options.speed,
            playing: AtomicUsize::new(usize::MAX),
            unusable: Mutex::new(unusable),
            inits: Mutex::new(HashMap::new()),
            error: Mutex::new(None),
            busy: AtomicUsize::new(0),
            finished: [AtomicBool::new(false), AtomicBool::new(false)],
            again: [AtomicBool::new(false), AtomicBool::new(false)],
            stopped: AtomicBool::new(false),
            notify: options.notify,
        });

        let (video_jobs, video_asked) = mpsc::channel();
        let (sound_jobs, sound_asked) = mpsc::channel();
        let (picture, sound) = (video_jobs.clone(), sound_jobs.clone());
        let jobs = [video_jobs, sound_jobs];
        for (track, asked) in [
            (StreamTrack::Video, video_asked),
            (StreamTrack::Audio, sound_asked),
        ] {
            let shared = shared.clone();
            std::thread::spawn(move || serve(shared, track, asked));
        }
        // Where it starts is the app's to feed; from there the video asks.
        let start = starts_at(start, options.beginning, length);
        if !start.is_zero() {
            video.seek(start);
        }
        let _ = jobs[0].send(Job::Need(start));
        if !shared.sounds.is_empty() {
            let _ = jobs[1].send(Job::Need(start));
        }
        listen(&feed, &jobs);

        let (stop, stopping) = mpsc::channel();
        let watcher = {
            let (video, shared, report) = (video.clone(), shared.clone(), options.report);
            std::thread::spawn(move || watch(video, shared, jobs, stopping, report))
        };
        Ok(Player {
            video,
            shared,
            picture,
            sound,
            stop: Some(stop),
            watcher: Some(watcher),
        })
    }

    /// The sounds there are to choose from, in the stream's order: none
    /// when the sound comes with the picture.
    pub fn sounds(&self) -> &[Sound] {
        &self.shared.sounds
    }

    /// Which of [`sounds`](Self::sounds) plays.
    pub fn sound(&self) -> Option<usize> {
        Some(self.shared.sound.load(Ordering::Relaxed)).filter(|i| *i < self.shared.sounds.len())
    }

    /// The language of the sound playing, where the stream says: `en`,
    /// `eng`.
    pub fn sound_language(&self) -> Option<&str> {
        self.sounds().get(self.sound()?)?.language.as_deref()
    }

    /// Play another of [`sounds`](Self::sounds), from the next segment on
    /// (a few seconds): what is already fetched ahead is fetched again in
    /// it, as for another quality.
    pub fn set_sound(&self, index: usize) {
        if index >= self.shared.sounds.len()
            || self.shared.sound.swap(index, Ordering::Relaxed) == index
        {
            return;
        }
        let _ = self.sound.send(Job::Refill {
            from: self.video.position(),
            until: self.video.buffered(),
        });
    }

    /// The renditions' names, smallest first, as [`Quality::Fixed`] counts
    /// them.
    pub fn renditions(&self) -> Vec<String> {
        labels(&self.shared.variants)
    }

    pub fn quality(&self) -> Quality {
        *lock(&self.shared.quality)
    }

    /// The rendition of the last segment fetched, in
    /// [`renditions`](Self::renditions).
    pub fn playing(&self) -> Option<usize> {
        Some(self.shared.playing.load(Ordering::Relaxed))
            .filter(|i| *i < self.shared.variants.len())
    }

    /// The rendition of the last segment fetched, as its playlist
    /// describes it.
    pub fn rendition(&self) -> Option<&Variant> {
        self.playing().map(|i| &self.shared.variants[i])
    }

    /// The connection's speed as the last segments measured it, in bits a
    /// second (0: not yet).
    pub fn speed(&self) -> u64 {
        self.shared.speed.load(Ordering::Relaxed)
    }

    /// Play another rendition, from the next segment on: what is already
    /// fetched ahead is fetched again in it.
    pub fn set_quality(&self, quality: Quality) {
        if std::mem::replace(&mut *lock(&self.shared.quality), quality) == quality {
            return;
        }
        let _ = self.picture.send(Job::Refill {
            from: self.video.position(),
            until: self.video.buffered(),
        });
    }

    /// How high the box the picture shows in is, in pixels: what
    /// [`Quality::Auto`] fills.
    pub fn set_box_height(&self, pixels: u32) {
        self.shared
            .box_height
            .store(pixels.max(1), Ordering::Relaxed);
    }

    /// Why the stream stopped coming, when it did.
    pub fn error(&self) -> Option<String> {
        lock(&self.shared.error).clone()
    }
}

#[cfg(test)]
impl Player {
    /// A player nothing feeds: a video `length` long that waits for its
    /// first segment for ever, for the tests of what is drawn around one.
    pub fn idle(length: Duration) -> Player {
        Player::idle_with(length, Vec::new())
    }

    /// [`idle`](Self::idle), with `sounds` to choose from.
    pub fn idle_with(length: Duration, sounds: Vec<Sound>) -> Player {
        let (video, feed) = Video::open_stream(
            // (With the sound apart, the sound card would be opened.)
            StreamOptions::new().duration(length),
            VideoOptions::new().muted(true),
        )
        .expect("a stream opens with nothing fed");
        let shared = Arc::new(Shared {
            feed,
            variants: Vec::new(),
            sounds,
            sound: AtomicUsize::new(0),
            quality: Mutex::new(Quality::Auto),
            box_height: AtomicU32::new(1),
            speed: Arc::new(AtomicU64::new(0)),
            playing: AtomicUsize::new(usize::MAX),
            unusable: Mutex::new(Vec::new()),
            playlists: Mutex::new(HashMap::new()),
            inits: Mutex::new(HashMap::new()),
            error: Mutex::new(None),
            busy: AtomicUsize::new(0),
            finished: [AtomicBool::new(false), AtomicBool::new(false)],
            again: [AtomicBool::new(false), AtomicBool::new(false)],
            stopped: AtomicBool::new(false),
            notify: Box::new(|| {}),
        });
        // (Nobody hears what is asked through them.)
        let (picture, _) = mpsc::channel();
        let (sound, _) = mpsc::channel();
        Player {
            video,
            shared,
            picture,
            sound,
            stop: None,
            watcher: None,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.video.pause();
        self.shared.stopped.store(true, Ordering::Relaxed);
        // The watching thread holds the video too: have it let go before
        // this handle goes, so that the video closes here and now.
        drop(self.stop.take());
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hls::Codec;

    #[test]
    fn a_video_left_at_its_end_starts_over_past_its_logo() {
        let seconds = Duration::from_secs;
        let (logo, length) = (seconds(8), seconds(600));
        // Where it was left, while something of it is left to watch.
        assert_eq!(starts_at(seconds(300), logo, length), seconds(300));
        assert_eq!(starts_at(seconds(589), logo, length), seconds(589));
        // Left in its last ten seconds: from its beginning, which is past
        // the logo it opens on.
        assert_eq!(starts_at(seconds(590), logo, length), logo);
        assert_eq!(
            starts_at(seconds(600), Duration::ZERO, length),
            Duration::ZERO
        );
        // (A video that is all logo, or shorter than that, from its start.)
        assert_eq!(starts_at(seconds(9), logo, seconds(12)), Duration::ZERO);
        assert_eq!(
            starts_at(Duration::ZERO, Duration::ZERO, seconds(4)),
            Duration::ZERO
        );
    }

    fn variant(height: u32, codec: Codec, bandwidth: u64) -> Variant {
        Variant {
            url: format!("{height}-{codec:?}.m3u8"),
            bandwidth,
            width: height * 16 / 9,
            height,
            codec,
            audio: None,
        }
    }

    /// What the platform serves, in the order the player keeps it.
    fn ladder() -> Vec<Variant> {
        sorted(vec![
            variant(480, Codec::H264, 1_047_437),
            variant(240, Codec::H264, 399_437),
            variant(360, Codec::H264, 684_705),
            variant(1080, Codec::Av1, 5_337_933),
            variant(1080, Codec::Hevc, 3_566_768),
            variant(720, Codec::H264, 2_076_643),
            variant(160, Codec::H264, 249_504),
        ])
    }

    fn pick(quality: Quality, speed: u64, box_height: u32) -> (u32, Codec) {
        let ladder = ladder();
        let i = choose(&ladder, &[false; 7], quality, speed, box_height).unwrap();
        (ladder[i].height, ladder[i].codec)
    }

    #[test]
    fn renditions_are_listed_smallest_first_and_named() {
        let ladder = ladder();
        assert_eq!(
            labels(&ladder),
            [
                "160p",
                "240p",
                "360p",
                "480p",
                "720p",
                "1080p HEVC",
                "1080p AV1"
            ]
        );
    }

    #[test]
    fn auto_fills_the_box_within_what_the_connection_carries() {
        const FAST: u64 = 50_000_000;
        // The smallest that fills the box, not the largest there is.
        assert_eq!(pick(Quality::Auto, FAST, 580), (720, Codec::H264));
        assert_eq!(pick(Quality::Auto, FAST, 300), (360, Codec::H264));
        // At one size, the cheaper codec.
        assert_eq!(pick(Quality::Auto, FAST, 1080), (1080, Codec::Hevc));
        // A box larger than anything: the largest.
        assert_eq!(pick(Quality::Auto, FAST, 2160), (1080, Codec::Hevc));
        // 2 Mb/s carries 1.4 Mb/s of video: 480p, whatever the box.
        assert_eq!(pick(Quality::Auto, 2_000_000, 1080), (480, Codec::H264));
        // Too slow for any of them: the lightest.
        assert_eq!(pick(Quality::Auto, 100_000, 1080), (160, Codec::H264));
    }

    #[test]
    fn before_a_speed_is_known_auto_starts_modestly() {
        assert_eq!(pick(Quality::Auto, 0, 1080), (480, Codec::H264));
        assert_eq!(pick(Quality::Auto, 0, 200), (240, Codec::H264));
    }

    #[test]
    fn a_fixed_quality_is_kept_unless_it_cant_be_decoded() {
        let ladder = ladder();
        assert_eq!(pick(Quality::Fixed(6), 100_000, 200), (1080, Codec::Av1));
        let mut unusable = [false; 7];
        unusable[6] = true;
        unusable[5] = true;
        let i = choose(&ladder, &unusable, Quality::Fixed(6), 50_000_000, 1080).unwrap();
        assert_eq!(ladder[i].height, 720, "the largest that does decode");
        assert_eq!(choose(&ladder, &[true; 7], Quality::Auto, 0, 480), None);
    }

    #[test]
    fn the_speeds_are_the_sites() {
        let labels: Vec<String> = RATES.iter().map(|r| rate_label(*r)).collect();
        assert_eq!(labels, ["0.75x", "1x", "1.25x", "1.5x"]);
        assert_eq!(rate_index(1.0), 1);
        assert_eq!(rate_index(1.5), 3);
        // One that isn't of them: the nearest.
        assert_eq!(rate_index(2.0), 3);
        assert_eq!(rate_index(0.8), 0);
    }

    #[test]
    fn a_level_names_the_tallest_rendition_within_it() {
        let ladder = ladder();
        let at = |level| {
            let i = at_level(&ladder, level).unwrap();
            (ladder[i].height, ladder[i].codec)
        };
        assert_eq!(at(Level::Low), (360, Codec::H264));
        assert_eq!(at(Level::Medium), (720, Codec::H264));
        // The codec cheapest to decode, where two share the height.
        assert_eq!(at(Level::High), (1080, Codec::Hevc));
        // A video with nothing that small plays in its smallest.
        let large = sorted(vec![
            variant(1080, Codec::Hevc, 3_566_768),
            variant(720, Codec::H264, 2_076_643),
        ]);
        assert_eq!(at_level(&large, Level::Low), Some(0));
        assert_eq!(at_level(&[], Level::High), None);
        // As the platform says them.
        assert_eq!(Level::of("low"), Some(Level::Low));
        assert_eq!(Level::of("med"), Some(Level::Medium));
        assert_eq!(Level::of("high"), Some(Level::High));
        assert_eq!(Level::of("auto"), None);
        assert_eq!(Level::of(""), None);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    fn wait(what: &str, player: &Player, mut ok: impl FnMut() -> bool) {
        let started = Instant::now();
        while !ok() {
            if let Some(error) = player.error() {
                panic!("waiting for {what}: {error}");
            }
            if let VideoStatus::Failed(e) = player.video.status() {
                panic!("waiting for {what}: the video failed: {e}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?} at {:?}, buffered to {:?}",
                player.video.status(),
                player.video.position(),
                player.video.buffered(),
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{what}: after {:.1?}", started.elapsed());
    }

    /// Plays `FFST_STREAM` (a stream's address) when it's set, else the
    /// first video of the home feed, which counts a view of it. Run it
    /// with `STIPPLE_AUDIO=null` to keep the machine's speakers out of it.
    #[test]
    #[ignore = "talks to ff.st and plays a video"]
    fn live_a_stream_plays_seeks_and_changes_quality() {
        let url = std::env::var("FFST_STREAM").unwrap_or_else(|_| {
            let api = crate::api::Api::anonymous();
            let feed = api.feed(&Default::default(), 1, None).unwrap();
            let media = &feed.items[0];
            let channel = media
                .channel
                .as_ref()
                .map_or(media.channel_id.as_str(), |c| &c.key);
            api.watch(channel, &media.key, false).unwrap().stream
        });
        let reports = Arc::new(Mutex::new(Vec::new()));
        let seen = reports.clone();
        // A second sound to switch to: the first again at another
        // address, as if it were in another language.
        let mut master = hls::master(&get_text(&url).unwrap(), &url).unwrap();
        if let Some(first) = master.sounds.first().cloned() {
            master.sounds.push(Sound {
                url: format!("{}?again", first.url),
                language: Some("en".into()),
                ..first
            });
        }
        let player = Player::start(
            master,
            Duration::ZERO,
            Options {
                quality: Quality::Auto,
                level: None,
                box_height: 720,
                volume: 1.0,
                muted: true,
                beginning: Duration::ZERO,
                languages: Vec::new(),
                speed: Arc::new(AtomicU64::new(0)),
                notify: Box::new(|| {}),
                report: Box::new(move |at, seconds| lock(&seen).push((at, seconds))),
            },
        )
        .unwrap();
        let video = player.video.clone();
        let length = video.duration().unwrap();
        println!("{:?} long, renditions {:?}", length, player.renditions());

        wait("the first frame", &player, || video.frame().is_some());
        println!(
            "  {:?}, decoded by {}, sound {:?}",
            video.size(),
            video.decoder(),
            video.sound()
        );
        video.play();
        wait("two seconds played", &player, || {
            video.position() >= Duration::from_secs(2)
        });

        // The other sound, from the next segment on: its playlist is
        // read, and what was fetched ahead is fetched again from it.
        if player.sounds().len() > 1 {
            let other = player.sounds()[1].url.clone();
            assert_eq!(player.sound(), Some(0));
            player.set_sound(1);
            assert_eq!(player.sound_language(), Some("en"));
            wait("the other sound's playlist", &player, || {
                lock(&player.shared.playlists).contains_key(&other)
            });
            let at = video.position();
            wait("ten seconds played into the other sound", &player, || {
                video.position() >= at + Duration::from_secs(10)
            });
            println!("  sound: {:?}", video.sound());
        }

        // Where nothing was fetched.
        let target = length.mul_f64(0.6);
        video.seek(target);
        wait("a seek to six tenths", &player, || {
            video.position() >= target + Duration::from_secs(1)
                && video.status() == VideoStatus::Playing
        });
        println!(
            "  playing {:?}, {} bits a second measured",
            player.playing().map(|i| player.renditions()[i].clone()),
            player.shared.speed.load(Ordering::Relaxed)
        );
        assert!(player.playing().is_some());

        // The smallest rendition, from the next segment on.
        let small = player.shared.variants[0].height;
        player.set_quality(Quality::Fixed(0));
        wait("the smallest rendition's frames", &player, || {
            video.size().height == small
        });

        // And on to the end.
        video.seek(length.saturating_sub(Duration::from_secs(3)));
        wait("the end", &player, || video.status() == VideoStatus::Ended);

        drop(video);
        drop(player);
        let reports = lock(&reports);
        println!("  reported {:?}", *reports);
        assert!(
            !reports.is_empty(),
            "the viewing is reported when playing stops"
        );
    }
}
