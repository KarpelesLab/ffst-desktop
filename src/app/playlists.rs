//! Playlists: a playlist's page, what its owner does to it (and to the
//! list of a channel's), and a playlist played through, one video after
//! the other.
//!
//! What the owner changes shows at once where that can be told without the
//! platform, and the playlist is read again once the platform answered: it
//! has the last word on the order and the count.

use regex::{Captures, Regex, RegexBuilder};
use serde_json::{Map, Value};
use stipple::prelude::*;
use stipple::video::VideoStatus;
use stipple::widgets::ScrollAlign;

use super::{Loadable, MediaPage, Page, PageKind, PlaylistPage, State};
use crate::api::playlists as calls;
use crate::api::playlists::Followed;
use crate::api::{self, Channel, Media, PROVIDERS, Playlist, PlaylistItem, Visibility};

/// The playlist a media page plays through.
#[derive(Debug)]
pub struct Queue {
    /// The playlist's channel, by its key or id, as it was opened with.
    pub channel: String,
    /// Opened from an address, only its key (standing for its id) until
    /// the platform described it.
    pub playlist: Playlist,
    pub channel_name: String,
    pub items: Loadable<Vec<PlaylistItem>>,
    /// Which of `items` the page plays.
    pub at: Option<usize>,
    /// The list of them beside the video.
    pub list: ListState,
    /// The video an address asked for, by its place or its key, until the
    /// items are there to find it among.
    want: Option<String>,
}

impl Queue {
    fn new(channel: String, playlist: Playlist, channel_name: String) -> Self {
        Queue {
            channel,
            playlist,
            channel_name,
            items: Loadable::Loading,
            at: None,
            list: ListState::new(SelectionMode::None),
            want: None,
        }
    }

    pub fn items(&self) -> &[PlaylistItem] {
        self.items.ready().map_or(&[], Vec::as_slice)
    }

    /// Play the video at `at`, which its list shows in its middle.
    fn play(&mut self, at: usize) {
        self.at = Some(at);
        self.want = None;
        self.list.scroll_to_row(at, ScrollAlign::Center);
    }

    /// The nearest video there is to play after the one playing, or
    /// before it.
    pub fn neighbour(&self, forward: bool) -> Option<usize> {
        let (items, at) = (self.items(), self.at?);
        if forward {
            (at + 1..items.len()).find(|&i| items[i].playable())
        } else {
            (0..at).rev().find(|&i| items[i].playable())
        }
    }
}

/// Which of `items` an address means by `want`: a place in the playlist,
/// or a media's key.
fn wanted(items: &[PlaylistItem], want: &str) -> Option<usize> {
    let numeric = !want.is_empty() && want.bytes().all(|b| b.is_ascii_digit());
    let place: Option<u64> = want.parse().ok().filter(|_| numeric);
    items
        .iter()
        .position(|item| match place {
            Some(place) => item.index == place,
            None => !numeric && item.media.key == want,
        })
        .filter(|&i| items[i].playable())
}

/// The channel a media page asks for `media` under.
fn channel_of(media: &Media, playlists: &str) -> String {
    match &media.channel {
        Some(c) if !c.key.is_empty() => c.key.clone(),
        _ if !media.channel_id.is_empty() => media.channel_id.clone(),
        _ => playlists.to_owned(),
    }
}

/// A dialog of the playlists'. One shows at a time.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaylistDialog {
    /// Name a new playlist of a channel.
    New {
        channel_id: String,
        channel_name: String,
    },
    Rename {
        page_id: u64,
    },
    /// Take an item out, once confirmed.
    Remove {
        page_id: u64,
        item_id: String,
        name: String,
    },
    /// Give an item the place typed.
    Move {
        page_id: u64,
        item_id: String,
        name: String,
    },
    /// Pick among the channel's videos what to add.
    AddVideos {
        page_id: u64,
    },
    /// Pick the playlist of its channel to add a media to.
    AddTo {
        media: Box<Media>,
    },
    BulkRename {
        page_id: u64,
    },
    Links {
        page_id: u64,
    },
}

/// The videos of a channel, to pick from.
#[derive(Debug, Default)]
pub struct Addable {
    pub items: Vec<Media>,
    /// The last page loaded; 0 before the first.
    pub page: u32,
    pub pages: u32,
    pub loading: bool,
    pub error: Option<String>,
}

impl Addable {
    pub fn has_more(&self) -> bool {
        self.page == 0 || self.page < self.pages
    }
}

/// A channel's playlists as its page lists them: a page at a time as the
/// list is scrolled, and those whose names start with what was searched
/// for. (The playlists themselves are the page's `playlists`.)
#[derive(Debug)]
pub struct ChannelPlaylists {
    /// What to look for at the start of their names.
    pub search: TextInput,
    /// What the list showing was asked for with.
    pub asked: String,
    /// The last page loaded; 0 before the first.
    pub page: u32,
    pub pages: u32,
    pub total: u64,
    pub loading: bool,
    /// Why the last page asked for didn't come.
    pub error: Option<String>,
    pub list: ListState,
    /// Counts the times the list started over, so the answer to a request
    /// made before the last one is dropped.
    epoch: u64,
}

impl ChannelPlaylists {
    pub(super) fn new() -> Self {
        ChannelPlaylists {
            search: TextInput::new(),
            asked: String::new(),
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
}

/// What the playlists' dialogs hold.
#[derive(Debug)]
pub struct PlaylistUi {
    pub dialog: Option<PlaylistDialog>,
    /// The platform is being asked for what the dialog does.
    pub busy: bool,
    /// A playlist's name, new or changed.
    pub name: TextInput,
    /// Renaming: the playlist's name in each language it has one in, as
    /// the dialog has them so far.
    pub names: Loadable<Vec<(String, String)>>,
    /// Which of `names` the field holds.
    pub language: Select,
    held: usize,
    /// Which of `names` the page shows.
    shown: usize,
    /// The place to move an item to.
    pub position: TextInput,
    /// Who a new playlist is for.
    pub visibility: Select,
    /// Bulk rename: what to find in the titles, and what to put there.
    pub find: TextInput,
    pub replace: TextInput,
    pub ignore_case: bool,
    /// What to find is a regular expression, and what to put there may
    /// name its groups.
    pub regex: bool,
    /// A link to add: where to, and the id there.
    pub provider: Select,
    pub link_id: TextInput,
    /// The link asked to be removed, until that is confirmed.
    pub confirm_link: Option<String>,
    pub addable: Addable,
    /// The media added since the dialog opened, by their ids.
    pub added: Vec<String>,
    /// The playlists to add a media to.
    pub choices: Loadable<Vec<Playlist>>,
    /// Counts the dialogs opened, so what was fetched for an earlier one
    /// is dropped.
    opened: u64,
}

impl PlaylistUi {
    pub(super) fn new() -> Self {
        PlaylistUi {
            dialog: None,
            busy: false,
            name: TextInput::new(),
            names: Loadable::Ready(Vec::new()),
            language: Select::new(Some(0)),
            held: 0,
            shown: 0,
            position: TextInput::new(),
            visibility: Select::new(Some(2)),
            find: TextInput::new(),
            replace: TextInput::new(),
            ignore_case: false,
            regex: true,
            provider: Select::new(Some(0)),
            link_id: TextInput::new(),
            confirm_link: None,
            addable: Addable::default(),
            added: Vec::new(),
            choices: Loadable::Loading,
            opened: 0,
        }
    }
}

/// A title a bulk rename changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Retitle {
    pub channel_id: String,
    pub media_id: String,
    pub old: String,
    pub new: String,
}

impl Retitle {
    /// Nothing would be left of the title: it is left alone.
    pub fn blank(&self) -> bool {
        self.new.trim().is_empty()
    }
}

/// `text` with every `find` replaced by `with`.
fn replace_all(text: &str, find: &str, with: &str, ignore_case: bool) -> String {
    let (hay, needle): (Vec<char>, Vec<char>) = (text.chars().collect(), find.chars().collect());
    if needle.is_empty() {
        return text.to_owned();
    }
    let same = |a: char, b: char| a == b || (ignore_case && a.to_lowercase().eq(b.to_lowercase()));
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < hay.len() {
        let found = hay[i..].len() >= needle.len()
            && hay[i..].iter().zip(&needle).all(|(a, b)| same(*a, *b));
        if found {
            out.push_str(with);
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

/// A part of what a regular expression's matches are replaced with.
#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    /// What a group caught, by its number.
    Group(usize),
    /// What a group caught, by its name.
    Named(String),
    /// All that matched, and the text before it, and after.
    Match,
    Before,
    After,
}

/// What to put in the place of a match, read as JavaScript reads the
/// second argument of `replace`, which is what the site hands this to:
/// `$1` to `$99` for the groups there are (`groups` of them), `$<name>`
/// where some are `named`, `$&` for the match, `` $` `` and `$'` for what
/// is around it, `$$` for a dollar. Anything else stands for itself, a
/// `$3` where there is no third group included.
fn pieces(with: &str, groups: usize, named: bool) -> Vec<Piece> {
    let chars: Vec<char> = with.chars().collect();
    let mut out = Vec::new();
    let mut text = String::new();
    let digit = |i: usize| {
        chars
            .get(i)
            .and_then(|c| c.to_digit(10))
            .map(|d| d as usize)
    };
    let mut i = 0;
    while i < chars.len() {
        let (piece, length) = match (chars[i], chars.get(i + 1)) {
            ('$', Some('$')) => (Piece::Text("$".into()), 2),
            ('$', Some('&')) => (Piece::Match, 2),
            ('$', Some('`')) => (Piece::Before, 2),
            ('$', Some('\'')) => (Piece::After, 2),
            ('$', Some('<')) if named => match chars[i + 2..].iter().position(|c| *c == '>') {
                Some(end) => {
                    let name = chars[i + 2..i + 2 + end].iter().collect();
                    (Piece::Named(name), end + 3)
                }
                None => (Piece::Text("$".into()), 1),
            },
            ('$', Some(_)) => {
                let two = digit(i + 1).zip(digit(i + 2)).map(|(a, b)| a * 10 + b);
                match (two, digit(i + 1)) {
                    (Some(n), _) if (1..=groups).contains(&n) => (Piece::Group(n), 3),
                    (_, Some(n)) if (1..=groups).contains(&n) => (Piece::Group(n), 2),
                    _ => (Piece::Text("$".into()), 1),
                }
            }
            (c, _) => (Piece::Text(c.into()), 1),
        };
        match piece {
            Piece::Text(t) => text.push_str(&t),
            piece => {
                if !text.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut text)));
                }
                out.push(piece);
            }
        }
        i += length;
    }
    if !text.is_empty() {
        out.push(Piece::Text(text));
    }
    out
}

/// Why `find` isn't a regular expression the app reads, in a line. (The
/// crate's own account draws the pattern with a mark under the fault,
/// and says what it is on its last line.)
fn unreadable(error: &regex::Error) -> String {
    match error {
        regex::Error::Syntax(account) => {
            let why = account
                .lines()
                .rev()
                .find_map(|line| line.trim().strip_prefix("error: "))
                .unwrap_or("it can't be read");
            format!("This isn't a regular expression the app reads: {why}.")
        }
        regex::Error::CompiledTooBig(_) => "This regular expression is too large.".into(),
        other => other.to_string(),
    }
}

/// How a bulk rename changes a title.
enum Rename {
    /// Every `find`, as it is written, becomes `with`.
    Plain {
        find: String,
        with: String,
        ignore_case: bool,
    },
    /// Every match of a regular expression becomes what the pieces say.
    Matches(Regex, Vec<Piece>),
}

impl Rename {
    /// What the dialog asks for; `None` with nothing to find, and why not
    /// when what is to find is no regular expression.
    fn new(find: &str, with: &str, ignore_case: bool, regex: bool) -> Result<Option<Self>, String> {
        if find.is_empty() {
            return Ok(None);
        }
        if !regex {
            return Ok(Some(Rename::Plain {
                find: find.to_owned(),
                with: with.to_owned(),
                ignore_case,
            }));
        }
        let found = RegexBuilder::new(find)
            .case_insensitive(ignore_case)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| unreadable(&e))?;
        let named = found.capture_names().flatten().next().is_some();
        let with = pieces(with, found.captures_len() - 1, named);
        Ok(Some(Rename::Matches(found, with)))
    }

    fn apply(&self, title: &str) -> String {
        let (found, with) = match self {
            Rename::Plain {
                find,
                with,
                ignore_case,
            } => return replace_all(title, find, with, *ignore_case),
            Rename::Matches(found, with) => (found, with),
        };
        let replaced = found.replace_all(title, |caught: &Captures| {
            let all = caught.get(0).expect("a match has its whole");
            let group = |group: Option<regex::Match>| group.map_or("", |m| m.as_str()).to_owned();
            with.iter()
                .map(|piece| match piece {
                    Piece::Text(text) => text.clone(),
                    Piece::Group(n) => group(caught.get(*n)),
                    Piece::Named(name) => group(caught.name(name)),
                    Piece::Match => all.as_str().to_owned(),
                    Piece::Before => title[..all.start()].to_owned(),
                    Piece::After => title[all.end()..].to_owned(),
                })
                .collect::<String>()
        });
        replaced.into_owned()
    }
}

/// Have a copy of a playlist say the user follows it, or doesn't, and
/// count them among those who do.
fn set_followed(playlist: &mut Playlist, followed: bool) {
    if playlist.followed != followed {
        playlist.followed = followed;
        playlist.followers = match followed {
            true => playlist.followers + 1,
            false => playlist.followers.saturating_sub(1),
        };
    }
}

/// Number the items again, from 1, as the platform will have.
fn renumber(items: &mut [PlaylistItem]) {
    for (i, item) in items.iter_mut().enumerate() {
        item.index = i as u64 + 1;
    }
}

impl PlaylistPage {
    fn new(playlist: Playlist, channel_name: String) -> Self {
        let mut page = PlaylistPage {
            // One in a list has its name; one from an address its key only.
            described: !playlist.name.is_empty(),
            playlist,
            channel_name,
            items: Loadable::Loading,
            list: ListState::new(SelectionMode::None),
            visibility: Select::new(None),
            loads: 0,
        };
        page.show_visibility();
        page
    }

    /// The visibility menu says what the playlist is.
    fn show_visibility(&mut self) {
        let shown = self
            .playlist
            .visibility
            .and_then(|v| Visibility::ALL.iter().position(|a| *a == v));
        self.visibility.set_selected(shown);
    }
}

impl State {
    fn playlist_page(&mut self, page_id: u64) -> Option<&mut PlaylistPage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Playlist(p)) => Some(p),
            _ => None,
        }
    }

    /// The playlist page `page_id`, for the dialogs about it.
    pub fn playlist_of(&self, page_id: u64) -> Option<&PlaylistPage> {
        match self.pages.iter().find(|p| p.id == page_id).map(|p| &p.kind) {
            Some(PageKind::Playlist(p)) => Some(p),
            _ => None,
        }
    }

    // ---- A playlist's page ----------------------------------------------

    pub fn open_playlist(&mut self, playlist: Playlist, channel_name: String) {
        let id = self.push(PageKind::Playlist(PlaylistPage::new(
            playlist,
            channel_name,
        )));
        self.load_playlist(id);
    }

    /// Open a playlist known by its address only. The platform takes the
    /// keys where it takes ids, so its videos load at once, and what it is
    /// called arrives beside them.
    pub fn open_playlist_at(&mut self, channel: String, key: String) {
        let playlist = Playlist {
            id: key.clone(),
            channel_id: channel.clone(),
            key,
            ..Playlist::default()
        };
        self.open_playlist(playlist, channel);
    }

    /// Read a playlist (again): what it is, and all it holds. What it
    /// showed stays up meanwhile.
    pub(super) fn load_playlist(&mut self, page_id: u64) {
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        p.loads += 1;
        let load = p.loads;
        if p.items.ready().is_none() {
            p.items = Loadable::Loading;
        }
        let (channel, key) = (p.playlist.channel_id.clone(), p.playlist.id.clone());
        let (c, k) = (channel.clone(), key.clone());
        self.run(
            move |api| (api.playlist(&c, &k), api.channel(&c)),
            move |s, (playlist, channel)| s.playlist_described(page_id, playlist, channel),
        );
        self.run(
            move |api| api.playlist_items(&channel, &key),
            move |s, items| s.playlist_items_loaded(page_id, load, items),
        );
    }

    /// (Failing, the page keeps what it had for names: the items' own
    /// request says what went wrong.)
    pub(crate) fn playlist_described(
        &mut self,
        page_id: u64,
        playlist: api::Result<Playlist>,
        channel: api::Result<Channel>,
    ) {
        let Some(page) = self.playlist_page(page_id) else {
            return;
        };
        if let Ok(playlist) = playlist {
            page.playlist = playlist;
            page.described = true;
            page.show_visibility();
        }
        if let Ok(channel) = channel
            && !channel.name.is_empty()
        {
            page.channel_name = channel.name;
        }
    }

    pub(crate) fn playlist_items_loaded(
        &mut self,
        page_id: u64,
        load: u64,
        items: api::Result<Vec<PlaylistItem>>,
    ) {
        let Some(page) = self.playlist_page(page_id) else {
            return;
        };
        if page.loads != load {
            return;
        }
        match items {
            Ok(items) => page.items = Loadable::Ready(items),
            // What it showed still shows; say why it isn't fresher.
            Err(e) if page.items.ready().is_some() => self.toast(e.message, ToastKind::Error),
            Err(e) => page.items = Loadable::Failed(e.message),
        }
    }

    /// The list state of the playlist showing, for the list widget.
    pub fn playlist_list(&mut self) -> &mut ListState {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Playlist(p)) => &mut p.list,
            _ => &mut self.spare_list,
        }
    }

    /// The visibility menu of the playlist showing, for its widget.
    pub fn playlist_visibility_menu(&mut self) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Playlist(p)) => &mut p.visibility,
            _ => &mut self.spare_select,
        }
    }

    /// Read again every page open on the playlist `playlist_id`.
    fn playlist_changed(&mut self, playlist_id: &str) {
        let ids: Vec<u64> = self
            .pages
            .iter()
            .filter(|page| match &page.kind {
                PageKind::Playlist(p) => p.playlist.id == playlist_id,
                _ => false,
            })
            .map(|page| page.id)
            .collect();
        for id in ids {
            self.load_playlist(id);
        }
    }

    /// List again the playlists of the channel pages open on `channel`
    /// (its id or key; `None`: on any).
    fn playlists_changed(&mut self, channel: Option<&str>) {
        let pages: Vec<_> = self
            .pages
            .iter()
            .filter_map(|page| match &page.kind {
                PageKind::Channel(p) if p.playlists.is_some() => {
                    let c = p.channel.ready()?;
                    channel
                        .is_none_or(|id| c.id == id || c.key == id)
                        .then_some((page.id, p.tab))
                }
                _ => None,
            })
            .collect();
        for (id, tab) in pages {
            if let Some(PageKind::Channel(p)) = self.page_mut(id).map(|p| &mut p.kind) {
                p.playlists = None;
            }
            self.set_channel_tab(id, tab);
        }
    }

    // ---- A channel's playlists -------------------------------------------

    fn channel_page(&mut self, page_id: u64) -> Option<&mut super::ChannelPage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => Some(p),
            _ => None,
        }
    }

    /// List the playlists of the channel of page `page_id` from their
    /// first page: those whose names start with what its search field
    /// holds, all of them with nothing there.
    pub(super) fn load_channel_playlists(&mut self, page_id: u64) {
        let Some(p) = self.channel_page(page_id) else {
            return;
        };
        let list = &mut p.listing;
        list.epoch += 1;
        list.page = 0;
        list.pages = 0;
        list.loading = false;
        list.asked = list.search.text().trim().to_owned();
        // (What it listed stays up while what was looked for is fetched.)
        if !matches!(p.playlists, Some(Loadable::Ready(_))) {
            p.playlists = Some(Loadable::Loading);
        }
        self.more_channel_playlists(page_id);
    }

    /// Load the next page of a channel's playlists.
    pub fn more_channel_playlists(&mut self, page_id: u64) {
        let Some(p) = self.channel_page(page_id) else {
            return;
        };
        let Some(channel) = p.channel.ready().map(|c| c.id.clone()) else {
            return;
        };
        let list = &mut p.listing;
        if list.loading || !list.has_more() {
            return;
        }
        list.loading = true;
        list.error = None;
        let (search, next, epoch) = (list.asked.clone(), list.page + 1, list.epoch);
        // Its owner sees them all, the others the public ones.
        let all = self.owns(&channel);
        self.run(
            move |api| api.channel_playlists(&channel, all, &search, next),
            move |s, page| s.channel_playlists_loaded(page_id, epoch, page),
        );
    }

    pub(crate) fn channel_playlists_loaded(
        &mut self,
        page_id: u64,
        epoch: u64,
        page: api::Result<api::Page<Playlist>>,
    ) {
        let Some(p) = self.channel_page(page_id) else {
            return;
        };
        let list = &mut p.listing;
        if list.epoch != epoch {
            return;
        }
        list.loading = false;
        match (page, &mut p.playlists) {
            // The first page takes the place of what was listed.
            (Ok(page), _) if list.page == 0 => {
                list.page = 1;
                list.pages = page.pages.max(1);
                list.total = page.total.max(page.items.len() as u64);
                list.list.scroll_to_row(0, ScrollAlign::Start);
                p.playlists = Some(Loadable::Ready(page.items));
            }
            (Ok(page), Some(Loadable::Ready(listed))) => {
                list.page += 1;
                list.pages = match page.items.is_empty() {
                    true => list.page,
                    false => page.pages.max(list.page),
                };
                listed.extend(page.items);
                list.total = page.total.max(listed.len() as u64);
            }
            (Ok(_), _) => {}
            // What is listed still is; its end says why no more came.
            (Err(e), Some(Loadable::Ready(_))) => list.error = Some(e.message),
            (Err(e), _) => p.playlists = Some(Loadable::Failed(e.message)),
        }
    }

    /// The search field over a channel's playlists was submitted.
    pub fn search_channel_playlists(&mut self, page_id: u64) {
        let Some(p) = self.channel_page(page_id) else {
            return;
        };
        let list = &p.listing;
        // (Asked again for the same, where it didn't come.)
        if list.search.text().trim() != list.asked || list.error.is_some() {
            self.load_channel_playlists(page_id);
        }
    }

    /// Look for nothing among a channel's playlists: list them all.
    pub fn clear_playlist_search(&mut self, page_id: u64) {
        if let Some(p) = self.channel_page(page_id) {
            p.listing.search.set_text("");
            self.search_channel_playlists(page_id);
        }
    }

    /// The list of the playlists of the channel page showing, and the
    /// field that searches them, for their widgets.
    pub fn channel_playlist_list(&mut self) -> &mut ListState {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => &mut p.listing.list,
            _ => &mut self.spare_list,
        }
    }

    pub fn channel_playlist_search(&mut self) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => &mut p.listing.search,
            _ => &mut self.spare_input,
        }
    }

    /// How many times the playlists of page `page_id` were listed from
    /// their start, to address answers by.
    #[cfg(test)]
    pub(crate) fn channel_playlists_epoch(&mut self, page_id: u64) -> u64 {
        self.channel_page(page_id).map_or(0, |p| p.listing.epoch)
    }

    /// Which channels are the user's is known (or no longer): their pages
    /// list all of their playlists, the others' the public ones.
    pub(super) fn mine_changed(&mut self) {
        self.playlists_changed(None);
    }

    // ---- What anyone signed in does --------------------------------------

    /// Keep the playlist of page `page_id` in the user's watchlist (what
    /// the site calls following one), or take it out.
    pub fn toggle_playlist_follow(&mut self, page_id: u64) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to keep playlists in your watchlist.");
            return;
        }
        let Some(p) = self.playlist_page(page_id).filter(|p| p.described) else {
            return;
        };
        let (playlist, channel_name) = (p.playlist.clone(), p.channel_name.clone());
        self.follow_playlist(Followed {
            playlist,
            channel_name,
        });
    }

    /// The same from the watchlist of page `page_id`, for the playlist
    /// `playlist_id` it lists: out of it, or back in.
    pub fn toggle_watchlist(&mut self, page_id: u64, playlist_id: &str) {
        let Some(PageKind::Following(p)) = self.page_mut(page_id).map(|p| &p.kind) else {
            return;
        };
        let listed = p.playlists.ready().into_iter().flatten();
        if let Some(entry) = listed.into_iter().find(|f| f.playlist.id == playlist_id) {
            let entry = entry.clone();
            self.follow_playlist(entry);
        }
    }

    /// Follow the playlist `entry` is a copy of, or stop, whichever it
    /// doesn't say: shown at once, then asked of the platform.
    fn follow_playlist(&mut self, entry: Followed) {
        let follow = !entry.playlist.followed;
        // (By their ids: a page may have been opened by their keys.)
        let (channel, id) = (entry.playlist.channel_id.clone(), entry.playlist.id.clone());
        self.show_followed(&id, follow, Some(entry));
        let asked = id.clone();
        self.run(
            move |api| api.send(calls::follow(&channel, &asked, follow)),
            move |s, result| s.playlist_followed(&id, follow, result.map(|_| ())),
        );
    }

    /// Every copy of the playlist `playlist_id` the open pages hold says
    /// the user follows it, or doesn't: its own pages, and the watchlists,
    /// which take `entry` in when they didn't list it.
    fn show_followed(&mut self, playlist_id: &str, follow: bool, entry: Option<Followed>) {
        for page in &mut self.pages {
            match &mut page.kind {
                PageKind::Playlist(p) if p.playlist.id == playlist_id => {
                    set_followed(&mut p.playlist, follow);
                }
                PageKind::Following(p) => {
                    let Some(listed) = p.playlists.ready_mut() else {
                        continue;
                    };
                    match listed.iter_mut().find(|f| f.playlist.id == playlist_id) {
                        Some(listed) => set_followed(&mut listed.playlist, follow),
                        None if follow => {
                            let mut entry = entry.clone();
                            if let Some(entry) = &mut entry {
                                set_followed(&mut entry.playlist, true);
                            }
                            listed.splice(0..0, entry);
                        }
                        None => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// The platform was asked to follow the playlist (or to stop): it
    /// didn't, and the pages say what still is.
    pub(crate) fn playlist_followed(
        &mut self,
        playlist_id: &str,
        follow: bool,
        result: api::Result<()>,
    ) {
        let Err(e) = result else {
            return;
        };
        self.show_followed(playlist_id, !follow, None);
        self.toast(e.message, ToastKind::Error);
    }

    // ---- What its owner does ---------------------------------------------

    fn open_dialog(&mut self, dialog: PlaylistDialog) {
        let ui = &mut self.playlist_ui;
        ui.dialog = Some(dialog);
        ui.busy = false;
        ui.confirm_link = None;
        ui.added.clear();
        ui.opened += 1;
    }

    pub fn close_playlist_dialog(&mut self) {
        // What is with the platform comes back to its dialog.
        if !self.playlist_ui.busy {
            self.playlist_ui.dialog = None;
        }
    }

    /// Ask what to call a new playlist of `channel`.
    pub fn open_new_playlist(&mut self, channel: &Channel) {
        self.playlist_ui.name.set_text("");
        // Private until its owner says otherwise, as on the site.
        self.playlist_ui.visibility.set_selected(Some(2));
        self.open_dialog(PlaylistDialog::New {
            channel_id: channel.id.clone(),
            channel_name: channel.name.clone(),
        });
    }

    /// Make the playlist the dialog describes.
    pub fn create_playlist(&mut self) {
        let Some(PlaylistDialog::New {
            channel_id,
            channel_name,
        }) = self.playlist_ui.dialog.clone()
        else {
            return;
        };
        let name = self.playlist_ui.name.text().trim().to_owned();
        if name.is_empty() || self.playlist_ui.busy {
            return;
        }
        let visibility = Visibility::ALL[self.playlist_ui.visibility.selected().unwrap_or(2)];
        self.playlist_ui.busy = true;
        self.run(
            move |api| api.create_playlist(&channel_id, &name, visibility),
            move |s, made| s.playlist_created(channel_name, made),
        );
    }

    /// The platform made the playlist (or didn't): open it, as the site
    /// does.
    pub(crate) fn playlist_created(&mut self, channel_name: String, made: api::Result<Playlist>) {
        self.playlist_ui.busy = false;
        match made {
            Ok(playlist) => {
                self.playlist_ui.dialog = None;
                self.playlists_changed(Some(&playlist.channel_id.clone()));
                self.open_playlist(playlist, channel_name);
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Ask what to call the playlist, in each language it has a name in:
    /// the platform says which those are.
    pub fn open_rename_playlist(&mut self, page_id: u64) {
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let (name, text_id) = (p.playlist.name.clone(), p.playlist.name_text.clone());
        let ui = &mut self.playlist_ui;
        ui.name.set_text(name);
        ui.language.set_selected(Some(0));
        (ui.held, ui.shown) = (0, 0);
        // One that says nothing of its name's languages has the one name.
        ui.names = match text_id.is_empty() {
            true => Loadable::Ready(Vec::new()),
            false => Loadable::Loading,
        };
        self.open_dialog(PlaylistDialog::Rename { page_id });
        if text_id.is_empty() {
            return;
        }
        let opened = self.playlist_ui.opened;
        self.run(
            move |api| api.text_values(&text_id),
            move |s, names| s.playlist_names_loaded(opened, names),
        );
    }

    /// The playlist's names arrived: the field holds the one the page
    /// shows, and the others are a choice away.
    pub(crate) fn playlist_names_loaded(
        &mut self,
        opened: u64,
        names: api::Result<Map<String, Value>>,
    ) {
        let ui = &mut self.playlist_ui;
        if ui.opened != opened || !matches!(ui.dialog, Some(PlaylistDialog::Rename { .. })) {
            return;
        }
        let names = match names {
            Ok(names) => names,
            Err(e) => {
                ui.names = Loadable::Failed(e.message);
                return;
            }
        };
        let names: Vec<(String, String)> = names
            .into_iter()
            .filter_map(|(language, name)| Some((language, name.as_str()?.to_owned())))
            .collect();
        // The language of the name shown, or where none is it, the first.
        let shown = names.iter().position(|(_, name)| name == ui.name.text());
        ui.shown = shown.unwrap_or(0);
        ui.held = ui.shown;
        ui.language.set_selected(Some(ui.held));
        if let Some((_, name)) = names.get(ui.held) {
            ui.name.set_text(name.clone());
        }
        ui.names = Loadable::Ready(names);
    }

    /// Keep what the name field holds as the name in the language it is
    /// in.
    fn hold_name(&mut self) {
        let ui = &mut self.playlist_ui;
        let name = ui.name.text().trim().to_owned();
        if let Some(names) = ui.names.ready_mut()
            && let Some(held) = names.get_mut(ui.held)
        {
            held.1 = name;
        }
    }

    /// The rename dialog's language menu chose: the field shows the name
    /// in that one.
    pub fn playlist_language_chosen(&mut self) {
        self.hold_name();
        let ui = &mut self.playlist_ui;
        let Some(names) = ui.names.ready() else {
            return;
        };
        ui.held = ui
            .language
            .selected()
            .unwrap_or(0)
            .min(names.len().saturating_sub(1));
        if let Some((_, name)) = names.get(ui.held) {
            ui.name.set_text(name.clone());
        }
    }

    /// The names the rename dialog holds, by language as the platform
    /// takes them (all at once), and the one the page will show, itself
    /// named `current` so far. `None` while there is nothing to send: the
    /// names not there yet, or one of them empty (none is taken away).
    fn names_held(&self, current: &str) -> Option<(Map<String, Value>, String)> {
        let ui = &self.playlist_ui;
        let names = ui.names.ready()?;
        let field = ui.name.text().trim().to_owned();
        if field.is_empty() || names.iter().any(|(_, name)| name.is_empty()) {
            return None;
        }
        // One whose languages nothing says: the name is its only one.
        if names.is_empty() {
            return Some((calls::renamed(Map::new(), current, &field), field));
        }
        let shown = names.get(ui.shown).map_or(field, |(_, name)| name.clone());
        let names = names
            .iter()
            .map(|(language, name)| (language.clone(), Value::String(name.clone())))
            .collect();
        Some((names, shown))
    }

    /// Give the playlist the names the dialog holds.
    pub fn rename_playlist(&mut self, page_id: u64) {
        self.hold_name();
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let (id, current) = (p.playlist.id.clone(), p.playlist.name.clone());
        let Some((names, name)) = self.names_held(&current) else {
            return;
        };
        if self.playlist_ui.busy {
            return;
        }
        self.playlist_ui.busy = true;
        self.run(
            move |api| api.send(calls::rename(&id, names)),
            move |s, result| s.playlist_renamed(page_id, name, result.map(|_| ())),
        );
    }

    pub(crate) fn playlist_renamed(&mut self, page_id: u64, name: String, result: api::Result<()>) {
        self.playlist_ui.busy = false;
        if let Err(e) = result {
            self.toast(e.message, ToastKind::Error);
            return;
        }
        self.playlist_ui.dialog = None;
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        p.playlist.name = name.clone();
        let (id, channel) = (p.playlist.id.clone(), p.playlist.channel_id.clone());
        // The watchlists that have it call it so too.
        for page in &mut self.pages {
            if let PageKind::Following(p) = &mut page.kind {
                let listed = p.playlists.ready_mut().into_iter().flatten();
                for entry in listed.filter(|f| f.playlist.id == id) {
                    entry.playlist.name = name.clone();
                }
            }
        }
        self.playlists_changed(Some(&channel));
        self.load_playlist(page_id);
    }

    /// The visibility menu of page `page_id` chose.
    pub fn playlist_visibility_chosen(&mut self, page_id: u64) {
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let Some(chosen) = p.visibility.selected().map(|i| Visibility::ALL[i]) else {
            return;
        };
        if p.playlist.visibility == Some(chosen) {
            return;
        }
        p.playlist.visibility = Some(chosen);
        let (id, channel) = (p.playlist.id.clone(), p.playlist.channel_id.clone());
        self.run(
            move |api| api.send(calls::set_visibility(&id, chosen)),
            move |s, result| {
                if let Err(e) = result {
                    s.toast(e.message, ToastKind::Error);
                }
                // It didn't happen: the platform says what it is.
                s.load_playlist(page_id);
                s.playlists_changed(Some(&channel));
            },
        );
    }

    /// Give the item `item_id` the place `to` (from 1) in its playlist.
    pub fn move_playlist_item(&mut self, page_id: u64, item_id: &str, to: u64) {
        let Some(items) = self
            .playlist_page(page_id)
            .and_then(|p| p.items.ready_mut())
        else {
            return;
        };
        let Some(from) = items.iter().position(|i| i.id == item_id) else {
            return;
        };
        let to = to.clamp(1, items.len() as u64);
        if to == from as u64 + 1 {
            return;
        }
        let moved = items.remove(from);
        items.insert(to as usize - 1, moved);
        renumber(items);
        let id = item_id.to_owned();
        self.run(
            move |api| api.send(calls::move_item(&id, to)),
            move |s, result| {
                if let Err(e) = result {
                    s.toast(e.message, ToastKind::Error);
                }
                s.load_playlist(page_id);
            },
        );
    }

    /// Move an item one place up (`-1`) or down (`1`).
    pub fn nudge_playlist_item(&mut self, page_id: u64, item_id: &str, by: i64) {
        let place = self
            .playlist_of(page_id)
            .and_then(|p| p.items.ready())
            .and_then(|items| items.iter().position(|i| i.id == item_id));
        if let Some(place) = place {
            let to = (place as i64 + 1 + by).max(1) as u64;
            self.move_playlist_item(page_id, item_id, to);
        }
    }

    /// Ask which place to give an item of a playlist.
    pub fn ask_move_playlist_item(&mut self, page_id: u64, item_id: &str) {
        let item = self
            .playlist_of(page_id)
            .and_then(|p| p.items.ready())
            .and_then(|items| items.iter().find(|i| i.id == item_id))
            .map(|item| (item.name().to_owned(), item.index));
        if let Some((name, index)) = item {
            self.playlist_ui.position.set_text(index.to_string());
            self.open_dialog(PlaylistDialog::Move {
                page_id,
                item_id: item_id.to_owned(),
                name,
            });
        }
    }

    /// The place the move dialog's field names, when it is one the
    /// playlist of page `page_id` has: from 1 to the number of its videos.
    pub fn move_target(&self, page_id: u64) -> Option<u64> {
        let items = self.playlist_of(page_id)?.items.ready()?.len() as u64;
        let typed = self.playlist_ui.position.text().trim();
        let place: u64 = typed.parse().ok()?;
        (typed.bytes().all(|b| b.is_ascii_digit()) && (1..=items).contains(&place)).then_some(place)
    }

    /// Give the dialog's item the place its field names, and show it
    /// there.
    pub fn move_to_position(&mut self) {
        let Some(PlaylistDialog::Move {
            page_id, item_id, ..
        }) = self.playlist_ui.dialog.clone()
        else {
            return;
        };
        let Some(to) = self.move_target(page_id) else {
            return;
        };
        self.playlist_ui.dialog = None;
        self.move_playlist_item(page_id, &item_id, to);
        if let Some(p) = self.playlist_page(page_id) {
            p.list.scroll_to_row(to as usize - 1, ScrollAlign::Nearest);
        }
    }

    /// Ask whether to take an item out of its playlist.
    pub fn ask_remove_playlist_item(&mut self, page_id: u64, item_id: &str) {
        let name = self
            .playlist_of(page_id)
            .and_then(|p| p.items.ready())
            .and_then(|items| items.iter().find(|i| i.id == item_id))
            .map(|item| item.name().to_owned());
        if let Some(name) = name {
            self.open_dialog(PlaylistDialog::Remove {
                page_id,
                item_id: item_id.to_owned(),
                name,
            });
        }
    }

    /// Take out the item the dialog asked about.
    pub fn remove_playlist_item(&mut self) {
        let Some(PlaylistDialog::Remove {
            page_id, item_id, ..
        }) = self.playlist_ui.dialog.take()
        else {
            return;
        };
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        if let Some(items) = p.items.ready_mut() {
            let before = items.len();
            items.retain(|i| i.id != item_id);
            renumber(items);
            if items.len() < before {
                p.playlist.items = p.playlist.items.saturating_sub(1);
            }
        }
        self.run(
            move |api| api.send(calls::remove_item(&item_id)),
            move |s, result| {
                if let Err(e) = result {
                    s.toast(e.message, ToastKind::Error);
                }
                s.load_playlist(page_id);
            },
        );
    }

    /// Show the videos of the playlist's channel, to add some.
    pub fn open_add_videos(&mut self, page_id: u64) {
        self.playlist_ui.addable = Addable::default();
        self.open_dialog(PlaylistDialog::AddVideos { page_id });
        self.load_addable();
    }

    /// Load the next page of the videos to pick from.
    pub fn load_addable(&mut self) {
        let Some(PlaylistDialog::AddVideos { page_id }) = self.playlist_ui.dialog else {
            return;
        };
        let Some(channel) = self
            .playlist_of(page_id)
            .map(|p| p.playlist.channel_id.clone())
        else {
            return;
        };
        let ui = &mut self.playlist_ui;
        if ui.addable.loading || !ui.addable.has_more() {
            return;
        }
        ui.addable.loading = true;
        ui.addable.error = None;
        let (next, opened) = (ui.addable.page + 1, ui.opened);
        self.run(
            move |api| api.channel_media(&channel, next),
            move |s, page| s.addable_loaded(opened, page),
        );
    }

    pub(crate) fn addable_loaded(&mut self, opened: u64, page: api::Result<api::Page<Media>>) {
        let ui = &mut self.playlist_ui;
        if ui.opened != opened {
            return;
        }
        let list = &mut ui.addable;
        list.loading = false;
        match page {
            Ok(page) => {
                list.page += 1;
                list.pages = if page.items.is_empty() {
                    list.page
                } else {
                    page.pages.max(list.page)
                };
                list.items.extend(page.items);
            }
            Err(e) => list.error = Some(e.message),
        }
    }

    /// The dialog's count of dialogs opened, to address answers by.
    #[cfg(test)]
    pub(crate) fn playlist_dialog_opened(&self) -> u64 {
        self.playlist_ui.opened
    }

    /// Put `media` at the end of a playlist of its channel. The pages open
    /// on that playlist show it once the platform has it.
    pub fn add_to_playlist(&mut self, playlist_id: String, playlist_name: String, media: &Media) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to add videos to your playlists.");
            return;
        }
        self.playlist_ui.added.push(media.id.clone());
        let media_id = media.id.clone();
        let id = playlist_id.clone();
        self.run(
            move |api| api.send(calls::add_item(&id, &media_id)),
            move |s, result| s.added_to_playlist(playlist_id, playlist_name, result.map(|_| ())),
        );
    }

    pub(crate) fn added_to_playlist(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        result: api::Result<()>,
    ) {
        match result {
            Ok(()) => {
                self.toast(format!("Added to “{playlist_name}”."), ToastKind::Success);
                self.playlist_changed(&playlist_id);
            }
            Err(e) => {
                // What the dialog marked as added may not be.
                self.playlist_ui.added.clear();
                self.toast(e.message, ToastKind::Error);
            }
        }
    }

    /// Ask which playlist of its channel to add `media` to. For a media of
    /// one of the user's own channels ([`owns`](Self::owns)).
    pub fn open_add_to_playlist(&mut self, media: Media) {
        let channel = media.channel_id.clone();
        self.playlist_ui.choices = Loadable::Loading;
        self.open_dialog(PlaylistDialog::AddTo {
            media: Box::new(media),
        });
        let opened = self.playlist_ui.opened;
        self.run(
            move |api| api.all_playlists(&channel),
            move |s, playlists| s.playlist_choices_loaded(opened, playlists),
        );
    }

    pub(crate) fn playlist_choices_loaded(
        &mut self,
        opened: u64,
        playlists: api::Result<Vec<Playlist>>,
    ) {
        if self.playlist_ui.opened == opened {
            self.playlist_ui.choices = playlists.into();
        }
    }

    /// Add the dialog's media to the playlist chosen for it.
    pub fn add_to_chosen_playlist(&mut self, playlist_id: String, playlist_name: String) {
        if let Some(PlaylistDialog::AddTo { media }) = self.playlist_ui.dialog.take() {
            self.add_to_playlist(playlist_id, playlist_name, &media);
        }
    }

    pub fn open_bulk_rename(&mut self, page_id: u64) {
        self.playlist_ui.find.set_text("");
        self.playlist_ui.replace.set_text("");
        self.playlist_ui.ignore_case = false;
        // A regular expression unless told otherwise, as on the site.
        self.playlist_ui.regex = true;
        self.open_dialog(PlaylistDialog::BulkRename { page_id });
    }

    /// How the dialog's find and replace changes a title, when it holds
    /// something to find.
    fn bulk_rename(&self) -> Result<Option<Rename>, String> {
        let ui = &self.playlist_ui;
        Rename::new(ui.find.text(), ui.replace.text(), ui.ignore_case, ui.regex)
    }

    /// Why the dialog's find and replace can't be done: what is to find
    /// isn't a regular expression.
    pub fn bulk_rename_error(&self) -> Option<String> {
        self.bulk_rename().err()
    }

    /// The titles of the playlist's videos that the dialog's find and
    /// replace would change.
    pub fn bulk_renames(&self, page_id: u64) -> Vec<Retitle> {
        let Some(page) = self.playlist_of(page_id) else {
            return Vec::new();
        };
        let Ok(Some(rename)) = self.bulk_rename() else {
            return Vec::new();
        };
        let items = page.items.ready().map_or(&[][..], Vec::as_slice);
        items
            .iter()
            .filter(|item| !item.media.id.is_empty())
            .filter_map(|item| {
                let media = &item.media;
                let new = rename.apply(&media.name);
                (new != media.name).then(|| Retitle {
                    channel_id: match media.channel_id.is_empty() {
                        true => page.playlist.channel_id.clone(),
                        false => media.channel_id.clone(),
                    },
                    media_id: media.id.clone(),
                    old: media.name.clone(),
                    new,
                })
            })
            .collect()
    }

    /// Rename the videos as the dialog shows, one after the other.
    pub fn apply_bulk_rename(&mut self, page_id: u64) {
        let titles: Vec<Retitle> = self
            .bulk_renames(page_id)
            .into_iter()
            .filter(|t| !t.blank())
            .collect();
        if titles.is_empty() || self.playlist_ui.busy {
            return;
        }
        self.playlist_ui.busy = true;
        // What it shows from now on, whatever the platform makes of it.
        if let Some(items) = self
            .playlist_page(page_id)
            .and_then(|p| p.items.ready_mut())
        {
            for item in items {
                if let Some(title) = titles.iter().find(|t| t.media_id == item.media.id) {
                    item.media.name = title.new.clone();
                }
            }
        }
        self.run(
            move |api| {
                let failed: Vec<String> = titles
                    .iter()
                    .filter(|t| {
                        api.send(calls::rename_media(&t.channel_id, &t.media_id, &t.new))
                            .is_err()
                    })
                    .map(|t| t.old.clone())
                    .collect();
                (titles.len(), failed)
            },
            move |s, (asked, failed)| s.bulk_renamed(page_id, asked, failed),
        );
    }

    /// The platform was asked to rename `asked` videos; those titled
    /// `failed` it didn't.
    pub(crate) fn bulk_renamed(&mut self, page_id: u64, asked: usize, failed: Vec<String>) {
        self.playlist_ui.busy = false;
        self.playlist_ui.dialog = None;
        let renamed = (asked - failed.len()) as u64;
        if renamed > 0 {
            self.toast(
                format!(
                    "Renamed {}.",
                    crate::format::plural(renamed, "video", "videos")
                ),
                ToastKind::Success,
            );
        }
        if !failed.is_empty() {
            self.toast(
                format!("These couldn't be renamed: {}", failed.join(", ")),
                ToastKind::Error,
            );
        }
        self.load_playlist(page_id);
    }

    pub fn open_playlist_links(&mut self, page_id: u64) {
        self.playlist_ui.link_id.set_text("");
        self.open_dialog(PlaylistDialog::Links { page_id });
    }

    /// Link the playlist to the page the dialog names: an id at the
    /// provider chosen, or a link to the page, which says both.
    pub fn add_playlist_link(&mut self, page_id: u64) {
        let ui = &self.playlist_ui;
        let typed = ui.link_id.text().trim().to_owned();
        let (provider, id) = api::detect_link(&typed)
            .unwrap_or_else(|| (ui.provider.selected().unwrap_or(0), typed));
        if id.is_empty() || ui.busy {
            return;
        }
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let (channel, playlist) = (p.playlist.channel_id.clone(), p.playlist.id.clone());
        self.playlist_ui.provider.set_selected(Some(provider));
        self.playlist_ui.busy = true;
        self.run(
            move |api| {
                api.send(calls::add_link(
                    &channel,
                    &playlist,
                    PROVIDERS[provider].key,
                    &id,
                ))
            },
            move |s, result| {
                if result.is_ok() {
                    s.playlist_ui.link_id.set_text("");
                }
                s.link_changed(page_id, "External link added.", result.map(|_| ()));
            },
        );
    }

    /// Have the platform fetch again what the provider says of a link.
    pub fn refresh_playlist_link(&mut self, page_id: u64, link_id: String) {
        if self.playlist_ui.busy {
            return;
        }
        self.playlist_ui.busy = true;
        self.run(
            move |api| api.send(calls::refresh_link(&link_id)),
            move |s, result| s.link_changed(page_id, "Metadata refreshed.", result.map(|_| ())),
        );
    }

    /// Remove a link: asked once, it wants confirming; asked again, it
    /// goes.
    pub fn remove_playlist_link(&mut self, page_id: u64, link_id: String) {
        let ui = &mut self.playlist_ui;
        if ui.busy {
            return;
        }
        if ui.confirm_link.as_deref() != Some(link_id.as_str()) {
            ui.confirm_link = Some(link_id);
            return;
        }
        ui.confirm_link = None;
        ui.busy = true;
        self.run(
            move |api| api.send(calls::remove_link(&link_id)),
            move |s, result| s.link_changed(page_id, "External link removed.", result.map(|_| ())),
        );
    }

    pub fn keep_playlist_link(&mut self) {
        self.playlist_ui.confirm_link = None;
    }

    pub(crate) fn link_changed(&mut self, page_id: u64, done: &str, result: api::Result<()>) {
        self.playlist_ui.busy = false;
        match result {
            Ok(()) => {
                self.toast(done, ToastKind::Success);
                self.load_playlist(page_id);
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    // ---- Playing through -------------------------------------------------

    /// Play the video at `at` of the playlist page `page_id`, and the
    /// playlist on from there.
    pub fn open_playlist_item(&mut self, page_id: u64, at: usize) {
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let Some(items) = p.items.ready() else {
            return;
        };
        let Some(media) = items.get(at).filter(|i| i.playable()).map(|i| &i.media) else {
            return;
        };
        let channel = p.playlist.channel_id.clone();
        let mut page = MediaPage::new(
            channel_of(media, &channel),
            media.key.clone(),
            Loadable::Ready(media.clone()),
        );
        let mut queue = Queue::new(channel, p.playlist.clone(), p.channel_name.clone());
        queue.items = Loadable::Ready(items.clone());
        queue.play(at);
        page.queue = Some(queue);
        let id = self.push(PageKind::Media(page));
        self.load_media(id);
        self.play(id, false);
    }

    /// Play a playlist from its first video.
    pub fn play_playlist(&mut self, page_id: u64) {
        let first = self
            .playlist_of(page_id)
            .and_then(|p| p.items.ready())
            .and_then(|items| items.iter().position(PlaylistItem::playable));
        if let Some(first) = first {
            self.open_playlist_item(page_id, first);
        }
    }

    /// Open a video in a playlist knowing only the address: the channel's
    /// key, the playlist's, and the video's place in it (or its key).
    pub fn open_playlist_item_at(&mut self, channel: String, playlist: String, position: String) {
        // Which media it is the playlist will say.
        let mut page = MediaPage::new(channel.clone(), String::new(), Loadable::Loading);
        let named = Playlist {
            id: playlist.clone(),
            channel_id: channel.clone(),
            key: playlist,
            ..Playlist::default()
        };
        let mut queue = Queue::new(channel.clone(), named, channel);
        queue.want = Some(position);
        page.queue = Some(queue);
        let id = self.push(PageKind::Media(page));
        self.load_queue(id);
    }

    fn load_queue(&mut self, page_id: u64) {
        let Some(queue) = self.media_page(page_id).and_then(|p| p.queue.as_ref()) else {
            return;
        };
        let (channel, key) = (queue.channel.clone(), queue.playlist.id.clone());
        self.run(
            move |api| {
                (
                    api.playlist(&channel, &key),
                    api.playlist_items(&channel, &key),
                )
            },
            move |s, (playlist, items)| s.queue_loaded(page_id, playlist, items),
        );
    }

    /// The playlist an address named arrived: play the video it asked for.
    pub(crate) fn queue_loaded(
        &mut self,
        page_id: u64,
        playlist: api::Result<Playlist>,
        items: api::Result<Vec<PlaylistItem>>,
    ) {
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let Some(queue) = &mut p.queue else {
            return;
        };
        if let Ok(playlist) = playlist {
            queue.playlist = playlist;
        }
        let at = match items {
            Ok(items) => {
                let at = queue.want.as_deref().and_then(|want| wanted(&items, want));
                queue.items = Loadable::Ready(items);
                at.ok_or_else(|| "This playlist has no video there.".to_owned())
            }
            Err(e) => {
                queue.items = Loadable::Failed(e.message.clone());
                Err(e.message)
            }
        };
        match at {
            Ok(at) => self.show_queue_item(page_id, at),
            Err(why) => p.media = Loadable::Failed(why),
        }
    }

    /// Ask again for the playlist a media page waits for to know its
    /// media; `false` when it waits for none.
    pub(super) fn retry_queue(&mut self, page_id: u64) -> bool {
        let Some(p) = self.media_page(page_id) else {
            return false;
        };
        if !p.key.is_empty() || p.queue.is_none() {
            return false;
        }
        p.media = Loadable::Loading;
        self.load_queue(page_id);
        true
    }

    /// Have the media page `page_id` play the video at `at` of its
    /// playlist, in the place of the one it played. It becomes another
    /// page (what was asked for the last video isn't told to this one),
    /// in the same place.
    pub fn show_queue_item(&mut self, page_id: u64, at: usize) {
        let Some(place) = self.pages.iter().position(|p| p.id == page_id) else {
            return;
        };
        let PageKind::Media(p) = &mut self.pages[place].kind else {
            return;
        };
        let Some(queue) = &p.queue else {
            return;
        };
        let Some(media) = queue.items().get(at).filter(|i| i.playable()) else {
            return;
        };
        let media = media.media.clone();
        let mut next = MediaPage::new(
            channel_of(&media, &queue.channel),
            media.key.clone(),
            Loadable::Ready(media),
        );
        // (The video that played closes with its page.)
        next.queue = p.queue.take().map(|mut queue| {
            queue.play(at);
            queue
        });
        let id = self.next_id;
        self.next_id += 1;
        self.pages[place] = Page {
            id,
            kind: PageKind::Media(next),
        };
        self.load_media(id);
        self.play(id, false);
    }

    /// Go to the next video of the playlist page `page_id` plays through,
    /// or the one before.
    pub fn queue_step(&mut self, page_id: u64, forward: bool) {
        let to = self
            .media_page(page_id)
            .and_then(|p| p.queue.as_ref())
            .and_then(|queue| queue.neighbour(forward));
        if let Some(to) = to {
            self.show_queue_item(page_id, to);
        }
    }

    /// The list of the playlist the media page showing plays through, for
    /// its widget.
    pub fn queue_list(&mut self) -> &mut ListState {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Media(MediaPage {
                queue: Some(queue), ..
            })) => &mut queue.list,
            _ => &mut self.spare_list,
        }
    }

    /// Open the page of the playlist a media page plays through.
    pub fn open_queue_playlist(&mut self, page_id: u64) {
        let queue = self.media_page(page_id).and_then(|p| p.queue.as_ref());
        if let Some((playlist, channel)) =
            queue.map(|q| (q.playlist.clone(), q.channel_name.clone()))
        {
            self.open_playlist(playlist, channel);
        }
    }

    /// The video of page `page_id` says something changed: at its end, the
    /// playlist goes on.
    pub(super) fn playback_changed(&mut self, page_id: u64) {
        let ended = self.media_page(page_id).is_some_and(|p| {
            p.queue.is_some()
                && p.player()
                    .is_some_and(|player| player.video.status() == VideoStatus::Ended)
        });
        if ended && self.autoplays_next() {
            self.queue_step(page_id, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::Images;
    use klbfw::json;

    fn state() -> State {
        State::new(Images::new(0))
    }

    fn item(n: u64) -> PlaylistItem {
        PlaylistItem {
            id: format!("chpli-{n}"),
            index: n,
            media: Media {
                id: format!("chmed-{n}"),
                channel_id: "chan-1".into(),
                key: format!("key{n}"),
                name: format!("Series - {n:02} [HD]"),
                ..Media::default()
            },
        }
    }

    fn playlist() -> Playlist {
        Playlist {
            id: "chpls-1".into(),
            channel_id: "chan-1".into(),
            key: "pl".into(),
            name: "A Series".into(),
            items: 4,
            visibility: Some(Visibility::Unlisted),
            name_text: "text-1".into(),
            ..Playlist::default()
        }
    }

    /// A playlist page with four videos.
    fn open(s: &mut State) -> u64 {
        s.open_playlist(playlist(), "Sample".into());
        let id = s.top().id;
        s.playlist_items_loaded(id, 1, Ok((1..=4).map(item).collect()));
        id
    }

    fn order(s: &State, page_id: u64) -> Vec<(String, u64)> {
        let items = s.playlist_of(page_id).unwrap().items.ready().unwrap();
        items.iter().map(|i| (i.id.clone(), i.index)).collect()
    }

    fn playing(s: &State) -> (&MediaPage, &Queue) {
        let PageKind::Media(p) = &s.top().kind else {
            panic!("not a media page: {:?}", s.top().kind);
        };
        (p, p.queue.as_ref().expect("a playlist"))
    }

    #[test]
    fn an_item_moved_takes_its_place_and_the_others_move_over() {
        let mut s = state();
        let id = open(&mut s);
        s.move_playlist_item(id, "chpli-4", 2);
        let ids = |s: &State| -> Vec<String> { order(s, id).into_iter().map(|(i, _)| i).collect() };
        assert_eq!(ids(&s), ["chpli-1", "chpli-4", "chpli-2", "chpli-3"]);
        assert!(
            order(&s, id)
                .iter()
                .enumerate()
                .all(|(i, (_, n))| *n == i as u64 + 1)
        );
        s.nudge_playlist_item(id, "chpli-4", -1);
        assert_eq!(ids(&s), ["chpli-4", "chpli-1", "chpli-2", "chpli-3"]);
        // Nowhere further to go.
        s.nudge_playlist_item(id, "chpli-4", -1);
        s.nudge_playlist_item(id, "chpli-3", 1);
        s.move_playlist_item(id, "chpli-9", 1);
        assert_eq!(ids(&s), ["chpli-4", "chpli-1", "chpli-2", "chpli-3"]);
    }

    #[test]
    fn an_item_is_removed_once_confirmed() {
        let mut s = state();
        let id = open(&mut s);
        s.ask_remove_playlist_item(id, "chpli-2");
        assert!(matches!(
            &s.playlist_ui.dialog,
            Some(PlaylistDialog::Remove { name, .. }) if name == "Series - 02 [HD]"
        ));
        assert_eq!(order(&s, id).len(), 4);
        s.remove_playlist_item();
        assert_eq!(s.playlist_ui.dialog, None);
        assert_eq!(
            order(&s, id),
            [
                ("chpli-1".to_owned(), 1),
                ("chpli-3".to_owned(), 2),
                ("chpli-4".to_owned(), 3)
            ]
        );
        assert_eq!(s.playlist_of(id).unwrap().playlist.items, 3);
    }

    #[test]
    fn an_answer_to_an_earlier_load_is_dropped_and_a_failure_keeps_what_showed() {
        let mut s = state();
        let id = open(&mut s);
        s.load_playlist(id);
        s.playlist_items_loaded(id, 1, Ok(Vec::new()));
        assert_eq!(order(&s, id).len(), 4);
        s.playlist_items_loaded(id, 2, Err(api::Error::new("No network")));
        assert_eq!(order(&s, id).len(), 4);
        assert_eq!(s.toasts.len(), 1);
        s.playlist_items_loaded(id, 2, Ok(vec![item(1)]));
        assert_eq!(order(&s, id).len(), 1);

        // With nothing to keep, the page says what went wrong.
        s.open_playlist_at("sample".into(), "other".into());
        let id = s.top().id;
        s.playlist_items_loaded(id, 1, Err(api::Error::new("No network")));
        assert_eq!(
            s.playlist_of(id).unwrap().items,
            Loadable::Failed("No network".into())
        );
    }

    #[test]
    fn a_bulk_rename_changes_the_titles_that_match() {
        let mut s = state();
        let id = open(&mut s);
        s.open_bulk_rename(id);
        assert!(s.bulk_renames(id).is_empty());
        // As it is written, not as a regular expression would read it.
        s.playlist_ui.regex = false;
        s.playlist_ui.find.set_text(" [hd]");
        assert!(s.bulk_renames(id).is_empty());
        s.playlist_ui.ignore_case = true;
        let titles = s.bulk_renames(id);
        assert_eq!(titles.len(), 4);
        assert_eq!(
            (titles[0].old.as_str(), titles[0].new.as_str()),
            ("Series - 01 [HD]", "Series - 01")
        );
        assert_eq!(
            (titles[0].channel_id.as_str(), titles[0].media_id.as_str()),
            ("chan-1", "chmed-1")
        );
        // A title nothing would be left of is left alone.
        s.playlist_ui.find.set_text("Series - 03 [HD]");
        let titles = s.bulk_renames(id);
        assert!(titles.len() == 1 && titles[0].blank());
        s.apply_bulk_rename(id);
        assert!(!s.playlist_ui.busy);

        s.playlist_ui.find.set_text("Series");
        s.playlist_ui.replace.set_text("Show");
        s.apply_bulk_rename(id);
        assert!(s.playlist_ui.busy);
        let items = s.playlist_of(id).unwrap().items.ready().unwrap();
        assert_eq!(items[2].media.name, "Show - 03 [HD]");
        s.bulk_renamed(id, 4, vec!["Series - 02 [HD]".into()]);
        assert_eq!(s.playlist_ui.dialog, None);
        // One for what worked, one for what didn't.
        assert_eq!(s.toasts.len(), 2);
    }

    #[test]
    fn replacing_finds_every_match() {
        assert_eq!(replace_all("a-b-c", "-", " ", false), "a b c");
        assert_eq!(replace_all("aaa", "aa", "b", false), "ba");
        assert_eq!(replace_all("École ÉCOLE", "école", "x", true), "x x");
        assert_eq!(replace_all("École", "école", "x", false), "École");
        assert_eq!(replace_all("abc", "", "x", false), "abc");
    }

    #[test]
    fn a_new_playlist_opens_once_made() {
        let mut s = state();
        let channel = Channel {
            id: "chan-1".into(),
            name: "Sample".into(),
            ..Channel::default()
        };
        s.open_new_playlist(&channel);
        // Nothing to make without a name.
        s.create_playlist();
        assert!(!s.playlist_ui.busy);
        s.playlist_ui.name.set_text(" Mornings ");
        s.create_playlist();
        assert!(s.playlist_ui.busy);
        // It waits for the platform.
        s.close_playlist_dialog();
        assert!(s.playlist_ui.dialog.is_some());

        s.playlist_created("Sample".into(), Err(api::Error::new("No.")));
        assert!(s.playlist_ui.dialog.is_some() && !s.playlist_ui.busy);
        assert_eq!(s.toasts.len(), 1);
        s.playlist_created("Sample".into(), Ok(playlist()));
        assert_eq!(s.playlist_ui.dialog, None);
        let PageKind::Playlist(p) = &s.top().kind else {
            panic!("not the playlist: {:?}", s.top().kind);
        };
        assert_eq!((p.playlist.id.as_str(), p.described), ("chpls-1", true));
        assert_eq!(p.visibility.selected(), Some(1));
    }

    #[test]
    fn renaming_and_who_sees_it() {
        let mut s = state();
        let id = open(&mut s);
        s.open_rename_playlist(id);
        assert_eq!(s.playlist_ui.name.text(), "A Series");
        // Its names in every language are on their way: nothing to send.
        assert_eq!(s.playlist_ui.names, Loadable::Loading);
        s.rename_playlist(id);
        assert!(!s.playlist_ui.busy);
        let opened = s.playlist_dialog_opened();
        let names = json!({"en-US": "A Series", "ja-JP": "シリーズ"});
        let names = names.as_object().unwrap().clone();
        // For a dialog closed since.
        s.playlist_names_loaded(opened - 1, Ok(names.clone()));
        assert_eq!(s.playlist_ui.names, Loadable::Loading);
        s.playlist_names_loaded(opened, Ok(names));
        assert_eq!(s.playlist_ui.language.selected(), Some(0));

        // Its name in the other language, then in the one the page shows.
        s.playlist_ui.language.set_selected(Some(1));
        s.playlist_language_chosen();
        assert_eq!(s.playlist_ui.name.text(), "シリーズ");
        s.playlist_ui.name.set_text(" 新 ");
        s.playlist_ui.language.set_selected(Some(0));
        s.playlist_language_chosen();
        assert_eq!(s.playlist_ui.name.text(), "A Series");
        // None is taken away.
        s.playlist_ui.name.set_text(" ");
        s.rename_playlist(id);
        assert!(!s.playlist_ui.busy);
        s.playlist_ui.name.set_text("Another");
        s.hold_name();
        let (sent, shown) = s.names_held("A Series").expect("names to send");
        assert_eq!(
            Value::Object(sent),
            json!({"en-US": "Another", "ja-JP": "新"})
        );
        assert_eq!(shown, "Another");
        s.rename_playlist(id);
        assert!(s.playlist_ui.busy);
        s.playlist_renamed(id, "Another".into(), Ok(()));
        assert_eq!(s.playlist_of(id).unwrap().playlist.name, "Another");
        assert_eq!(s.title(), "Another - FF.ST");

        if let Some(p) = s.playlist_page(id) {
            p.visibility.set_selected(Some(0));
        }
        s.playlist_visibility_chosen(id);
        assert_eq!(
            s.playlist_of(id).unwrap().playlist.visibility,
            Some(Visibility::Public)
        );
        // What the platform says wins.
        s.playlist_described(id, Ok(playlist()), Err(api::Error::new("")));
        assert_eq!(s.playlist_of(id).unwrap().visibility.selected(), Some(1));
    }

    #[test]
    fn a_name_shown_in_a_language_of_its_own_is_the_one_renamed() {
        let mut s = state();
        let id = open(&mut s);
        if let Some(p) = s.playlist_page(id) {
            p.playlist.name = "シリーズ".into();
        }
        s.open_rename_playlist(id);
        let opened = s.playlist_dialog_opened();
        let names = json!({"en-US": "A Series", "ja-JP": "シリーズ"});
        s.playlist_names_loaded(opened, Ok(names.as_object().unwrap().clone()));
        assert_eq!(s.playlist_ui.language.selected(), Some(1));
        s.playlist_ui.name.set_text("新");
        s.hold_name();
        let (sent, shown) = s.names_held("シリーズ").unwrap();
        assert_eq!(
            Value::Object(sent),
            json!({"en-US": "A Series", "ja-JP": "新"})
        );
        assert_eq!(shown, "新");

        // The names that don't come are said, and nothing is sent.
        s.open_rename_playlist(id);
        let opened = s.playlist_dialog_opened();
        s.playlist_names_loaded(opened, Err(api::Error::new("No network")));
        assert_eq!(s.playlist_ui.names, Loadable::Failed("No network".into()));
        s.rename_playlist(id);
        assert!(!s.playlist_ui.busy);

        // One that says nothing of its languages has the one name.
        if let Some(p) = s.playlist_page(id) {
            p.playlist.name_text.clear();
        }
        s.open_rename_playlist(id);
        s.playlist_ui.name.set_text("Evenings");
        let (sent, _) = s.names_held("シリーズ").unwrap();
        assert_eq!(Value::Object(sent), json!({"en-US": "Evenings"}));
    }

    #[test]
    fn a_regular_expression_renames_with_what_its_groups_caught() {
        let mut s = state();
        let id = open(&mut s);
        s.open_bulk_rename(id);
        assert!(s.playlist_ui.regex);
        s.playlist_ui.find.set_text(r"^(\w+) - (\d+) \[HD\]$");
        s.playlist_ui.replace.set_text("$2. $1");
        let titles = s.bulk_renames(id);
        assert_eq!(titles.len(), 4);
        assert_eq!(titles[2].new, "03. Series");
        assert_eq!(s.bulk_rename_error(), None);

        // Half written, it says what is wrong with it and changes nothing.
        s.playlist_ui.find.set_text(r"(\d+");
        assert!(s.bulk_renames(id).is_empty());
        assert_eq!(
            s.bulk_rename_error().as_deref(),
            Some("This isn't a regular expression the app reads: unclosed group.")
        );
        s.apply_bulk_rename(id);
        assert!(!s.playlist_ui.busy);
        // What JavaScript reads and this doesn't.
        s.playlist_ui.find.set_text(r"\d+(?= \[)");
        let error = s.bulk_rename_error().expect("no look-ahead");
        assert!(error.contains("look-around"), "{error}");
        s.playlist_ui.find.set_text(r"(\d)\1");
        let error = s.bulk_rename_error().expect("no back-reference");
        assert!(error.contains("backreferences"), "{error}");

        // The same text as it is written finds nothing: no title holds it.
        s.playlist_ui.regex = false;
        s.playlist_ui.find.set_text(r"\d+");
        assert_eq!(s.bulk_rename_error(), None);
        assert!(s.bulk_renames(id).is_empty());
        s.playlist_ui.regex = true;
        s.playlist_ui.ignore_case = true;
        s.playlist_ui.find.set_text("series");
        s.playlist_ui.replace.set_text("<$&>");
        assert_eq!(s.bulk_renames(id)[0].new, "<Series> - 01 [HD]");
    }

    /// What JavaScript's `replace` makes of its second argument.
    #[test]
    fn a_replacement_is_read_as_the_site_reads_it() {
        let renamed = |find: &str, with: &str, title: &str| {
            let rename = Rename::new(find, with, false, true).unwrap().unwrap();
            rename.apply(title)
        };
        assert_eq!(renamed(r"(\d+)x(\d+)", "S$1E$2", "Show 1x02"), "Show S1E02");
        // A group there isn't stands for itself, as does a lone dollar.
        assert_eq!(renamed(r"(a)", "$2 $0 $ $1$", "a"), "$2 $0 $ a$");
        // Two digits name a group where there are that many, else one.
        assert_eq!(renamed(r"(a)", "$10 $01", "a"), "a0 a");
        let twelve = "(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)";
        assert_eq!(renamed(twelve, "$12$1", "abcdefghijkl"), "la");
        assert_eq!(renamed(r"b", "[$`|$&|$'|$$]", "abc"), "a[a|b|c|$]c");
        assert_eq!(renamed(r"(?<n>\d+)", "#$<n> $<none>.", "ep 7"), "ep #7 .");
        // Without named groups, that is only text.
        assert_eq!(renamed(r"\d+", "$<n>", "ep 7"), "ep $<n>");
        // A group that caught nothing is nothing.
        assert_eq!(renamed(r"(x)?7", "[$1]", "ep 7"), "ep []");
        assert_eq!(renamed(r"\/|\.", "-", "a/b.c"), "a-b-c");
        assert_eq!(renamed(r"x*", "-", "abc"), "-a-b-c-");
    }

    #[test]
    fn an_item_is_moved_to_the_place_typed() {
        let mut s = state();
        let id = open(&mut s);
        s.ask_move_playlist_item(id, "chpli-4");
        assert!(matches!(
            &s.playlist_ui.dialog,
            Some(PlaylistDialog::Move { name, .. }) if name == "Series - 04 [HD]"
        ));
        assert_eq!(s.playlist_ui.position.text(), "4");
        // Places the playlist doesn't have, and what isn't one.
        for typed in ["0", "5", "-1", "+2", "two", "", "1.5"] {
            s.playlist_ui.position.set_text(typed);
            assert_eq!(s.move_target(id), None, "{typed:?}");
            s.move_to_position();
            assert!(s.playlist_ui.dialog.is_some());
        }
        s.playlist_ui.position.set_text(" 1 ");
        assert_eq!(s.move_target(id), Some(1));
        s.move_to_position();
        assert_eq!(s.playlist_ui.dialog, None);
        let ids: Vec<String> = order(&s, id).into_iter().map(|(i, _)| i).collect();
        assert_eq!(ids, ["chpli-4", "chpli-1", "chpli-2", "chpli-3"]);
    }

    #[test]
    fn following_a_playlist_needs_an_account_and_is_taken_back_when_refused() {
        let mut s = state();
        let id = open(&mut s);
        let followed = |s: &State| {
            let p = &s.playlist_of(id).unwrap().playlist;
            (p.followed, p.followers)
        };
        s.toggle_playlist_follow(id);
        assert_eq!(followed(&s), (false, 0));
        assert_eq!(s.toasts.len(), 1);

        s.account = super::super::Account::SignedIn {
            user: None,
            kept: crate::auth::Kept::SessionOnly,
        };
        s.toggle_playlist_follow(id);
        assert_eq!(followed(&s), (true, 1));
        s.playlist_followed("chpls-1", true, Ok(()));
        assert_eq!(followed(&s), (true, 1));
        s.toggle_playlist_follow(id);
        assert_eq!(followed(&s), (false, 0));
        s.playlist_followed("chpls-1", false, Err(api::Error::new("No.")));
        assert_eq!(followed(&s), (true, 1));
        assert_eq!(s.toasts.len(), 2);
    }

    #[test]
    fn the_watchlist_follows_what_is_followed_elsewhere() {
        let mut s = state();
        s.account = super::super::Account::SignedIn {
            user: None,
            kept: crate::auth::Kept::SessionOnly,
        };
        s.open_following();
        let following = s.top().id;
        let other = Followed {
            playlist: Playlist {
                id: "chpls-2".into(),
                channel_id: "chan-2".into(),
                name: "Another".into(),
                followers: 7,
                followed: true,
                ..Playlist::default()
            },
            channel_name: "Elsewhere".into(),
        };
        s.watchlist_loaded(following, Ok(vec![other]));
        let listed = |s: &State| -> Vec<(String, bool, u64)> {
            let Some(PageKind::Following(p)) = s.pages.get(1).map(|p| &p.kind) else {
                panic!("no watchlist");
            };
            let listed = p.playlists.ready().unwrap().iter();
            listed
                .map(|f| {
                    let p = &f.playlist;
                    (
                        format!("{} of {}", p.name, f.channel_name),
                        p.followed,
                        p.followers,
                    )
                })
                .collect()
        };

        // A playlist followed from its page is in the list under it, first.
        let id = open(&mut s);
        s.toggle_playlist_follow(id);
        assert_eq!(
            listed(&s),
            [
                ("A Series of Sample".to_owned(), true, 1),
                ("Another of Elsewhere".to_owned(), true, 7)
            ]
        );
        // Refused, it says so there too; taken back, it isn't listed twice.
        s.playlist_followed("chpls-1", true, Err(api::Error::new("No.")));
        assert!(!listed(&s)[0].1);
        s.toggle_playlist_follow(id);
        assert_eq!(listed(&s).len(), 2);
        assert_eq!(listed(&s)[0], ("A Series of Sample".to_owned(), true, 1));

        // Taken out from the watchlist itself, its page says so; it stays
        // listed, with the way back.
        s.toggle_watchlist(following, "chpls-1");
        assert_eq!(listed(&s)[0], ("A Series of Sample".to_owned(), false, 0));
        assert!(!s.playlist_of(id).unwrap().playlist.followed);
        s.toggle_watchlist(following, "chpls-2");
        assert_eq!(listed(&s)[1], ("Another of Elsewhere".to_owned(), false, 6));
        s.playlist_followed("chpls-2", false, Err(api::Error::new("No.")));
        assert_eq!(listed(&s)[1], ("Another of Elsewhere".to_owned(), true, 7));
    }

    /// The playlists page `id` lists, by their names.
    fn listed(s: &mut State, id: u64) -> Vec<String> {
        let page = s.channel_page(id).unwrap();
        let playlists = page.playlists.as_ref().and_then(Loadable::ready);
        playlists
            .map(|list| list.iter().map(|p| p.name.clone()).collect())
            .unwrap_or_default()
    }

    fn named(names: &[&str], pages: u32, total: u64) -> api::Result<api::Page<Playlist>> {
        Ok(api::Page {
            items: names
                .iter()
                .map(|name| Playlist {
                    name: (*name).into(),
                    ..playlist()
                })
                .collect(),
            pages,
            total,
        })
    }

    #[test]
    fn a_channels_playlists_load_a_page_at_a_time_and_are_searched() {
        let mut s = state();
        s.open_channel("sample");
        let id = s.top().id;
        let channel = Channel {
            id: "chan-1".into(),
            key: "sample".into(),
            ..Channel::default()
        };
        s.channel_page(id).unwrap().channel = Loadable::Ready(channel);
        s.set_channel_tab(id, super::super::ChannelTab::Playlists);
        let page = s.channel_page(id).unwrap();
        assert_eq!(page.playlists, Some(Loadable::Loading));
        assert!(page.listing.loading);
        let epoch = s.channel_playlists_epoch(id);

        s.channel_playlists_loaded(id, epoch, named(&["A", "B"], 2, 3));
        assert_eq!(listed(&mut s, id), ["A", "B"]);
        let list = &s.channel_page(id).unwrap().listing;
        assert!((list.page, list.total, list.has_more()) == (1, 3, true) && !list.loading);
        // Scrolled near its end: the next page, asked for once.
        s.more_channel_playlists(id);
        s.more_channel_playlists(id);
        assert!(s.channel_page(id).unwrap().listing.loading);
        // One that doesn't come is said at the list's end, and asked again.
        s.channel_playlists_loaded(id, epoch, Err(api::Error::new("No network")));
        let list = &s.channel_page(id).unwrap().listing;
        assert_eq!(list.error.as_deref(), Some("No network"));
        assert_eq!(listed(&mut s, id), ["A", "B"]);
        s.more_channel_playlists(id);
        s.channel_playlists_loaded(id, epoch, named(&["C"], 2, 3));
        assert_eq!(listed(&mut s, id), ["A", "B", "C"]);
        let list = &s.channel_page(id).unwrap().listing;
        assert!(!list.has_more() && list.error.is_none());
        s.more_channel_playlists(id);
        assert!(!s.channel_page(id).unwrap().listing.loading);

        // Searched: what was listed stays up until what was found comes,
        // and the answer to what was asked before is dropped.
        s.channel_page(id).unwrap().listing.search.set_text(" c ");
        s.search_channel_playlists(id);
        let list = &s.channel_page(id).unwrap().listing;
        assert_eq!((list.asked.as_str(), list.page), ("c", 0));
        assert_eq!(listed(&mut s, id), ["A", "B", "C"]);
        s.channel_playlists_loaded(id, epoch, named(&["Z"], 1, 1));
        assert_eq!(listed(&mut s, id), ["A", "B", "C"]);
        let searched = s.channel_playlists_epoch(id);
        assert_ne!(searched, epoch);
        // The same again asks for nothing.
        s.search_channel_playlists(id);
        assert_eq!(s.channel_playlists_epoch(id), searched);
        s.channel_playlists_loaded(id, searched, named(&["C"], 1, 1));
        assert_eq!(listed(&mut s, id), ["C"]);
        assert_eq!(s.channel_page(id).unwrap().listing.total, 1);

        s.clear_playlist_search(id);
        let list = &s.channel_page(id).unwrap().listing;
        assert!(list.asked.is_empty() && list.search.text().is_empty() && list.loading);

        // The first page failing with nothing to show says so on the page.
        s.reload();
        let epoch = s.channel_playlists_epoch(id);
        s.channel_page(id).unwrap().channel = Loadable::Ready(Channel {
            id: "chan-1".into(),
            ..Channel::default()
        });
        s.channel_page(id).unwrap().playlists = None;
        s.set_channel_tab(id, super::super::ChannelTab::Playlists);
        assert_eq!(s.channel_playlists_epoch(id), epoch + 1);
        s.channel_playlists_loaded(id, epoch + 1, Err(api::Error::new("No network")));
        assert_eq!(
            s.channel_page(id).unwrap().playlists,
            Some(Loadable::Failed("No network".into()))
        );
    }

    #[test]
    fn links_are_added_by_id_or_by_address_and_removed_when_confirmed() {
        let mut s = state();
        let id = open(&mut s);
        s.open_playlist_links(id);
        s.add_playlist_link(id);
        assert!(!s.playlist_ui.busy);
        s.playlist_ui
            .link_id
            .set_text("https://anilist.co/anime/1/x");
        s.add_playlist_link(id);
        assert!(s.playlist_ui.busy);
        assert_eq!(s.playlist_ui.provider.selected(), Some(4));
        s.link_changed(id, "External link added.", Ok(()));
        assert!(!s.playlist_ui.busy);

        s.remove_playlist_link(id, "chpex-1".into());
        assert_eq!(s.playlist_ui.confirm_link.as_deref(), Some("chpex-1"));
        assert!(!s.playlist_ui.busy);
        s.keep_playlist_link();
        s.remove_playlist_link(id, "chpex-1".into());
        s.remove_playlist_link(id, "chpex-1".into());
        assert!(s.playlist_ui.busy && s.playlist_ui.confirm_link.is_none());
    }

    #[test]
    fn the_videos_to_add_load_a_page_at_a_time() {
        let mut s = state();
        let id = open(&mut s);
        s.open_add_videos(id);
        assert!(s.playlist_ui.addable.loading);
        let opened = s.playlist_dialog_opened();
        let page = |n: u64, pages| {
            Ok(api::Page {
                items: vec![item(n).media],
                pages,
                total: 2,
            })
        };
        // For a dialog closed since.
        s.addable_loaded(opened - 1, page(9, 2));
        assert!(s.playlist_ui.addable.items.is_empty());
        s.addable_loaded(opened, page(1, 2));
        assert!(s.playlist_ui.addable.has_more());
        s.load_addable();
        s.addable_loaded(opened, page(2, 2));
        assert_eq!(s.playlist_ui.addable.items.len(), 2);
        assert!(!s.playlist_ui.addable.has_more());
    }

    #[test]
    fn adding_needs_an_account_and_says_how_it_went() {
        let mut s = state();
        let media = item(1).media;
        s.add_to_playlist("chpls-1".into(), "A Series".into(), &media);
        assert!(s.playlist_ui.added.is_empty());
        assert_eq!(s.toasts.len(), 1);

        s.account = super::super::Account::SignedIn {
            user: None,
            kept: crate::auth::Kept::SessionOnly,
        };
        s.open_add_to_playlist(media);
        assert_eq!(s.playlist_ui.choices, Loadable::Loading);
        let opened = s.playlist_dialog_opened();
        s.playlist_choices_loaded(opened, Ok(vec![playlist()]));
        s.add_to_chosen_playlist("chpls-1".into(), "A Series".into());
        assert_eq!(s.playlist_ui.dialog, None);
        assert_eq!(s.playlist_ui.added, ["chmed-1"]);
        s.added_to_playlist("chpls-1".into(), "A Series".into(), Ok(()));
        assert_eq!(s.toasts.len(), 2);
        s.added_to_playlist(
            "chpls-1".into(),
            "A Series".into(),
            Err(api::Error::new("No.")),
        );
        assert!(s.playlist_ui.added.is_empty());
    }

    #[test]
    fn a_video_opened_from_a_playlist_plays_it_through() {
        let mut s = state();
        let id = open(&mut s);
        // The second is gone from under the playlist.
        if let Some(items) = s.playlist_page(id).and_then(|p| p.items.ready_mut()) {
            items[1].media = Media::default();
        }
        s.play_playlist(id);
        assert_eq!(s.pages.len(), 3);
        let (page, queue) = playing(&s);
        assert_eq!(
            (page.channel.as_str(), page.key.as_str()),
            ("chan-1", "key1")
        );
        assert_eq!(queue.at, Some(0));
        assert_eq!(queue.neighbour(false), None);

        // The next there is to play, in the same place of the stack.
        let before = s.top().id;
        s.queue_step(before, true);
        assert_eq!(s.pages.len(), 3);
        assert_ne!(s.top().id, before);
        let (page, queue) = playing(&s);
        assert_eq!((page.key.as_str(), queue.at), ("key3", Some(2)));
        assert_eq!(s.title(), "Series - 03 [HD] - FF.ST");

        let id = s.top().id;
        s.queue_step(id, false);
        assert_eq!(playing(&s).0.key, "key1");
        let id = s.top().id;
        s.show_queue_item(id, 3);
        let id = s.top().id;
        // The last: nothing follows, and nothing happens.
        s.queue_step(id, true);
        s.playback_changed(id);
        assert_eq!(s.top().id, id);
        assert_eq!(playing(&s).0.key, "key4");

        // The end of the one playing is what takes it to the next.
        s.show_queue_item(id, 2);
        let id = s.top().id;
        s.playback_changed(id);
        assert_eq!((s.top().id, playing(&s).0.key.as_str()), (id, "key3"));

        s.open_queue_playlist(id);
        assert!(matches!(&s.top().kind, PageKind::Playlist(p) if p.playlist.id == "chpls-1"));
    }

    #[test]
    fn an_address_in_a_playlist_plays_the_video_at_that_place() {
        let mut s = state();
        assert!(s.open_address("https://ff.st/@sample/~pl/3"));
        let id = s.top().id;
        let (page, queue) = playing(&s);
        assert_eq!(page.media, Loadable::Loading);
        assert_eq!(
            (queue.channel.as_str(), queue.playlist.id.as_str()),
            ("sample", "pl")
        );
        s.queue_loaded(id, Ok(playlist()), Ok((1..=4).map(item).collect()));
        let (page, queue) = playing(&s);
        assert_eq!((page.key.as_str(), queue.at), ("key3", Some(2)));
        assert_eq!(queue.playlist.name, "A Series");

        // By the video's key, as the site also writes it.
        assert!(s.open_address("@sample/~pl/key2"));
        let id = s.top().id;
        s.queue_loaded(id, Ok(playlist()), Ok((1..=4).map(item).collect()));
        assert_eq!(playing(&s).1.at, Some(1));

        // A place the playlist doesn't have, then the platform not there.
        assert!(s.open_address("@sample/~pl/9"));
        let id = s.top().id;
        s.queue_loaded(id, Ok(playlist()), Ok((1..=4).map(item).collect()));
        assert_eq!(
            playing(&s).0.media,
            Loadable::Failed("This playlist has no video there.".into())
        );
        s.retry(id);
        assert_eq!(playing(&s).0.media, Loadable::Loading);
        s.queue_loaded(
            id,
            Err(api::Error::new("No network")),
            Err(api::Error::new("No network")),
        );
        assert_eq!(playing(&s).0.media, Loadable::Failed("No network".into()));
    }

    #[test]
    fn a_video_waiting_for_its_playlist_isnt_asked_for_without_its_key() {
        let mut s = state();
        assert!(s.open_address("@sample/~pl/3"));
        let id = s.top().id;
        s.account = super::super::Account::SignedIn {
            user: None,
            kept: crate::auth::Kept::SessionOnly,
        };
        // Somebody signed in meanwhile: their channels are asked for, and
        // the playlist again, as them; not a media of no key.
        let asked = s.asked.get();
        s.reload_personal(None);
        assert_eq!(s.asked.get(), asked + 2);
        assert_eq!(playing(&s).0.media, Loadable::Loading);
        let asked = s.asked.get();
        s.load_media(id);
        assert_eq!(s.asked.get(), asked);

        // Nor one whose playlist had nothing at that place.
        assert!(s.open_address("@sample/~pl/9"));
        let failed = s.top().id;
        s.queue_loaded(failed, Ok(playlist()), Ok((1..=4).map(item).collect()));
        let asked = s.asked.get();
        s.load_media(failed);
        assert_eq!(s.asked.get(), asked);
        s.back();

        // Once the playlist named it, it is asked for like any other.
        s.queue_loaded(id, Ok(playlist()), Ok((1..=4).map(item).collect()));
        let id = s.top().id;
        assert_eq!(playing(&s).0.key, "key3");
        let asked = s.asked.get();
        s.load_media(id);
        assert_eq!(s.asked.get(), asked + 1);
    }
}
