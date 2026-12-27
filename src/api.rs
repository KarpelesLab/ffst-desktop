//! The FF.ST REST API: the calls the app makes and the objects they return.
//!
//! Every call blocks, so they are made on worker threads (see
//! [`crate::app::State::run`]). The platform sends numbers as strings as
//! often as not and leaves out or nulls what it has nothing for, so the
//! objects are read field by field from the JSON instead of deserialized.

use klbfw::{Client, Config, Response, RestError, Token, json};
use serde_json::Value;

mod channels;
pub use channels::{BANNER_ASPECT, InPlaylist, Picture, picture_type};
mod preferences;

pub use preferences::{
    AUTOPLAY_NEXT, AUTOSKIP, CONTENTS, Choice, Language, PLAYBACK_QUALITY, Profile,
    ProfileLanguage, Settings, preferred_track, sound_languages, subtitle_for,
};
pub mod manage;
mod upload;
pub use upload::{FromUrl, Job, Uploaded};
pub mod playlists;

pub use playlists::{ExternalLink, PROVIDERS, PlaylistItem, Visibility, detect_link};

/// The API and the site live on the same host.
pub const HOST: &str = "ff.st";
/// The OAuth2 application the app signs in as.
pub const CLIENT_ID: &str = "oaap-egwi4i-jowz-bejg-g7dk-252e4jri";

// The pictures are asked for in the very variations the website asks for.
// The platform renders a variation the first time someone wants it, which
// takes seconds a picture; these are already rendered for whatever was
// looked at on the site.

/// A card's picture.
const THUMBNAIL: &str = "scale_crop=358x180&format=png&alias=thumbnail";
/// What a card's picture is cropped to, height over width.
pub const THUMBNAIL_ASPECT: f64 = 180.0 / 358.0;
/// The picture a media page shows where its player goes: the original's
/// size.
const POSTER: &str = "strip&format=jpeg&alias=fullsize";
/// A playlist's cover (they are portrait).
const COVER: &str = "scale_crop=160x240&format=webp&quality=80&alias=thumb";

/// How many cards a page of results holds.
pub const PAGE_SIZE: u32 = 24;

/// What went wrong, in words the window can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    /// The platform wasn't reached at all (as opposed to it saying no).
    pub network: bool,
    /// The platform's name for what went wrong, when it gave one.
    pub token: Option<String>,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Error {
            message: message.into(),
            network: false,
            token: None,
        }
    }

    /// The platform wants the viewer to say they are an adult first.
    pub fn adults_only(&self) -> bool {
        self.token.as_deref() == Some("error_adult_contents_restricted")
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<RestError> for Error {
    fn from(e: RestError) -> Self {
        let network = matches!(e, RestError::Transport(_) | RestError::Io(_));
        let mut token = None;
        let message = match e {
            RestError::Api {
                message, response, ..
            } => {
                token = response.token;
                message
            }
            RestError::LoginRequired | RestError::NoRefreshToken => {
                "Please sign in to do this.".into()
            }
            RestError::Transport(e) => format!("Couldn't reach {HOST}: {e}"),
            RestError::Http { status, .. } => format!("{HOST} answered with HTTP {status}."),
            other => other.to_string(),
        };
        Error {
            message,
            network,
            token,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The order of a feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Latest,
    Liked,
    Viewed,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Latest, Sort::Liked, Sort::Viewed];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Latest => "Latest",
            Sort::Liked => "Most liked",
            Sort::Viewed => "Most viewed",
        }
    }

    fn param(self) -> &'static str {
        match self {
            Sort::Latest => "Published:desc",
            Sort::Liked => "Likes:desc",
            Sort::Viewed => "Views:desc",
        }
    }
}

/// Which videos a feed lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Feed {
    pub sort: Sort,
    /// Words to search for; empty lists everything.
    pub search: String,
    /// Only this channel's videos (its `Channel__`).
    pub channel: Option<String>,
}

/// One page of a listing.
#[derive(Debug, Clone, Default)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub pages: u32,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Channel {
    /// `Channel__`.
    pub id: String,
    /// The name in its address: `ff.st/@key`.
    pub key: String,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub likes: u64,
    pub liked: bool,
    pub followers: u64,
    pub followed: bool,
    /// Unix time it was made.
    pub created: i64,
    /// Its banner, where it has one and the platform was asked for it.
    pub banner: Option<String>,
    /// The platform said whoever asked may change it (see
    /// [`may_change`]): only where the channel itself was asked for.
    pub manage: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    /// `Channel_Media__`.
    pub id: String,
    pub channel_id: String,
    /// The name in its address: `ff.st/@channel/key`.
    pub key: String,
    pub name: String,
    pub description: String,
    /// Seconds.
    pub duration: f64,
    pub views: u64,
    /// Unix time it was published (or created, if never published).
    pub published: i64,
    pub thumbnail: Option<String>,
    pub poster: Option<String>,
    pub likes: u64,
    pub liked: bool,
    pub comments: u64,
    /// What `Social/Comment` lists this media's comments by.
    pub comments_key: String,
    pub short_link: Option<String>,
    pub channel: Option<Channel>,
    /// The picture's size, where the platform knows it.
    pub width: u32,
    pub height: u32,
    /// Who can see it (`public`, `unlisted`, `private`) and where its
    /// preparation stands (`valid` once it can be watched), in the
    /// platform's words.
    pub visibility: String,
    /// Where the platform is with it: `valid` once it can be played,
    /// `preparing` while it is encoded (see [`Media::not_ready`]).
    pub status: String,
    /// The platform said whoever asked may change it (see
    /// [`may_change`]): only where the media itself was asked for.
    pub manage: bool,
}

/// What the platform hands over to play a media.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Watch {
    /// The stream: an HLS multivariant playlist.
    pub stream: String,
    /// What the viewing is reported under ([`Api::watched`]).
    pub session: Option<String>,
    /// Where the viewer left off, in seconds.
    pub position: f64,
    /// The subtitles the app can show, in the platform's order.
    pub subtitles: Vec<Subtitle>,
    /// The font files that come with the media, for its ASS subtitles.
    pub fonts: Vec<String>,
    /// The languages the viewer watches in (none for nobody), the
    /// preferred first: what its sound and subtitles are chosen by.
    pub languages: Vec<ProfileLanguage>,
    /// The parts its publisher marked along it, in the video's order.
    pub chapters: Vec<manage::Chapter>,
    /// Its sheet of preview pictures, for the seek bar.
    pub sprites: Option<Sprites>,
}

/// The preview pictures of a media: one sheet, a picture of the video
/// every `interval` seconds, laid in rows of `columns` from the top left.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprites {
    /// The sheet.
    pub image: String,
    /// The size of one picture on it, in pixels.
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    /// The seconds from one picture to the next.
    pub interval: f64,
}

impl Sprites {
    /// The picture of the moment `at` seconds in, as the site's player
    /// finds it: where its top left corner is on the sheet. `None` past
    /// the last picture the sheet has room for.
    pub fn tile(&self, at: f64) -> Option<(u32, u32)> {
        let index = (at.max(0.0) / self.interval).floor();
        if index >= f64::from(self.columns) * f64::from(self.rows) {
            return None;
        }
        let index = index as u32;
        Some((
            index % self.columns * self.width,
            index / self.columns * self.height,
        ))
    }
}

/// A subtitle track of a media: a file beside its stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitle {
    pub title: String,
    /// As the platform says it: `en-US`.
    pub language: String,
    pub format: SubtitleFormat,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    /// ASS or SSA: typeset, in the media's fonts.
    Ass,
    Srt,
}

impl Subtitle {
    /// What its menu entry says.
    pub fn label(&self) -> String {
        match (self.title.is_empty(), self.language.is_empty()) {
            (false, _) => self.title.clone(),
            (true, false) => self.language.clone(),
            (true, true) => "Subtitles".into(),
        }
    }
}

impl Media {
    /// The page for this media on the site.
    pub fn web_url(&self) -> String {
        match &self.channel {
            Some(c) => format!("https://{HOST}/@{}/{}", c.key, self.key),
            None => self
                .short_link
                .clone()
                .unwrap_or_else(|| format!("https://{HOST}/")),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playlist {
    /// `Channel_Playlist__`.
    pub id: String,
    pub channel_id: String,
    pub key: String,
    pub name: String,
    pub items: u64,
    pub cover: Option<String>,
    /// Who it is listed for, where the platform said.
    pub visibility: Option<Visibility>,
    /// `Name_Text__`: its name, in every language it has one in.
    pub name_text: String,
    /// What it is about, on other sites.
    pub links: Vec<ExternalLink>,
    /// How many keep it in their watchlist, and whether the user does.
    pub followers: u64,
    pub followed: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Comment {
    pub author: String,
    pub message: String,
    /// Unix time.
    pub date: i64,
    pub likes: u64,
}

/// The signed-in user.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct User {
    pub name: String,
}

/// The API as one user (or nobody) sees it. Clones share the token, so a
/// renewal by one is used by all.
#[derive(Clone)]
pub struct Api {
    client: Client,
    /// What tells one sign-in from the next (see [`Api::same_session`]).
    session: std::sync::Arc<()>,
}

impl std::fmt::Debug for Api {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Api")
            .field("signed_in", &self.signed_in())
            .finish()
    }
}

impl Api {
    /// The API with nobody signed in: public listings and pages only.
    pub fn anonymous() -> Self {
        Api {
            client: Client::with_config(Config::for_host(HOST)),
            session: Default::default(),
        }
    }

    /// The API as the user `token` belongs to. `renewed` hears each new
    /// token the platform issues in its place (on any thread).
    pub fn with_token(token: Token, renewed: impl Fn(&Token) + Send + Sync + 'static) -> Self {
        Api {
            client: Client::with_config(Config::for_host(HOST))
                .with_token(token)
                .on_token_renewed(renewed),
            session: Default::default(),
        }
    }

    /// Whether `other` is a clone of this one: the same user's sign-in, not
    /// a later one or none.
    pub fn same_session(&self, other: &Api) -> bool {
        std::sync::Arc::ptr_eq(&self.session, &other.session)
    }

    pub fn signed_in(&self) -> bool {
        self.client.token().is_some()
    }

    fn get(&self, path: &str, params: Value) -> Result<Response> {
        Ok(self.client.do_request(path, "GET", params)?)
    }

    fn post(&self, path: &str, params: Value) -> Result<Response> {
        Ok(self.client.do_request(path, "POST", params)?)
    }

    /// A page of a feed, filtered by the content preferences of `profile`
    /// (a [`media_profile`](Self::media_profile)) when there is one.
    pub fn feed(&self, feed: &Feed, page: u32, profile: Option<&str>) -> Result<Page<Media>> {
        let mut params = json!({
            "_expand": "/data/Channel",
            "image_variation": THUMBNAIL,
            "results_per_page": PAGE_SIZE,
            "page_no": page,
            "sort": feed.sort.param(),
            "query": {},
        });
        let search = feed.search.trim();
        if !search.is_empty() {
            params["query"] = json!({ "All": search });
        }
        if let Some(channel) = &feed.channel {
            params["Channel__"] = json!(channel);
        }
        if let Some(profile) = profile {
            params["Media_Profile__"] = json!(profile);
        }
        let r = self.get("Channel/Media:search", params)?;
        let items = r.get("data").and_then(Value::as_array);
        Ok(page_of(&r, items.map(Vec::as_slice), media))
    }

    /// A channel, by its key (`VP-NET`) or its id.
    pub fn channel(&self, key: &str) -> Result<Channel> {
        let r = self.get(
            &format!("Channel/{key}"),
            json!({ "image_variation": channels::BANNER }),
        )?;
        let mut channel = channel(r.data.as_ref().unwrap_or(&Value::Null));
        channel.manage = may_change(r.access.as_ref(), &channel.id);
        Ok(channel)
    }

    /// A playlist of a channel, each by its key or its id. Unlike
    /// [`channel_playlists`](Self::channel_playlists), this also finds an
    /// unlisted one.
    pub fn playlist(&self, channel: &str, key: &str) -> Result<Playlist> {
        let r = self.get(
            &format!("Channel/{channel}/Playlist/{key}"),
            json!({ "image_variation": [COVER] }),
        )?;
        Ok(playlist(r.data.as_ref().unwrap_or(&Value::Null)))
    }

    /// One media with its channel, by the channel's key or id and its key.
    pub fn media(&self, channel: &str, key: &str) -> Result<Media> {
        let r = self.get(
            &format!("Channel/{channel}/Media/{key}"),
            json!({ "_expand": "/Channel", "image_variation": [THUMBNAIL, POSTER] }),
        )?;
        let mut media = media(r.data.as_ref().unwrap_or(&Value::Null));
        // (The answer says it of the media and of its channel.)
        let access = r.access.as_ref();
        media.manage = may_change(access, &media.id) || may_change(access, &media.channel_id);
        Ok(media)
    }

    /// Start watching a media: the platform counts the view and says where
    /// its stream is. `adult` says the viewer confirmed they are one, which
    /// the platform asks for before some media ([`Error::adults_only`]).
    pub fn watch(&self, channel: &str, key: &str, adult: bool) -> Result<Watch> {
        let mut params = json!({ "image_variation": THUMBNAIL });
        if adult {
            params["over18"] = json!(true);
        }
        let r = self.post(&format!("Channel/{channel}/Media/{key}:watch"), params)?;
        r.data
            .as_ref()
            .and_then(watch)
            .ok_or_else(|| Error::new("This video can't be played yet."))
    }

    /// Say how far a viewing ([`Watch::session`]) has got, and how many
    /// seconds of it were spent playing.
    pub fn watched(
        &self,
        channel: &str,
        key: &str,
        session: &str,
        position: f64,
        seconds: u64,
    ) -> Result<()> {
        self.post(
            &format!("Channel/{channel}/Media/{key}:updatePosition"),
            json!({ "Media_WatchSession__": session, "position": position, "watchTime": seconds }),
        )?;
        Ok(())
    }

    /// The comments on a media, by its [`Media::comments_key`].
    pub fn comments(&self, key: &str) -> Result<Vec<Comment>> {
        let r = self.get("Social/Comment", json!({ "key": key }))?;
        Ok(list(r.data.as_ref(), comment))
    }

    pub fn post_comment(&self, media: &Media, message: &str) -> Result<()> {
        let path = format!("Channel/{}/Media/{}:comment", media.channel_id, media.id);
        self.post(&path, json!({ "message": message }))?;
        Ok(())
    }

    /// Like a media, or take the like back.
    pub fn like_media(&self, media: &Media, like: bool) -> Result<()> {
        let verb = if like { "like" } else { "unlike" };
        let path = format!("Channel/{}/Media/{}:{verb}", media.channel_id, media.id);
        self.post(&path, json!({}))?;
        Ok(())
    }

    /// Follow a channel, or stop following it.
    pub fn follow_channel(&self, channel_id: &str, follow: bool) -> Result<()> {
        let verb = if follow { "follow" } else { "unfollow" };
        self.post(&format!("Channel/{channel_id}:{verb}"), json!({}))?;
        Ok(())
    }

    /// The channels the user follows.
    pub fn following(&self) -> Result<Vec<Channel>> {
        let r = self.get("Channel", json!({ "Followed": true }))?;
        Ok(list(r.data.as_ref(), channel))
    }

    /// The signed-in user's own channels: those they can upload to and
    /// manage.
    pub fn my_channels(&self) -> Result<Vec<Channel>> {
        let r = self.get("Channel", json!({}))?;
        Ok(list(r.data.as_ref(), channel))
    }

    /// The signed-in user's media profile: what holds their content
    /// preferences (which audiences they want listed), by its id.
    pub fn media_profile(&self) -> Result<Option<String>> {
        let r = self.get("Media/Profile/@", json!({}))?;
        Ok(r.data.as_ref().and_then(|d| optional(d, "Media_Profile__")))
    }

    /// Who is signed in; `None` when the token is nobody's.
    pub fn user(&self) -> Result<Option<User>> {
        let r = self.get("User:get", json!({}))?;
        Ok(r.data.as_ref().filter(|d| d.is_object()).map(user))
    }
}

/// Whether an answer's `access` says whoever asked may change the object
/// `id`: the right to write, to administer, or the owner's. This is how
/// the site decides to show an owner what is theirs to do.
pub fn may_change(access: Option<&Value>, id: &str) -> bool {
    let available = access.and_then(|a| a[id]["available"].as_str());
    !id.is_empty() && matches!(available, Some("W" | "A" | "O"))
}

/// A string field: text as it is, a number as its digits, anything else
/// empty.
fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A string field that may be missing.
fn optional(v: &Value, key: &str) -> Option<String> {
    Some(text(v, key)).filter(|s| !s.is_empty())
}

/// A number, sent as one or as a string of one.
fn number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn count(v: &Value) -> u64 {
    number(v).max(0.0) as u64
}

/// Whether a `Liked` / `Followed` field says yes: the platform sends null
/// for no (and for nobody signed in), and a flag or a date for yes.
fn flag(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !matches!(s.as_str(), "" | "0" | "N" | "false"),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

/// A platform timestamp (`{unix: …, iso: …}`) as Unix seconds.
fn unix(v: &Value) -> i64 {
    number(&v["unix"]) as i64
}

fn list<T>(data: Option<&Value>, read: impl Fn(&Value) -> T) -> Vec<T> {
    data.and_then(Value::as_array)
        .map(|items| items.iter().map(read).collect())
        .unwrap_or_default()
}

fn page_of<T>(r: &Response, items: Option<&[Value]>, read: impl Fn(&Value) -> T) -> Page<T> {
    let paging = r.paging.as_ref().unwrap_or(&Value::Null);
    Page {
        items: items.unwrap_or_default().iter().map(read).collect(),
        pages: count(&paging["page_max"]) as u32,
        total: count(&paging["count"]),
    }
}

fn channel(v: &Value) -> Channel {
    Channel {
        id: text(v, "Channel__"),
        key: text(v, "Key"),
        name: text(v, "Name"),
        description: text(v, "Description"),
        icon: optional(v, "Icon"),
        likes: count(&v["Likes"]["Like_Count"]),
        liked: flag(&v["Likes"]["Liked"]),
        followers: count(&v["Follows"]["Follow_Count"]),
        followed: flag(&v["Follows"]["Followed"]),
        created: unix(&v["Created"]),
        banner: channels::banner(v),
        manage: false,
    }
}

fn media(v: &Value) -> Media {
    let preview = &v["Preview"][0]["Media"];
    let published = match unix(&v["Published"]) {
        0 => unix(&v["Created"]),
        at => at,
    };
    Media {
        id: text(v, "Channel_Media__"),
        channel_id: text(v, "Channel__"),
        key: text(v, "Key"),
        name: text(v, "Name"),
        description: text(v, "Description"),
        duration: number(&v["Duration"]),
        views: count(&v["Views"]),
        published,
        thumbnail: optional(preview, "thumbnail").or_else(|| optional(preview, "Url")),
        poster: optional(preview, "fullsize"),
        likes: count(&v["Likes"]["Like_Count"]),
        liked: flag(&v["Likes"]["Liked"]),
        comments: count(&v["Comments"]["Comment_Count"]),
        comments_key: text(&v["Comments"], "Key"),
        short_link: optional(v, "ShortLink"),
        channel: v["Channel"].is_object().then(|| channel(&v["Channel"])),
        width: count(&v["Width"]) as u32,
        height: count(&v["Height"]) as u32,
        visibility: text(v, "Visibility"),
        status: text(v, "Status"),
        manage: false,
    }
}

fn watch(v: &Value) -> Option<Watch> {
    let urls = v["Urls"].as_object()?;
    // The media as it was uploaded, before any other version of it.
    let stream = urls
        .get("original")
        .into_iter()
        .chain(urls.values())
        .find_map(|u| u.as_str().filter(|u| !u.is_empty()))?;
    let files = v["Files"].as_array().into_iter().flatten();
    Some(Watch {
        stream: stream.to_owned(),
        session: optional(v, "Media_WatchSession__"),
        position: number(&v["Position"]),
        subtitles: files.clone().filter_map(subtitle).collect(),
        fonts: files.filter_map(font).collect(),
        languages: preferences::profile_languages(Some(&v["Profile_Languages"])),
        chapters: chapters(&v["Chapters"]),
        sprites: sprites(&v["Sprites"]),
    })
}

/// A media's sheet of preview pictures: its address, and how it is laid
/// out, which the platform says as a query string
/// (`size=178x100&tile=10x5&interval=5`: each picture's size, how many
/// across and down, the seconds between two). `None` when any of it is
/// missing or makes no sheet.
fn sprites(v: &Value) -> Option<Sprites> {
    let params = v["Param"].as_str()?;
    let param = |name: &str| {
        params
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    };
    let pair = |name: &str| -> Option<(u32, u32)> {
        let (a, b) = param(name)?.split_once('x')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    };
    let (width, height) = pair("size")?;
    let (columns, rows) = pair("tile")?;
    let interval: f64 = param("interval")?.parse().ok()?;
    let sheet = width > 0 && height > 0 && columns > 0 && rows > 0 && interval > 0.0;
    Some(Sprites {
        image: optional(v, "Image").filter(|_| sheet)?,
        width,
        height,
        columns,
        rows,
        interval,
    })
}

/// A media's chapters as the answer to watching it carries them: in the
/// video's order, whatever order they come in.
fn chapters(v: &Value) -> Vec<manage::Chapter> {
    let mut chapters = list(Some(v), |c| manage::Chapter {
        id: text(c, "Channel_Media_Chapter__"),
        kind: text(c, "Type"),
        position: number(&c["Position"]),
        name: text(c, "Name"),
    });
    chapters.sort_by(|a, b| a.position.total_cmp(&b.position));
    chapters
}

/// A subtitle file of the kinds the app shows. The platform also has
/// picture subtitles (PGS, VobSub), which it doesn't.
fn subtitle(file: &Value) -> Option<Subtitle> {
    if file["type"].as_str() != Some("subs") {
        return None;
    }
    let format = match file["format"].as_str()? {
        "ass" | "ssa" => SubtitleFormat::Ass,
        "subrip" | "srt" => SubtitleFormat::Srt,
        _ => return None,
    };
    Some(Subtitle {
        title: text(file, "title"),
        language: text(file, "language"),
        format,
        url: optional(file, "url")?,
    })
}

/// A file attached to the media that is a font, by its name.
fn font(file: &Value) -> Option<String> {
    if file["type"].as_str() != Some("file") {
        return None;
    }
    let name = file["filename"].as_str()?.to_ascii_lowercase();
    [".ttf", ".otf", ".ttc", ".otc"]
        .iter()
        .any(|ext| name.ends_with(ext))
        .then(|| optional(file, "url"))?
}

fn playlist(v: &Value) -> Playlist {
    let image = &v["Image"];
    Playlist {
        id: text(v, "Channel_Playlist__"),
        channel_id: text(v, "Channel__"),
        key: text(v, "Key"),
        name: text(v, "Name"),
        items: count(&v["Items"]),
        cover: optional(image, "thumb").or_else(|| optional(image, "Url")),
        visibility: Visibility::read(&v["Visibility"]),
        name_text: text(v, "Name_Text__"),
        links: playlists::links(&v["External"]),
        followers: count(&v["Follows"]["Follow_Count"]),
        followed: flag(&v["Follows"]["Followed"]),
    }
}

fn comment(v: &Value) -> Comment {
    Comment {
        author: text(&v["Profile"], "Display_Name"),
        message: text(v, "Message"),
        date: unix(&v["Date"]),
        likes: count(&v["Likes"]["Like_Count"]),
    }
}

fn user(v: &Value) -> User {
    let name = [
        text(&v["Profile"], "Display_Name"),
        text(v, "Display_Name"),
        text(v, "Email"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_else(|| "Account".into());
    User { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A media as `Channel/Media:search` sends it: numbers as strings, nulls
    /// for what nobody signed in has.
    #[test]
    fn a_watch_answer_names_the_stream_and_the_subtitles_the_app_shows() {
        let w = watch(&json!({
            "Urls": {"original": "https://x/master.m3u8"},
            "Media_WatchSession__": "mws-1",
            "Position": "12.5",
            "Files": [
                {"type": "file", "filename": "Roboto-Medium.ttf", "url": "https://x/f1"},
                {"type": "file", "filename": "CONSOLA.TTF", "url": "https://x/f2"},
                {"type": "file", "filename": "cover.jpg", "url": "https://x/c"},
                {"type": "subs", "title": "English subs", "language": "en-US", "format": "ass", "url": "https://x/s1"},
                {"type": "subs", "title": "", "language": "fr-FR", "format": "subrip", "url": "https://x/s2"},
                {"type": "subs", "title": "Pictures", "language": "ja-JP", "format": "hdmv_pgs_subtitle", "url": "https://x/s3"},
            ],
        }))
        .unwrap();
        assert_eq!(w.stream, "https://x/master.m3u8");
        assert_eq!(w.session.as_deref(), Some("mws-1"));
        assert_eq!(w.position, 12.5);
        assert_eq!(w.fonts, ["https://x/f1", "https://x/f2"]);
        let tracks: Vec<_> = w.subtitles.iter().map(|s| (s.label(), s.format)).collect();
        assert_eq!(
            tracks,
            [
                ("English subs".to_owned(), SubtitleFormat::Ass),
                ("fr-FR".to_owned(), SubtitleFormat::Srt),
            ]
        );
        // None: nothing to show, nothing to fetch.
        let w = watch(&json!({"Urls": {"original": "https://x/m"}})).unwrap();
        assert!(w.subtitles.is_empty() && w.fonts.is_empty());
    }

    /// The chapters as the site's player takes them: `Position` a string
    /// of seconds, `Name` null where the type says it all.
    #[test]
    fn a_watch_answer_carries_the_chapters_in_the_videos_order() {
        let w = watch(&json!({
            "Urls": {"original": "https://x/master.m3u8"},
            "Chapters": [
                {"Channel_Media_Chapter__": "chmch-2", "Position": "90.5", "Type": "content", "Name": "Part one"},
                {"Channel_Media_Chapter__": "chmch-1", "Position": "0", "Type": "opening", "Name": null},
            ],
        }))
        .unwrap();
        let read: Vec<_> = w
            .chapters
            .iter()
            .map(|c| (c.kind.as_str(), c.position, c.name.as_str()))
            .collect();
        assert_eq!(read, [("opening", 0.0, ""), ("content", 90.5, "Part one")]);
        // As it comes for a video with none.
        let w = watch(&json!({"Urls": {"original": "https://x/m"}, "Chapters": []})).unwrap();
        assert!(w.chapters.is_empty());
    }

    /// The sheet as the platform describes it (a video of 228 seconds: 46
    /// pictures in a sheet with room for 50).
    #[test]
    fn a_watch_answer_says_how_the_preview_pictures_are_laid_out() {
        let answer = |sprites: Value| {
            watch(&json!({"Urls": {"original": "https://x/m"}, "Sprites": sprites}))
                .unwrap()
                .sprites
        };
        let s = answer(json!({
            "Param": "size=178x100&tile=10x5&interval=5",
            "Image": "https://x/sprite.jpg",
        }))
        .unwrap();
        assert_eq!(s.image, "https://x/sprite.jpg");
        assert_eq!((s.width, s.height, s.columns, s.rows), (178, 100, 10, 5));
        assert_eq!(s.interval, 5.0);
        // One picture every five seconds, ten to a row.
        assert_eq!(s.tile(0.0), Some((0, 0)));
        assert_eq!(s.tile(4.9), Some((0, 0)));
        assert_eq!(s.tile(5.0), Some((178, 0)));
        assert_eq!(s.tile(49.9), Some((1602, 0)));
        assert_eq!(s.tile(50.0), Some((0, 100)));
        assert_eq!(s.tile(228.3), Some((890, 400)));
        // Past what the sheet holds.
        assert_eq!(s.tile(249.9), Some((1602, 400)));
        assert_eq!(s.tile(250.0), None);

        // No sheet, or one that isn't said whole.
        assert_eq!(answer(Value::Null), None);
        assert_eq!(
            answer(json!({"Param": "size=178x100&tile=10x5&interval=5"})),
            None
        );
        assert_eq!(
            answer(json!({"Param": "size=178x100&interval=5", "Image": "https://x/s"})),
            None
        );
        assert_eq!(
            answer(json!({"Param": "size=178x100&tile=10x5&interval=0", "Image": "https://x/s"})),
            None
        );
    }

    #[test]
    fn media_reads_the_platforms_shapes() {
        let v = json!({
            "Channel_Media__": "chmed-1", "Channel__": "chan-1", "Key": "Cy1R0b",
            "Name": "A video", "Description": null,
            "Duration": "228.345011", "Views": "119",
            "Created": {"unix": 1791820000}, "Published": {"unix": 1791820479},
            "Preview": [{"Media": {"Url": "https://x/full", "thumbnail": "https://x/thumb"}}],
            "Likes": {"Like_Count": 3, "Liked": null},
            "Comments": {"Comment_Count": "2", "Key": "chmed-1.abc"},
            "ShortLink": "https://tik.jp/aTLwF",
            "Channel": {"Channel__": "chan-1", "Key": "VP-NET", "Name": "VP.NET",
                "Follows": {"Follow_Count": 4, "Followed": true}},
        });
        let m = media(&v);
        assert_eq!(m.key, "Cy1R0b");
        assert_eq!(m.description, "");
        assert!((m.duration - 228.345011).abs() < 1e-9);
        assert_eq!((m.views, m.likes, m.comments), (119, 3, 2));
        assert_eq!(m.published, 1791820479);
        assert_eq!(m.thumbnail.as_deref(), Some("https://x/thumb"));
        assert_eq!(m.poster, None);
        assert!(!m.liked);
        let c = m.channel.as_ref().unwrap();
        assert!(c.followed);
        assert_eq!(c.followers, 4);
        assert_eq!(m.web_url(), "https://ff.st/@VP-NET/Cy1R0b");
    }

    /// With no `Published` date the creation date stands in, and a missing
    /// preview leaves the pictures out.
    #[test]
    fn media_without_dates_or_previews() {
        let m = media(&json!({"Key": "k", "Created": {"unix": 5}, "Preview": []}));
        assert_eq!(m.published, 5);
        assert_eq!(m.thumbnail, None);
        assert_eq!(m.channel, None);
    }

    #[test]
    fn user_name_falls_back() {
        let named = json!({"Profile": {"Display_Name": "Mark"}, "Email": "m@example.com"});
        assert_eq!(user(&named).name, "Mark");
        assert_eq!(
            user(&json!({"Email": "m@example.com"})).name,
            "m@example.com"
        );
        assert_eq!(user(&json!({})).name, "Account");
    }
}

/// The calls the app makes, against the real platform: `cargo test live --
/// --ignored`. Read-only, as nobody.
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "talks to ff.st"]
    fn live_public_calls_answer_in_the_shapes_the_app_reads() {
        let api = Api::anonymous();
        let page = api.feed(&Feed::default(), 1, None).expect("the feed");
        assert_eq!(page.items.len(), PAGE_SIZE as usize);
        assert!(page.pages > 1 && page.total > u64::from(PAGE_SIZE));
        let first = &page.items[0];
        assert!(!first.key.is_empty() && !first.name.is_empty() && !first.id.is_empty());
        assert!(first.duration > 0.0 && first.published > 1_600_000_000);
        assert!(
            first
                .thumbnail
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
        );
        let channel = first.channel.clone().expect("the feed expands channels");
        assert!(!channel.key.is_empty() && !channel.name.is_empty());

        // Sorted by views, the first has at least as many as the last.
        let viewed = Feed {
            sort: Sort::Viewed,
            ..Feed::default()
        };
        let by_views = api.feed(&viewed, 1, None).expect("by views");
        assert!(by_views.items[0].views >= by_views.items.last().unwrap().views);

        // Searching for a word of a title finds that video.
        let word = first
            .name
            .split_whitespace()
            .max_by_key(|w| w.len())
            .unwrap();
        let search = Feed {
            search: word.to_string(),
            ..Feed::default()
        };
        let found = api.feed(&search, 1, None).expect("the search");
        assert!(found.total < page.total, "{word:?} matched everything");
        assert!(!found.items.is_empty(), "{word:?} matched nothing");

        let same = api.channel(&channel.key).expect("the channel");
        assert_eq!(same.id, channel.id);
        let theirs = Feed {
            channel: Some(channel.id.clone()),
            ..Feed::default()
        };
        let videos = api.feed(&theirs, 1, None).expect("the channel's videos");
        assert!(videos.items.iter().all(|m| m.channel_id == channel.id));
        api.channel_playlists(&channel.id, false, "", 1)
            .expect("the channel's playlists");

        let whole = api.media(&channel.key, &first.key).expect("the media");
        assert_eq!(whole.id, first.id);
        assert!(whole.poster.is_some() && whole.thumbnail.is_some());
        assert!(!whole.comments_key.is_empty());
        api.comments(&whole.comments_key).expect("its comments");

        assert_eq!(api.user().expect("nobody"), None);
        // Nobody has no preferences to ask for.
        assert!(api.media_profile().is_err());
        assert!(!api.signed_in());
    }
}
