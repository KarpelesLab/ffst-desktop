//! Playlists: a playlist's page, what its owner does to it (and to the
//! list of a channel's), and a playlist played through, one video after
//! the other.
//!
//! What the owner changes shows at once where that can be told without the
//! platform, and the playlist is read again once the platform answered: it
//! has the last word on the order and the count.

use stipple::prelude::*;
use stipple::video::VideoStatus;

use super::{Loadable, MediaPage, Page, PageKind, PlaylistPage, State};
use crate::api::playlists as calls;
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
    /// The video an address asked for, by its place or its key, until the
    /// items are there to find it among.
    want: Option<String>,
}

impl Queue {
    pub fn items(&self) -> &[PlaylistItem] {
        self.items.ready().map_or(&[], Vec::as_slice)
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

/// What the playlists' dialogs hold.
#[derive(Debug)]
pub struct PlaylistUi {
    pub dialog: Option<PlaylistDialog>,
    /// The platform is being asked for what the dialog does.
    pub busy: bool,
    /// A playlist's name, new or changed.
    pub name: TextInput,
    /// Who a new playlist is for.
    pub visibility: Select,
    /// Bulk rename: what to find in the titles, and what to put there.
    pub find: TextInput,
    pub replace: TextInput,
    pub ignore_case: bool,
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
            visibility: Select::new(Some(2)),
            find: TextInput::new(),
            replace: TextInput::new(),
            ignore_case: false,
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

    /// Which channels are the user's is known (or no longer): their pages
    /// list all of their playlists, the others' the public ones.
    pub(super) fn mine_changed(&mut self) {
        self.playlists_changed(None);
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

    pub fn open_rename_playlist(&mut self, page_id: u64) {
        let Some(name) = self.playlist_page(page_id).map(|p| p.playlist.name.clone()) else {
            return;
        };
        self.playlist_ui.name.set_text(name);
        self.open_dialog(PlaylistDialog::Rename { page_id });
    }

    /// Give the playlist the name the dialog holds: in the language the
    /// name shown is in, its names in the others kept.
    pub fn rename_playlist(&mut self, page_id: u64) {
        let new = self.playlist_ui.name.text().trim().to_owned();
        let Some(p) = self.playlist_page(page_id) else {
            return;
        };
        let (id, text_id, current) = (
            p.playlist.id.clone(),
            p.playlist.name_text.clone(),
            p.playlist.name.clone(),
        );
        if new.is_empty() || self.playlist_ui.busy {
            return;
        }
        if new == current {
            self.playlist_ui.dialog = None;
            return;
        }
        self.playlist_ui.busy = true;
        let name = new.clone();
        self.run(
            move |api| {
                let names = match text_id.is_empty() {
                    true => Default::default(),
                    false => api.text_values(&text_id)?,
                };
                api.send(calls::rename(&id, calls::renamed(names, &current, &new)))
            },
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
        p.playlist.name = name;
        let channel = p.playlist.channel_id.clone();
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
        self.open_dialog(PlaylistDialog::BulkRename { page_id });
    }

    /// The titles of the playlist's videos that the dialog's find and
    /// replace would change.
    pub fn bulk_renames(&self, page_id: u64) -> Vec<Retitle> {
        let ui = &self.playlist_ui;
        let (find, with) = (ui.find.text(), ui.replace.text());
        let Some(page) = self.playlist_of(page_id) else {
            return Vec::new();
        };
        if find.is_empty() {
            return Vec::new();
        }
        let items = page.items.ready().map_or(&[][..], Vec::as_slice);
        items
            .iter()
            .filter(|item| !item.media.id.is_empty())
            .filter_map(|item| {
                let media = &item.media;
                let new = replace_all(&media.name, find, with, ui.ignore_case);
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
        page.queue = Some(Queue {
            channel,
            playlist: p.playlist.clone(),
            channel_name: p.channel_name.clone(),
            items: Loadable::Ready(items.clone()),
            at: Some(at),
            want: None,
        });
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
        page.queue = Some(Queue {
            channel_name: channel.clone(),
            playlist: Playlist {
                id: playlist.clone(),
                channel_id: channel.clone(),
                key: playlist,
                ..Playlist::default()
            },
            channel,
            items: Loadable::Loading,
            at: None,
            want: Some(position),
        });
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
        next.queue = p.queue.take().map(|queue| Queue {
            at: Some(at),
            want: None,
            ..queue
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
        // The same name is nothing to ask for.
        s.rename_playlist(id);
        assert_eq!(s.playlist_ui.dialog, None);

        s.open_rename_playlist(id);
        s.playlist_ui.name.set_text("Another");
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
}
