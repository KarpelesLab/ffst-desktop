//! The app's state and what changes it: the pages open, what each has
//! loaded, who is signed in.
//!
//! Nothing here blocks. Every call to the platform runs on a worker thread
//! ([`State::run`]) and comes back as an update to the state, addressed to
//! the page that asked by its id: a page closed in the meantime just doesn't
//! get its answer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use klbfw::Token;
use stipple::prelude::*;

use crate::api::{self, Api, Channel, Comment, Feed, Media, Playlist, Sort, User};
use crate::auth::{self, Kept, Pending};
use crate::images::Images;
use crate::player::{self, Player, Quality};
use crate::route::{self, Route};

mod channels;
pub use channels::{MinePage, Owner};
mod preferences;

#[cfg(test)]
pub use preferences::Preferences;
pub use preferences::{PreferencesPage, Setting};
pub mod manage;
pub(crate) mod upload;
pub use upload::{FileState, Item, Uploads, UrlStage};

/// The search field's key, to give it the keyboard by.
pub const SEARCH_FIELD: &str = "search";
/// The video's picture's: it takes the player's keys.
pub const VIDEO: &str = "video";

/// Something fetched from the platform.
#[derive(Debug, Clone, PartialEq)]
pub enum Loadable<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn ready_mut(&mut self) -> Option<&mut T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }
}

impl<T> From<api::Result<T>> for Loadable<T> {
    fn from(result: api::Result<T>) -> Self {
        match result {
            Ok(value) => Loadable::Ready(value),
            Err(e) => Loadable::Failed(e.message),
        }
    }
}

/// A list of videos, loaded a page at a time as it's scrolled.
#[derive(Debug)]
pub struct Videos {
    pub items: Vec<Media>,
    /// The last page loaded; 0 before the first.
    pub page: u32,
    pub pages: u32,
    pub total: u64,
    pub loading: bool,
    pub error: Option<String>,
    pub list: ListState,
    /// Counts the times the list started over, so the answer to a request
    /// made before the last one is dropped.
    epoch: u64,
}

impl Videos {
    fn new() -> Self {
        Videos {
            items: Vec::new(),
            page: 0,
            pages: 0,
            total: 0,
            loading: false,
            error: None,
            list: ListState::new(SelectionMode::None),
            epoch: 0,
        }
    }

    /// Whether there may be more to load.
    pub fn has_more(&self) -> bool {
        self.page == 0 || self.page < self.pages
    }

    /// Empty the list, to load it again from its first page.
    fn start_over(&mut self) {
        *self = Videos {
            epoch: self.epoch + 1,
            ..Videos::new()
        };
    }
}

#[derive(Debug)]
pub struct FeedPage {
    pub feed: Feed,
    pub videos: Videos,
}

/// What a channel page lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelTab {
    Videos,
    Playlists,
    /// For the channel's owner: all of its media, and its settings.
    All,
    Settings,
}

#[derive(Debug)]
pub struct ChannelPage {
    /// The channel's key or id, as the page was opened with.
    pub key: String,
    pub channel: Loadable<Channel>,
    pub tab: ChannelTab,
    pub sort: Sort,
    pub videos: Videos,
    /// Loaded the first time the tab is shown.
    pub playlists: Option<Loadable<Vec<Playlist>>>,
    /// What the page holds for the channel's owner.
    pub owner: Owner,
}

#[derive(Debug)]
pub struct MediaPage {
    /// The channel's key or id, and the media's key.
    pub channel: String,
    pub key: String,
    /// What a card already knew stands in until the whole media arrives.
    pub media: Loadable<Media>,
    pub comments: Loadable<Vec<Comment>>,
    pub draft: TextInput,
    pub posting: bool,
    pub playback: Playback,
    /// Where a drag along the seek bar stands, as a fraction of the video,
    /// until it settles and the video is taken there.
    pub scrub: Option<f64>,
    /// Counts the drag's moves, to tell the last from those before it.
    scrubs: u64,
    /// The quality menu: "Auto", then the player's renditions.
    pub quality: Select,
    /// The media's subtitle tracks and fonts, known once it plays.
    pub subtitles: Vec<api::Subtitle>,
    pub fonts: Vec<String>,
    /// The subtitles menu: "Off", then the tracks.
    pub subtitle: Select,
    /// Counts the choices, so a track that arrives after another was
    /// chosen isn't shown.
    subtitle_choices: u64,
    /// The playback's details show over the picture.
    pub stats: bool,
    /// Its video isn't ready yet: the wait for it.
    preparing: manage::Preparing,
}

impl MediaPage {
    fn new(channel: String, key: String, media: Loadable<Media>) -> Self {
        MediaPage {
            channel,
            key,
            media,
            comments: Loadable::Loading,
            draft: TextInput::new(),
            posting: false,
            playback: Playback::Idle,
            scrub: None,
            scrubs: 0,
            quality: Select::new(Some(0)),
            subtitles: Vec::new(),
            fonts: Vec::new(),
            subtitle: Select::new(Some(0)),
            subtitle_choices: 0,
            stats: false,
            preparing: Default::default(),
        }
    }

    /// The video, once there is one.
    pub fn player(&self) -> Option<&Player> {
        match &self.playback {
            Playback::Playing(player) => Some(player),
            _ => None,
        }
    }
}

/// A video opened, with the subtitle tracks and the fonts of its media,
/// and which of the tracks the viewer's languages ask for.
type Playing = (Player, Vec<api::Subtitle>, Vec<String>, Option<usize>);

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

/// Where a media page's video stands.
#[derive(Debug)]
pub enum Playback {
    /// Not asked for.
    Idle,
    /// The platform is being asked for the stream, or the stream is being
    /// read.
    Starting,
    Playing(Player),
    Failed {
        message: String,
        /// The platform wants the viewer to say they are an adult first.
        adults_only: bool,
    },
}

#[derive(Debug)]
pub struct PlaylistPage {
    /// Opened from an address, only its key and its channel's (standing
    /// for the ids) until the platform described it: see `described`.
    pub playlist: Playlist,
    pub described: bool,
    pub channel_name: String,
    pub videos: Videos,
}

#[derive(Debug)]
pub struct FollowingPage {
    pub channels: Loadable<Vec<Channel>>,
}

// A handful of these exist at a time, each built once: not worth boxing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum PageKind {
    Feed(FeedPage),
    Channel(ChannelPage),
    Media(MediaPage),
    Playlist(PlaylistPage),
    Following(FollowingPage),
    /// The signed-in user's own channels.
    Mine(MinePage),
    Preferences(PreferencesPage),
    Manage(manage::ManagePage),
    /// Adding videos: what it shows is the app's ([`State::uploads`]).
    Upload,
}

/// A page on the navigation stack.
#[derive(Debug)]
pub struct Page {
    /// Unique for the run: what answers from the platform are addressed to,
    /// and what the page's scroll position is kept under.
    pub id: u64,
    pub kind: PageKind,
}

impl Page {
    fn videos_mut(&mut self) -> Option<&mut Videos> {
        match &mut self.kind {
            PageKind::Feed(p) => Some(&mut p.videos),
            PageKind::Channel(p) => Some(&mut p.videos),
            PageKind::Playlist(p) => Some(&mut p.videos),
            _ => None,
        }
    }
}

/// A sign-in under way.
#[derive(Debug)]
pub struct SignIn {
    /// The page to approve it on, once the platform gave one.
    pub pending: Option<Pending>,
    pub error: Option<String>,
    /// Set to stop the thread waiting for the approval.
    cancel: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum Account {
    /// Looking for the sign-in an earlier run kept.
    Restoring,
    SignedOut,
    SigningIn(SignIn),
    SignedIn {
        /// `None` until the platform said who the token belongs to.
        user: Option<User>,
        kept: Kept,
    },
}

pub struct State {
    /// Set once the app is built; without it (the tests) nothing is fetched.
    pub handle: Option<AppHandle<State>>,
    pub api: Api,
    pub images: Images,
    pub account: Account,
    /// The signed-in user's own channels (none while that isn't known).
    /// See [`owns`](Self::owns).
    pub mine: Loadable<Vec<Channel>>,
    /// The videos being added to them: files on their way, an address
    /// being fetched.
    pub uploads: Uploads,
    /// The signed-in user's media profile: their content preferences, which
    /// the feeds are filtered by.
    profile: Option<String>,
    /// The navigation stack: the last page shows, the first is the home
    /// feed.
    pub pages: Vec<Page>,
    pub search: TextInput,
    pub toasts: Toasts,
    /// The site's mark, for the bar.
    pub logo: Arc<Svg>,
    /// The pictures on a video's controls.
    pub icons: crate::view::Icons,
    /// How loud videos play, from 0 to 1, and whether they are silenced:
    /// kept from one video to the next.
    pub volume: f64,
    pub muted: bool,
    /// The viewer turned subtitles off: videos start without them.
    pub subtitles_off: bool,
    /// The connection's speed as the last video measured it, in bits a
    /// second (0: not yet), which the next one starts from.
    speed: Arc<AtomicU64>,
    /// How high the box a video shows in was last drawn, in pixels: what
    /// the next one's first rendition is chosen for.
    pub stage_pixels: Arc<AtomicU32>,
    /// The window takes the whole screen, as the window system last said.
    pub fullscreen: bool,
    /// What [`State::video_list`] and [`State::comment_draft`] hand out
    /// when the page showing has no list or no comment field.
    spare_list: ListState,
    spare_input: TextInput,
    spare_select: Select,
    next_id: u64,
}

impl State {
    pub fn new(images: Images) -> Self {
        let mut state = State {
            handle: None,
            api: Api::anonymous(),
            images,
            account: Account::SignedOut,
            mine: Loadable::Ready(Vec::new()),
            uploads: Uploads::default(),
            profile: None,
            pages: Vec::new(),
            search: TextInput::new(),
            toasts: Toasts::new(),
            logo: Arc::new(
                Svg::parse(include_bytes!("../assets/logo.svg")).expect("the logo is an SVG"),
            ),
            icons: crate::view::Icons::new(),
            volume: 1.0,
            muted: false,
            subtitles_off: false,
            speed: Arc::new(AtomicU64::new(0)),
            stage_pixels: Arc::new(AtomicU32::new(540)),
            fullscreen: false,
            spare_list: ListState::new(SelectionMode::None),
            spare_input: TextInput::new(),
            spare_select: Select::new(None),
            next_id: 1,
        };
        state.push(PageKind::Feed(FeedPage {
            feed: Feed::default(),
            videos: Videos::new(),
        }));
        state
    }

    /// The app is up: load the home feed and look for a kept sign-in.
    pub fn start(&mut self, handle: AppHandle<State>) {
        self.attach(handle.clone());
        self.account = Account::Restoring;
        std::thread::spawn(move || {
            let token = auth::restore();
            handle.update(move |s| match token {
                Some(token) => s.use_token(token, Kept::Stored, true),
                None => s.account = Account::SignedOut,
            });
        });
    }

    /// Take the app's handle, which lets the state fetch, and load the home
    /// feed.
    pub(crate) fn attach(&mut self, handle: AppHandle<State>) {
        let images = handle.clone();
        // A picture arrived: build the view again to show it.
        self.images.on_ready(move || images.update(|_| {}));
        self.handle = Some(handle);
        self.load_videos(self.pages[0].id);
    }

    /// Run `work` on a worker thread and give what it returns to `done`, on
    /// the UI thread.
    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Api) -> T + Send + 'static,
        done: impl FnOnce(&mut State, T) + Send + 'static,
    ) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let api = self.api.clone();
        std::thread::spawn(move || {
            let out = work(&api);
            handle.update(move |s| done(s, out));
        });
    }

    pub fn toast(&mut self, message: impl Into<String>, kind: ToastKind) {
        let id = self.toasts.push(message, kind);
        if let Some(handle) = &self.handle {
            self.toasts
                .dismiss_after(id, Duration::from_secs(6), handle, |s: &mut State| {
                    &mut s.toasts
                });
        }
    }

    // ---- Navigation -----------------------------------------------------

    /// The page showing.
    pub fn top(&self) -> &Page {
        self.pages.last().expect("the home page is never closed")
    }

    fn page_mut(&mut self, id: u64) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == id)
    }

    fn push(&mut self, kind: PageKind) -> u64 {
        // A video doesn't play on under another page.
        if let Some(PageKind::Media(p)) = self.pages.last().map(|p| &p.kind)
            && let Some(player) = p.player()
        {
            player.video.pause();
        }
        let id = self.next_id;
        self.next_id += 1;
        self.pages.push(Page { id, kind });
        id
    }

    pub fn can_go_back(&self) -> bool {
        self.pages.len() > 1
    }

    pub fn back(&mut self) {
        if self.can_go_back() {
            self.pages.pop();
        }
    }

    pub fn home(&mut self) {
        self.pages.truncate(1);
        self.search.clear();
    }

    /// The list state of the videos showing, for the list widget.
    pub fn video_list(&mut self) -> &mut ListState {
        match self.pages.last_mut().and_then(Page::videos_mut) {
            Some(videos) => &mut videos.list,
            None => &mut self.spare_list,
        }
    }

    /// The comment being written on the media page showing, for its field.
    pub fn comment_draft(&mut self) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.draft,
            _ => &mut self.spare_input,
        }
    }

    /// Search for what the search field holds (nothing: go home).
    pub fn submit_search(&mut self) {
        let search = self.search.text().trim().to_string();
        if search.is_empty() {
            self.home();
            return;
        }
        // An address of the site (`@channel/video`, a link pasted) is a
        // place to go to, not words to look for.
        if self.open_address(&search) {
            self.search.set_text("");
            return;
        }
        // Searching again from the results replaces them.
        let results = match &self.top().kind {
            PageKind::Feed(p) if !p.feed.search.is_empty() => Some(self.top().id),
            _ => None,
        };
        let id = match results {
            Some(id) => {
                if let Some(PageKind::Feed(p)) = self.page_mut(id).map(|p| &mut p.kind) {
                    p.feed.search = search;
                    p.videos.start_over();
                }
                id
            }
            None => self.push(PageKind::Feed(FeedPage {
                feed: Feed {
                    search,
                    ..Feed::default()
                },
                videos: Videos::new(),
            })),
        };
        self.load_videos(id);
    }

    /// Open a media's page from its card, and play it.
    pub fn open_media(&mut self, media: Media) {
        let channel = match &media.channel {
            Some(c) if !c.key.is_empty() => c.key.clone(),
            _ => media.channel_id.clone(),
        };
        let key = media.key.clone();
        let id = self.push(PageKind::Media(MediaPage::new(
            channel,
            key,
            Loadable::Ready(media),
        )));
        self.load_media(id);
        self.play(id, false);
    }

    /// Open a media's page knowing only where it is: its channel's key and
    /// its own.
    pub fn open_media_at(&mut self, channel: impl Into<String>, key: impl Into<String>) {
        let id = self.push(PageKind::Media(MediaPage::new(
            channel.into(),
            key.into(),
            Loadable::Loading,
        )));
        self.load_media(id);
        self.play(id, false);
    }

    pub fn open_channel(&mut self, key: impl Into<String>) {
        self.open_channel_on(key, ChannelTab::Videos);
    }

    fn open_channel_on(&mut self, key: impl Into<String>, tab: ChannelTab) {
        let id = self.push(PageKind::Channel(ChannelPage {
            key: key.into(),
            channel: Loadable::Loading,
            tab,
            sort: Sort::Latest,
            videos: Videos::new(),
            playlists: None,
            owner: Owner::new(),
        }));
        self.load_channel(id);
    }

    /// Open the page an address on the site leads to (see [`route`]);
    /// `false` when it leads to none.
    pub fn open_address(&mut self, address: &str) -> bool {
        match route::route(address) {
            Some(Route::Home) => self.home(),
            Some(Route::Channel(channel)) => self.open_channel(channel),
            Some(Route::Playlist(channel, key)) => self.open_playlist_at(channel, key),
            Some(Route::Media(channel, key)) => self.open_media_at(channel, key),
            None => return false,
        }
        true
    }

    /// What the window is titled: the page showing, then the app.
    pub fn title(&self) -> String {
        let page = match &self.top().kind {
            PageKind::Feed(p) if p.feed.search.is_empty() => None,
            PageKind::Feed(p) => Some(p.feed.search.as_str()),
            PageKind::Channel(p) => p.channel.ready().map(|c| c.name.as_str()),
            PageKind::Media(p) => p.media.ready().map(|m| m.name.as_str()),
            PageKind::Playlist(p) if p.described => Some(p.playlist.name.as_str()),
            PageKind::Playlist(p) => Some(p.playlist.key.as_str()),
            PageKind::Following(_) => Some("Following"),
            PageKind::Mine(_) => Some("My channels"),
            PageKind::Preferences(_) => Some("Preferences"),
            PageKind::Manage(p) => Some(p.name()),
            PageKind::Upload => Some("Upload"),
        };
        match page {
            Some(page) if !page.is_empty() => format!("{page} - FF.ST"),
            _ => "FF.ST".into(),
        }
    }

    pub fn open_playlist(&mut self, playlist: Playlist, channel_name: String) {
        let id = self.push(PageKind::Playlist(PlaylistPage {
            playlist,
            described: true,
            channel_name,
            videos: Videos::new(),
        }));
        self.load_videos(id);
    }

    /// Open a playlist known by its address only. The platform takes the
    /// keys where it takes ids, so its videos load at once, and what it is
    /// called arrives beside them.
    pub fn open_playlist_at(&mut self, channel: String, key: String) {
        let id = self.push(PageKind::Playlist(PlaylistPage {
            playlist: Playlist {
                id: key.clone(),
                channel_id: channel.clone(),
                key: key.clone(),
                ..Playlist::default()
            },
            described: false,
            channel_name: channel.clone(),
            videos: Videos::new(),
        }));
        self.load_videos(id);
        self.run(
            move |api| (api.playlist(&channel, &key), api.channel(&channel)),
            move |s, (playlist, channel)| s.playlist_described(id, playlist, channel),
        );
    }

    /// (Failing, the page keeps the keys for names: the videos' own
    /// request says what went wrong.)
    pub(crate) fn playlist_described(
        &mut self,
        page_id: u64,
        playlist: api::Result<Playlist>,
        channel: api::Result<Channel>,
    ) {
        let Some(PageKind::Playlist(page)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        if let Ok(playlist) = playlist {
            // Keep asking for its videos the way the first page was.
            page.playlist = Playlist {
                id: page.playlist.id.clone(),
                channel_id: page.playlist.channel_id.clone(),
                ..playlist
            };
            page.described = true;
        }
        if let Ok(channel) = channel
            && !channel.name.is_empty()
        {
            page.channel_name = channel.name;
        }
    }

    pub fn open_following(&mut self) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to see the channels you follow.");
            return;
        }
        if matches!(self.top().kind, PageKind::Following(_)) {
            return;
        }
        let id = self.push(PageKind::Following(FollowingPage {
            channels: Loadable::Loading,
        }));
        self.load_following(id);
    }

    // ---- Loading --------------------------------------------------------

    /// Load the next page of a page's videos, unless that's under way or
    /// there is none.
    pub fn load_videos(&mut self, page_id: u64) {
        enum Source {
            Feed(Feed),
            Playlist(String, String),
        }
        let Some(page) = self.page_mut(page_id) else {
            return;
        };
        let source = match &page.kind {
            PageKind::Feed(p) => Source::Feed(p.feed.clone()),
            PageKind::Channel(p) => match p.channel.ready() {
                Some(channel) => Source::Feed(Feed {
                    sort: p.sort,
                    search: String::new(),
                    channel: Some(channel.id.clone()),
                }),
                // Its videos are asked for by its id, once it's known.
                None => return,
            },
            PageKind::Playlist(p) => {
                Source::Playlist(p.playlist.channel_id.clone(), p.playlist.id.clone())
            }
            _ => return,
        };
        let Some(videos) = page.videos_mut() else {
            return;
        };
        if videos.loading || !videos.has_more() {
            return;
        }
        videos.loading = true;
        videos.error = None;
        let (next, epoch) = (videos.page + 1, videos.epoch);
        let profile = self.profile.clone();
        self.run(
            move |api| match source {
                Source::Feed(feed) => api.feed(&feed, next, profile.as_deref()),
                Source::Playlist(channel, playlist) => {
                    api.playlist_items(&channel, &playlist, next)
                }
            },
            move |s, result| s.videos_loaded(page_id, epoch, result),
        );
    }

    pub(crate) fn videos_loaded(
        &mut self,
        page_id: u64,
        epoch: u64,
        result: api::Result<api::Page<Media>>,
    ) {
        let Some(videos) = self.page_mut(page_id).and_then(Page::videos_mut) else {
            return;
        };
        if videos.epoch != epoch {
            return;
        }
        videos.loading = false;
        match result {
            Ok(page) => {
                videos.page += 1;
                // An empty page is the end, whatever the count said.
                videos.pages = if page.items.is_empty() {
                    videos.page
                } else {
                    page.pages.max(videos.page)
                };
                videos.total = page.total;
                // A media deleted from under a playlist comes back empty.
                videos
                    .items
                    .extend(page.items.into_iter().filter(|m| !m.key.is_empty()));
            }
            Err(e) => videos.error = Some(e.message),
        }
    }

    /// Start a page's videos over in another order.
    pub fn set_sort(&mut self, page_id: u64, sort: Sort) {
        let Some(page) = self.page_mut(page_id) else {
            return;
        };
        match &mut page.kind {
            PageKind::Feed(p) if p.feed.sort != sort => {
                p.feed.sort = sort;
                p.videos.start_over();
            }
            PageKind::Channel(p) if p.sort != sort => {
                p.sort = sort;
                p.videos.start_over();
            }
            _ => return,
        }
        self.load_videos(page_id);
    }

    /// Try again what failed to load on a page.
    pub fn retry(&mut self, page_id: u64) {
        let Some(page) = self.page_mut(page_id) else {
            return;
        };
        match &mut page.kind {
            PageKind::Feed(_) | PageKind::Playlist(_) => self.load_videos(page_id),
            PageKind::Channel(p) => {
                if p.channel.ready().is_some() {
                    self.load_videos(page_id);
                } else {
                    p.channel = Loadable::Loading;
                    self.load_channel(page_id);
                }
            }
            PageKind::Media(p) => {
                if p.media.ready().is_none() {
                    p.media = Loadable::Loading;
                }
                self.load_media(page_id);
            }
            PageKind::Following(p) => {
                p.channels = Loadable::Loading;
                self.load_following(page_id);
            }
            PageKind::Mine(_) => self.refresh_mine(),
            PageKind::Preferences(_) => self.load_preferences(page_id),
            PageKind::Manage(_) => self.reload_manage(page_id),
            PageKind::Upload => self.load_mine(),
        }
    }

    fn load_channel(&mut self, page_id: u64) {
        let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &p.kind) else {
            return;
        };
        let key = p.key.clone();
        self.run(
            move |api| api.channel(&key),
            move |s, result| {
                let Some(PageKind::Channel(p)) = s.page_mut(page_id).map(|p| &mut p.kind) else {
                    return;
                };
                p.channel = result.into();
                let tab = p.tab;
                s.load_videos(page_id);
                // The tab it shows may be waiting for the channel too.
                s.set_channel_tab(page_id, tab);
                s.load_owner(page_id);
            },
        );
    }

    /// Fetch again what the page showing shows.
    pub fn reload(&mut self) {
        let id = self.top().id;
        let Some(page) = self.page_mut(id) else {
            return;
        };
        match &mut page.kind {
            PageKind::Feed(FeedPage { videos, .. })
            | PageKind::Playlist(PlaylistPage { videos, .. }) => {
                videos.start_over();
                self.load_videos(id);
            }
            PageKind::Channel(p) => {
                p.videos.start_over();
                p.playlists = None;
                p.owner.start_over();
                if p.channel.ready().is_none() {
                    p.channel = Loadable::Loading;
                }
                self.load_channel(id);
            }
            PageKind::Media(p) => {
                if p.media.ready().is_none() {
                    p.media = Loadable::Loading;
                }
                self.load_media(id);
            }
            PageKind::Following(_) => self.load_following(id),
            PageKind::Mine(_) => self.refresh_mine(),
            PageKind::Preferences(_) => self.load_preferences(id),
            PageKind::Manage(_) => self.reload_manage(id),
            PageKind::Upload => self.load_mine(),
        }
    }

    /// Put the keyboard in the search field of `window`.
    pub fn focus_search(&mut self, window: WindowId) {
        if let Some(handle) = &self.handle {
            handle.focus(window, SEARCH_FIELD);
        }
    }

    pub fn quit(&mut self) {
        if let Some(handle) = &self.handle {
            handle.exit();
        }
    }

    pub fn set_channel_tab(&mut self, page_id: u64, tab: ChannelTab) {
        let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        p.tab = tab;
        let Some(channel) = p.channel.ready() else {
            return;
        };
        if tab != ChannelTab::Playlists || p.playlists.is_some() {
            return;
        }
        p.playlists = Some(Loadable::Loading);
        let channel_id = channel.id.clone();
        self.run(
            move |api| api.playlists(&channel_id),
            move |s, result| {
                if let Some(PageKind::Channel(p)) = s.page_mut(page_id).map(|p| &mut p.kind) {
                    p.playlists = Some(result.into());
                }
            },
        );
    }

    fn load_media(&mut self, page_id: u64) {
        let Some(PageKind::Media(p)) = self.page_mut(page_id).map(|p| &p.kind) else {
            return;
        };
        let (channel, key) = (p.channel.clone(), p.key.clone());
        self.run(
            move |api| api.media(&channel, &key),
            move |s, result| s.media_loaded(page_id, result),
        );
    }

    fn media_loaded(&mut self, page_id: u64, result: api::Result<Media>) {
        let Some(PageKind::Media(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        match result {
            Ok(media) => p.media = Loadable::Ready(media),
            // What the card knew still shows; say why the rest doesn't.
            Err(e) if p.media.ready().is_some() => {
                self.toast(e.message, ToastKind::Error);
            }
            Err(e) => p.media = Loadable::Failed(e.message),
        }
        self.media_arrived(page_id);
        self.load_comments(page_id);
    }

    fn load_comments(&mut self, page_id: u64) {
        let Some(PageKind::Media(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        let Some(key) = p.media.ready().map(|m| m.comments_key.clone()) else {
            return;
        };
        if key.is_empty() {
            p.comments = Loadable::Ready(Vec::new());
            return;
        }
        self.run(
            move |api| api.comments(&key),
            move |s, result| {
                if let Some(PageKind::Media(p)) = s.page_mut(page_id).map(|p| &mut p.kind) {
                    p.comments = result.into();
                }
            },
        );
    }

    fn load_following(&mut self, page_id: u64) {
        self.run(
            |api| api.following(),
            move |s, result| {
                if let Some(PageKind::Following(p)) = s.page_mut(page_id).map(|p| &mut p.kind) {
                    p.channels = result.into();
                }
            },
        );
    }

    /// Whether the channel with this id or key is one of the signed-in
    /// user's own: one they can upload to and manage.
    pub fn owns(&self, channel: &str) -> bool {
        self.mine
            .ready()
            .is_some_and(|mine| mine.iter().any(|c| c.id == channel || c.key == channel))
    }

    /// Ask again which channels are the signed-in user's.
    pub fn load_mine(&mut self) {
        if !self.signed_in() {
            self.mine = Loadable::Ready(Vec::new());
            return;
        }
        self.mine = Loadable::Loading;
        let api = self.api.clone();
        self.run(Api::my_channels, move |s, result| {
            if s.api.same_session(&api) {
                s.mine = result.into();
                s.owners_known();
            }
        });
    }

    /// Fetch again what depends on who is signed in, on every page open:
    /// what they like and follow, and, when their content preferences are
    /// not the ones the lists were made with, the lists.
    fn reload_personal(&mut self, profile: Option<String>) {
        let lists = self.profile != profile;
        self.profile = profile;
        self.load_mine();
        // Nobody's list of followed channels can stay up.
        if !self.signed_in() {
            self.pages
                .retain(|p| !matches!(p.kind, PageKind::Following(_) | PageKind::Mine(_)));
            // Nor can their preferences.
            self.pages
                .retain(|p| !matches!(p.kind, PageKind::Preferences(_)));
            self.pages
                .retain(|p| !matches!(p.kind, PageKind::Manage(_)));
        }
        let ids: Vec<u64> = self.pages.iter().map(|p| p.id).collect();
        for id in ids {
            let Some(page) = self.page_mut(id) else {
                continue;
            };
            match &mut page.kind {
                PageKind::Media(_) => self.load_media(id),
                PageKind::Channel(p) if p.channel.ready().is_some() => {
                    if lists {
                        p.videos.start_over();
                    }
                    // Its videos follow it.
                    self.load_channel(id);
                }
                PageKind::Following(_) => self.load_following(id),
                PageKind::Feed(p) if lists => {
                    p.videos.start_over();
                    self.load_videos(id);
                }
                _ => {}
            }
        }
    }

    // ---- What the user does ---------------------------------------------

    /// Like the media a page shows, or take the like back.
    pub fn toggle_like(&mut self, page_id: u64) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to like videos.");
            return;
        }
        let Some(PageKind::Media(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        let Some(media) = p.media.ready_mut() else {
            return;
        };
        let like = !media.liked;
        set_liked(media, like);
        let target = media.clone();
        self.run(
            move |api| api.like_media(&target, like),
            move |s, result| {
                let Err(e) = result else { return };
                // It didn't happen: show it as it was.
                if let Some(PageKind::Media(p)) = s.page_mut(page_id).map(|p| &mut p.kind)
                    && let Some(media) = p.media.ready_mut()
                {
                    set_liked(media, !like);
                }
                s.toast(e.message, ToastKind::Error);
            },
        );
    }

    /// Follow a channel, or stop following it.
    pub fn toggle_follow(&mut self, channel_id: String) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to follow channels.");
            return;
        }
        let Some(follow) = self.followed(&channel_id).map(|followed| !followed) else {
            return;
        };
        self.set_followed(&channel_id, follow);
        let id = channel_id.clone();
        self.run(
            move |api| api.follow_channel(&id, follow),
            move |s, result| {
                if let Err(e) = result {
                    s.set_followed(&channel_id, !follow);
                    s.toast(e.message, ToastKind::Error);
                }
            },
        );
    }

    /// Run `f` on every copy of a channel the open pages hold.
    fn each_channel(&mut self, channel_id: &str, mut f: impl FnMut(&mut Channel)) {
        let mut visit = |channel: &mut Channel| {
            if channel.id == channel_id {
                f(channel);
            }
        };
        for page in &mut self.pages {
            match &mut page.kind {
                PageKind::Channel(p) => p.channel.ready_mut().into_iter().for_each(&mut visit),
                PageKind::Media(p) => p
                    .media
                    .ready_mut()
                    .and_then(|m| m.channel.as_mut())
                    .into_iter()
                    .for_each(&mut visit),
                PageKind::Following(p) => p
                    .channels
                    .ready_mut()
                    .into_iter()
                    .flatten()
                    .for_each(&mut visit),
                _ => {}
            }
        }
    }

    fn followed(&mut self, channel_id: &str) -> Option<bool> {
        let mut followed = None;
        self.each_channel(channel_id, |c| followed = followed.or(Some(c.followed)));
        followed
    }

    fn set_followed(&mut self, channel_id: &str, follow: bool) {
        self.each_channel(channel_id, |channel| {
            if channel.followed != follow {
                channel.followed = follow;
                channel.followers = if follow {
                    channel.followers + 1
                } else {
                    channel.followers.saturating_sub(1)
                };
            }
        });
    }

    /// Post the comment written on a media page.
    pub fn post_comment(&mut self, page_id: u64) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to comment.");
            return;
        }
        let Some(PageKind::Media(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        let message = p.draft.text().trim().to_string();
        let Some(media) = p.media.ready().cloned() else {
            return;
        };
        if message.is_empty() || p.posting {
            return;
        }
        p.posting = true;
        self.run(
            move |api| api.post_comment(&media, &message),
            move |s, result| {
                let Some(PageKind::Media(p)) = s.page_mut(page_id).map(|p| &mut p.kind) else {
                    return;
                };
                p.posting = false;
                match result {
                    Ok(()) => {
                        p.draft.clear();
                        if let Some(media) = p.media.ready_mut() {
                            media.comments += 1;
                        }
                        s.load_comments(page_id);
                    }
                    Err(e) => s.toast(e.message, ToastKind::Error),
                }
            },
        );
    }

    // ---- Playing -------------------------------------------------------

    fn media_page(&mut self, page_id: u64) -> Option<&mut MediaPage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => Some(p),
            _ => None,
        }
    }

    /// Play the media of page `page_id`: ask the platform for its stream
    /// (which counts the view), read it, and start. Asked again (after an
    /// error), it goes on from where the video was. `adult` says the
    /// viewer confirmed being one.
    pub fn play(&mut self, page_id: u64, adult: bool) {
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
        let (resume, quality) = match p.player() {
            Some(player) => (Some(player.video.position()), player.quality()),
            None => (None, Quality::Auto),
        };
        // (The last player closes here.)
        p.playback = Playback::Starting;
        let (channel, key) = (p.channel.clone(), p.key.clone());
        let (volume, muted, speed, box_height) = options;
        self.run(
            move |api| {
                let watch = api.watch(&channel, &key, adult)?;
                let files = (watch.subtitles.clone(), watch.fonts.clone());
                // Nobody's languages are nobody's: the stream's own sound,
                // and the first subtitles.
                let languages = match api.signed_in() {
                    true => watch.languages.clone(),
                    false => Vec::new(),
                };
                let start = resume.unwrap_or(Duration::from_secs_f64(watch.position.max(0.0)));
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
                let options = player::Options {
                    quality,
                    box_height,
                    volume,
                    muted,
                    languages: api::sound_languages(&languages),
                    speed,
                    notify: Box::new(move || handle.update(|_| {})),
                    report: Box::new(report),
                };
                let player =
                    Player::open(&watch.stream, start, options).map_err(api::Error::new)?;
                let subtitle = api::subtitle_for(&languages, player.sound_language(), &files.0);
                Ok((player, files.0, files.1, subtitle))
            },
            move |s, result| s.playback_ready(page_id, result),
        );
    }

    fn playback_ready(&mut self, page_id: u64, result: api::Result<Playing>) {
        let showing = self.top().id == page_id;
        let subtitles_off = self.subtitles_off;
        // (A page closed meanwhile: the player closes with `result`.)
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        p.playback = match result {
            Ok((player, subtitles, fonts, subtitle)) => {
                if showing {
                    player.video.play();
                }
                // Subtitles show unless the viewer turned them off: the
                // track their languages ask for (see `api::subtitle_for`).
                let first = subtitle.filter(|_| !subtitles_off).map_or(0, |i| i + 1);
                p.subtitle.set_selected(Some(first));
                p.subtitles = subtitles;
                p.fonts = fonts;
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

    /// The subtitles menu of page `page_id` chose. Turning them off, or on
    /// again, is kept for the videos after this one.
    pub fn subtitle_chosen(&mut self, page_id: u64) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let off = matches!(p.subtitle.selected(), Some(0) | None);
        self.subtitles_off = off;
        self.show_subtitles(page_id);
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
            Some(0) | None => 1,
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
            ("Subtitles", subtitles.unwrap_or_else(|| "none".into())),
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

    /// The quality menu of the media page showing, for its widget.
    pub fn quality_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(p)) => &mut p.quality,
            _ => &mut self.spare_select,
        }
    }

    /// Open an address in the user's browser.
    pub fn open_in_browser(&mut self, url: &str) {
        if let Err(e) = stipple::platform::open_url(url) {
            self.toast(
                format!("The browser couldn't be opened: {e}"),
                ToastKind::Error,
            );
        }
    }

    // ---- The account ----------------------------------------------------

    pub fn signed_in(&self) -> bool {
        matches!(self.account, Account::SignedIn { .. })
    }

    /// Say that something needs an account, with a button to sign in.
    fn ask_to_sign_in(&mut self, message: &str) {
        if !matches!(self.account, Account::SignedOut) {
            return;
        }
        let id = self.toasts.push(message, ToastKind::Info);
        self.toasts.action(id, "Sign in", State::sign_in);
        if let Some(handle) = &self.handle {
            self.toasts
                .dismiss_after(id, Duration::from_secs(8), handle, |s: &mut State| {
                    &mut s.toasts
                });
        }
    }

    /// Start signing in: the user approves it in their browser while a
    /// thread waits for the platform to say so.
    pub fn sign_in(&mut self) {
        if !matches!(self.account, Account::SignedOut) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.account = Account::SigningIn(SignIn {
            pending: None,
            error: None,
            cancel: cancel.clone(),
        });
        let Some(handle) = self.handle.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let outcome = auth::begin().and_then(|pending| {
                let (shown, flag) = (pending.clone(), cancel.clone());
                handle.update(move |s| s.sign_in_pending(&flag, shown));
                auth::wait(&pending, &cancel)
            });
            // Keeping it may wait on the keyring: not on the UI thread. A
            // sign-in cancelled as it was approved isn't kept.
            let outcome = outcome.map(|token| {
                token
                    .filter(|_| !cancel.load(Ordering::Relaxed))
                    .map(|t| (auth::save(&t), t))
            });
            handle.update(move |s| s.sign_in_finished(&cancel, outcome));
        });
    }

    /// The sign-in the thread holding `cancel` works for, if it is still
    /// the one under way.
    fn sign_in_of(&mut self, cancel: &Arc<AtomicBool>) -> Option<&mut SignIn> {
        match &mut self.account {
            Account::SigningIn(sign_in) if Arc::ptr_eq(&sign_in.cancel, cancel) => Some(sign_in),
            _ => None,
        }
    }

    fn sign_in_pending(&mut self, cancel: &Arc<AtomicBool>, pending: Pending) {
        let Some(sign_in) = self.sign_in_of(cancel) else {
            return;
        };
        let url = pending.url.clone();
        sign_in.pending = Some(pending);
        self.open_in_browser(&url);
    }

    fn sign_in_finished(
        &mut self,
        cancel: &Arc<AtomicBool>,
        outcome: api::Result<Option<(Kept, Token)>>,
    ) {
        let Some(sign_in) = self.sign_in_of(cancel) else {
            return;
        };
        match outcome {
            Ok(Some((kept, token))) => self.use_token(token, kept, false),
            Ok(None) => {
                sign_in.pending = None;
                sign_in.error = Some("The sign-in wasn't approved in time.".into());
            }
            Err(e) => {
                sign_in.pending = None;
                sign_in.error = Some(e.message);
            }
        }
    }

    /// Open the sign-in page again (the browser didn't open, or its tab was
    /// closed).
    pub fn reopen_sign_in(&mut self) {
        if let Account::SigningIn(SignIn {
            pending: Some(pending),
            ..
        }) = &self.account
        {
            let url = pending.url.clone();
            self.open_in_browser(&url);
        }
    }

    pub fn cancel_sign_in(&mut self) {
        if let Account::SigningIn(sign_in) = &self.account {
            sign_in.cancel.store(true, Ordering::Relaxed);
            self.account = Account::SignedOut;
        }
    }

    /// Use `token` from now on, and ask the platform whose it is.
    /// `restored` when it was kept by an earlier run rather than just
    /// issued.
    fn use_token(&mut self, token: Token, kept: Kept, restored: bool) {
        self.api = Api::with_token(token, |renewed| {
            auth::save(renewed);
        });
        if !restored {
            self.account = Account::SignedIn { user: None, kept };
        }
        let api = self.api.clone();
        self.run(
            |api| {
                let user = api.user();
                // Their content preferences, if they are somebody.
                let profile = match &user {
                    Ok(Some(_)) => api.media_profile().ok().flatten(),
                    _ => None,
                };
                (user, profile)
            },
            move |s, (result, profile)| {
                // Signed out, or in as someone else, in the meantime.
                if !s.api.same_session(&api) {
                    return;
                }
                match result {
                    Ok(Some(user)) => {
                        s.account = Account::SignedIn {
                            user: Some(user),
                            kept,
                        };
                        s.reload_personal(profile);
                    }
                    // The platform wasn't reached: the token may be fine.
                    Err(e) if e.network => {
                        s.account = Account::SignedIn { user: None, kept };
                    }
                    // A token just issued that names nobody is still the
                    // one the user approved: what it can't do will say so.
                    Ok(None) if !restored => {
                        s.account = Account::SignedIn { user: None, kept };
                        s.reload_personal(profile);
                    }
                    // The token is nobody's (any more).
                    Ok(None) | Err(_) => {
                        s.drop_session();
                        if restored {
                            s.toast("Your sign-in has expired.", ToastKind::Info);
                        } else {
                            s.toast("The sign-in didn't work.", ToastKind::Error);
                        }
                    }
                }
            },
        );
    }

    pub fn sign_out(&mut self) {
        if self.signed_in() {
            self.drop_session();
            self.reload_personal(None);
        }
    }

    fn drop_session(&mut self) {
        self.api = Api::anonymous();
        self.account = Account::SignedOut;
        self.uploads.forget();
        std::thread::spawn(auth::forget);
    }
}

fn set_liked(media: &mut Media, like: bool) {
    if media.liked != like {
        media.liked = like;
        media.likes = if like {
            media.likes + 1
        } else {
            media.likes.saturating_sub(1)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State::new(Images::new(0))
    }

    fn media(key: &str) -> Media {
        Media {
            id: format!("chmed-{key}"),
            channel_id: "chan-1".into(),
            key: key.into(),
            name: format!("Video {key}"),
            channel: Some(Channel {
                id: "chan-1".into(),
                key: "VP-NET".into(),
                name: "VP.NET".into(),
                followers: 4,
                ..Channel::default()
            }),
            ..Media::default()
        }
    }

    fn page(items: &[&str], pages: u32) -> api::Result<api::Page<Media>> {
        Ok(api::Page {
            items: items.iter().map(|k| media(k)).collect(),
            pages,
            total: 5,
        })
    }

    fn home_videos(s: &State) -> &Videos {
        match &s.pages[0].kind {
            PageKind::Feed(p) => &p.videos,
            _ => unreachable!(),
        }
    }

    #[test]
    fn pages_of_videos_append_until_the_last() {
        let mut s = state();
        let id = s.pages[0].id;
        assert!(home_videos(&s).has_more());
        s.videos_loaded(id, 0, page(&["a", "b"], 2));
        assert_eq!(home_videos(&s).items.len(), 2);
        assert!(home_videos(&s).has_more());
        s.videos_loaded(id, 0, page(&["c"], 2));
        assert_eq!(home_videos(&s).items.len(), 3);
        assert!(!home_videos(&s).has_more());
    }

    #[test]
    fn an_empty_page_ends_the_list() {
        let mut s = state();
        let id = s.pages[0].id;
        s.videos_loaded(id, 0, page(&[], 9));
        assert!(!home_videos(&s).has_more());
    }

    #[test]
    fn answers_to_a_list_started_over_are_dropped() {
        let mut s = state();
        let id = s.pages[0].id;
        s.set_sort(id, Sort::Liked);
        // The answer to the request made before the order changed.
        s.videos_loaded(id, 0, page(&["old"], 1));
        assert!(home_videos(&s).items.is_empty());
        s.videos_loaded(id, 1, page(&["new"], 1));
        assert_eq!(home_videos(&s).items[0].key, "new");
    }

    #[test]
    fn a_failed_page_can_be_asked_for_again() {
        let mut s = state();
        let id = s.pages[0].id;
        s.videos_loaded(id, 0, Err(api::Error::new("No network")));
        assert_eq!(home_videos(&s).error.as_deref(), Some("No network"));
        assert!(home_videos(&s).has_more());
    }

    #[test]
    fn searching_opens_results_and_searching_again_replaces_them() {
        let mut s = state();
        s.search.set_text("cats");
        s.submit_search();
        assert_eq!(s.pages.len(), 2);
        s.search.set_text("dogs");
        s.submit_search();
        assert_eq!(s.pages.len(), 2);
        match &s.top().kind {
            PageKind::Feed(p) => assert_eq!(p.feed.search, "dogs"),
            other => panic!("not the results: {other:?}"),
        }
        s.search.set_text("  ");
        s.submit_search();
        assert_eq!(s.pages.len(), 1);
    }

    #[test]
    fn an_address_in_the_search_field_is_gone_to() {
        let mut s = state();
        s.search.set_text(" @DotKino/~U2Mcee ");
        s.submit_search();
        assert_eq!(s.search.text(), "");
        let id = s.top().id;
        match &s.top().kind {
            PageKind::Playlist(p) => {
                assert_eq!(
                    (p.playlist.channel_id.as_str(), p.playlist.id.as_str()),
                    ("DotKino", "U2Mcee")
                );
                assert!(!p.described);
            }
            other => panic!("not the playlist: {other:?}"),
        }
        assert_eq!(s.title(), "U2Mcee - FF.ST");
        s.playlist_described(
            id,
            Ok(Playlist {
                id: "chpls-1".into(),
                channel_id: "chan-1".into(),
                key: "U2Mcee".into(),
                name: "A Series".into(),
                items: 24,
                cover: None,
            }),
            Err(api::Error::new("No network")),
        );
        match &s.top().kind {
            PageKind::Playlist(p) => {
                assert_eq!(p.playlist.items, 24);
                assert_eq!(p.playlist.id, "U2Mcee");
                assert_eq!(p.channel_name, "DotKino");
            }
            other => panic!("not the playlist: {other:?}"),
        }
        assert_eq!(s.title(), "A Series - FF.ST");

        for (address, page) in [
            ("https://ff.st/@VP-NET/Cy1R0b", "media"),
            ("@VP-NET", "channel"),
        ] {
            s.search.set_text(address);
            s.submit_search();
            let is = match &s.top().kind {
                PageKind::Media(_) => "media",
                PageKind::Channel(_) => "channel",
                _ => "other",
            };
            assert_eq!(is, page);
        }
    }

    #[test]
    fn following_is_told_to_every_copy_of_the_channel() {
        let mut s = state();
        s.account = Account::SignedIn {
            user: None,
            kept: Kept::SessionOnly,
        };
        s.open_media(media("a"));
        s.open_channel("VP-NET");
        let channel = media("a").channel.unwrap();
        if let PageKind::Channel(p) = &mut s.pages[2].kind {
            p.channel = Loadable::Ready(channel);
        }
        s.toggle_follow("chan-1".into());
        let PageKind::Media(m) = &s.pages[1].kind else {
            unreachable!()
        };
        let on_media = m.media.ready().unwrap().channel.as_ref().unwrap();
        let PageKind::Channel(c) = &s.pages[2].kind else {
            unreachable!()
        };
        let on_channel = c.channel.ready().unwrap();
        assert!(on_media.followed && on_channel.followed);
        assert_eq!((on_media.followers, on_channel.followers), (5, 5));
    }

    #[test]
    fn liking_needs_an_account() {
        let mut s = state();
        s.open_media(media("a"));
        let id = s.top().id;
        s.toggle_like(id);
        let PageKind::Media(m) = &s.top().kind else {
            unreachable!()
        };
        assert!(!m.media.ready().unwrap().liked);
        assert_eq!(s.toasts.len(), 1);

        s.account = Account::SignedIn {
            user: None,
            kept: Kept::SessionOnly,
        };
        s.toggle_like(id);
        let PageKind::Media(m) = &s.top().kind else {
            unreachable!()
        };
        let media = m.media.ready().unwrap();
        assert!(media.liked);
        assert_eq!(media.likes, 1);
    }

    #[test]
    fn a_cancelled_sign_in_ignores_its_thread() {
        let mut s = state();
        s.sign_in();
        let Account::SigningIn(sign_in) = &s.account else {
            panic!("not signing in");
        };
        let cancel = sign_in.cancel.clone();
        s.cancel_sign_in();
        assert!(cancel.load(Ordering::Relaxed));
        s.sign_in_finished(&cancel, Err(api::Error::new("late")));
        assert!(matches!(s.account, Account::SignedOut));
    }
}
