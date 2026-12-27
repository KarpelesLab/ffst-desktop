//! The signed-in user's own channels: the page that lists them, and what
//! the owner of a channel sees and does on its page (all of its media, its
//! settings).

use stipple::platform::dialog::{self, FileDialog};
use stipple::prelude::*;

use super::{ChannelPage, ChannelTab, Loadable, Page, PageKind, State, Videos};
use crate::api::{self, Api, Channel, InPlaylist, Media, Picture};

/// The "My channels" page. The channels themselves are [`State::mine`].
#[derive(Debug, Default)]
pub struct MinePage {
    /// The "New channel" dialog shows, and the name typed in it.
    pub creating: bool,
    pub name: TextInput,
    /// The channel the "Delete channel" dialog asks about, and its name as
    /// typed again to confirm.
    pub deleting: Option<Channel>,
    pub confirm: TextInput,
    /// The platform is being asked to make or delete a channel.
    pub busy: bool,
}

impl MinePage {
    /// Whether what was typed allows the deletion: the channel's very name,
    /// as the site asks for it.
    pub fn confirmed(&self) -> bool {
        self.deleting
            .as_ref()
            .is_some_and(|channel| self.confirm.text() == channel.name)
    }
}

/// What a channel page holds for the channel's owner.
#[derive(Debug)]
pub struct Owner {
    /// All of the channel's media, whoever can see them.
    pub all: Videos,
    pub filter: InPlaylist,
    /// The channel's name is being changed, to what this holds.
    pub renaming: bool,
    pub name: TextInput,
    pub saving: bool,
    /// The picture being sent to the platform.
    pub uploading: Option<Picture>,
    /// The media of the list the "Delete video" dialog asks about, and
    /// whether the platform is being asked to delete it.
    pub deleting: Option<Media>,
    pub removing: bool,
}

impl Owner {
    pub(super) fn new() -> Self {
        Owner {
            all: Videos::new(),
            filter: InPlaylist::Any,
            renaming: false,
            name: TextInput::new(),
            saving: false,
            uploading: None,
            deleting: None,
            removing: false,
        }
    }

    /// Forget the media listed, to list them again from the first page.
    pub(super) fn start_over(&mut self) {
        self.all.start_over();
    }
}

/// Whether `bytes` is a picture the site takes for `picture`: of a kind it
/// accepts, and of the one size it wants.
fn check_picture(bytes: &[u8], picture: Picture) -> api::Result<()> {
    let (width, height) = picture.size();
    let wanted = format!(
        "The {} must be a PNG, JPEG or WebP picture of exactly {width}×{height} pixels",
        picture.label()
    );
    if api::picture_type(bytes).is_none() {
        return Err(api::Error::new(format!("{wanted}.")));
    }
    let Ok(pixels) = Pixmap::decode(bytes) else {
        return Err(api::Error::new("That picture couldn't be read."));
    };
    let size = pixels.size();
    if (size.width, size.height) != (width, height) {
        return Err(api::Error::new(format!(
            "{wanted}: this one is {}×{}.",
            size.width, size.height
        )));
    }
    Ok(())
}

impl State {
    // ---- The list of one's channels ---------------------------------------

    pub fn open_mine(&mut self) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to see your channels.");
            return;
        }
        if matches!(self.top().kind, PageKind::Mine(_)) {
            return;
        }
        self.push(PageKind::Mine(MinePage::default()));
        self.refresh_mine();
    }

    /// Ask again which channels are the user's, what is known of them
    /// showing meanwhile.
    pub fn refresh_mine(&mut self) {
        if !self.signed_in() {
            return;
        }
        if self.mine.ready().is_none() {
            self.mine = Loadable::Loading;
        }
        let api = self.api.clone();
        self.run(Api::my_channels, move |s, result| {
            if s.api.same_session(&api) {
                s.mine_loaded(result);
            }
        });
    }

    pub(crate) fn mine_loaded(&mut self, result: api::Result<Vec<Channel>>) {
        match result {
            Ok(channels) => self.mine = Loadable::Ready(channels),
            // The list as it was still shows; say why it isn't newer.
            Err(e) if self.mine.ready().is_some() => self.toast(e.message, ToastKind::Error),
            Err(e) => self.mine = Loadable::Failed(e.message),
        }
        self.owners_known();
    }

    fn mine_page(&mut self, page_id: u64) -> Option<&mut MinePage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Mine(p)) => Some(p),
            _ => None,
        }
    }

    /// The name of the channel being made on the page showing, for its
    /// field.
    pub fn new_channel_name(&mut self) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Mine(p)) => &mut p.name,
            _ => &mut self.spare_input,
        }
    }

    /// The name typed to confirm a deletion on the page showing, for its
    /// field.
    pub fn delete_confirmation(&mut self) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Mine(p)) => &mut p.confirm,
            _ => &mut self.spare_input,
        }
    }

    /// Show the "New channel" dialog, or put it away.
    pub fn set_creating(&mut self, page_id: u64, creating: bool) {
        if let Some(p) = self.mine_page(page_id)
            && !p.busy
        {
            p.creating = creating;
            p.name.clear();
        }
    }

    /// Make the channel the "New channel" dialog names.
    pub fn create_channel(&mut self, page_id: u64) {
        let Some(p) = self.mine_page(page_id) else {
            return;
        };
        let name = p.name.text().trim().to_string();
        if name.is_empty() || p.busy {
            return;
        }
        p.busy = true;
        self.run(
            move |api| api.create_channel(&name),
            move |s, result| s.channel_created(page_id, result),
        );
    }

    pub(crate) fn channel_created(&mut self, page_id: u64, result: api::Result<Channel>) {
        if let Some(p) = self.mine_page(page_id) {
            p.busy = false;
            if result.is_ok() {
                p.creating = false;
                p.name.clear();
            }
        }
        match result {
            Ok(channel) => {
                self.toast(
                    format!("The channel “{}” was created.", channel.name),
                    ToastKind::Success,
                );
                // It shows at once; the list asked for again says the rest.
                if let Some(mine) = self.mine.ready_mut()
                    && !channel.id.is_empty()
                    && mine.iter().all(|c| c.id != channel.id)
                {
                    mine.push(channel);
                }
                self.refresh_mine();
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Ask whether to delete `channel`.
    pub fn ask_delete(&mut self, page_id: u64, channel: Channel) {
        if let Some(p) = self.mine_page(page_id)
            && !p.busy
        {
            p.deleting = Some(channel);
            p.confirm.clear();
        }
    }

    pub fn cancel_delete(&mut self, page_id: u64) {
        if let Some(p) = self.mine_page(page_id)
            && !p.busy
        {
            p.deleting = None;
            p.confirm.clear();
        }
    }

    /// Delete the channel the dialog asks about, once its name was typed.
    pub fn delete_channel(&mut self, page_id: u64) {
        let Some(p) = self.mine_page(page_id) else {
            return;
        };
        if p.busy || !p.confirmed() {
            return;
        }
        let Some(id) = p.deleting.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        p.busy = true;
        let channel_id = id.clone();
        self.run(
            move |api| api.delete_channel(&id),
            move |s, result| s.channel_deleted(page_id, &channel_id, result),
        );
    }

    pub(crate) fn channel_deleted(
        &mut self,
        page_id: u64,
        channel_id: &str,
        result: api::Result<()>,
    ) {
        let mut name = String::new();
        if let Some(p) = self.mine_page(page_id) {
            p.busy = false;
            if result.is_ok() {
                name = p.deleting.take().map(|c| c.name).unwrap_or_default();
                p.confirm.clear();
            }
        }
        match result {
            Ok(()) => {
                if let Some(mine) = self.mine.ready_mut() {
                    mine.retain(|c| c.id != channel_id);
                }
                // (It is known there by its key too.)
                let keys = self.pages.iter().filter_map(|page| match &page.kind {
                    PageKind::Channel(p) => p.channel.ready().filter(|c| c.id == channel_id),
                    _ => None,
                });
                let mut names: Vec<String> = keys.map(|c| c.key.clone()).collect();
                names.push(channel_id.to_owned());
                self.managed.retain(|name| !names.contains(name));
                // Its page has nothing left to show, nor have those of
                // what it held, and the lists open hold its videos no more.
                self.pages.retain(|page| match &page.kind {
                    PageKind::Channel(p) => p.channel.ready().is_none_or(|c| c.id != channel_id),
                    PageKind::Playlist(p) => p.playlist.channel_id != channel_id,
                    _ => true,
                });
                self.drop_media(|media| media.channel_id == channel_id);
                self.toast(
                    format!("The channel “{name}” was deleted."),
                    ToastKind::Success,
                );
                self.refresh_mine();
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Open one's channel where it is managed: on all of its media.
    pub fn manage_channel(&mut self, key: impl Into<String>) {
        self.open_channel_on(key, ChannelTab::All);
    }

    // ---- A channel, for its owner ------------------------------------------

    /// The channel page `page_id` with its channel's id, when the channel is
    /// the user's own.
    pub(super) fn owned(&mut self, page_id: u64) -> Option<(String, &mut ChannelPage)> {
        let id = match self.page_mut(page_id).map(|p| &p.kind) {
            Some(PageKind::Channel(p)) => p.channel.ready()?.id.clone(),
            _ => return None,
        };
        if !self.owns(&id) {
            return None;
        }
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => Some((id, p)),
            _ => None,
        }
    }

    /// The channel of page `page_id` was read: what the platform said of
    /// the user's right to change it counts from here on, as it does on
    /// the site ([`owns`](Self::owns)).
    pub(crate) fn channel_seen(&mut self, page_id: u64) {
        let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &p.kind) else {
            return;
        };
        let Some(channel) = p.channel.ready() else {
            return;
        };
        let (manage, names) = (channel.manage, [channel.id.clone(), channel.key.clone()]);
        for name in names.into_iter().filter(|name| !name.is_empty()) {
            match manage {
                true => self.managed.insert(name),
                false => self.managed.remove(&name),
            };
        }
    }

    /// A media was read. One the user may change is of a channel that is
    /// theirs to manage: the site shows its owner's tabs on that alone.
    pub(super) fn media_seen(&mut self, media: &Media) {
        if !media.manage || !self.signed_in() {
            return;
        }
        let key = media.channel.as_ref().map(|c| c.key.clone());
        for name in [Some(media.channel_id.clone()), key].into_iter().flatten() {
            if !name.is_empty() {
                self.managed.insert(name);
            }
        }
    }

    /// Run `f` on every copy of a media the open pages hold: the cards of
    /// their lists, the pages of the media themselves.
    pub(super) fn each_media(&mut self, mut f: impl FnMut(&mut Media)) {
        for page in &mut self.pages {
            match &mut page.kind {
                PageKind::Feed(p) => p.videos.items.iter_mut().for_each(&mut f),
                PageKind::Channel(p) => {
                    let lists = p.videos.items.iter_mut().chain(&mut p.owner.all.items);
                    lists.chain(&mut p.owner.deleting).for_each(&mut f);
                }
                PageKind::Media(p) => {
                    p.media.ready_mut().into_iter().for_each(&mut f);
                    let queue = p.queue.as_mut().and_then(|q| q.items.ready_mut());
                    for item in queue.into_iter().flatten() {
                        f(&mut item.media);
                    }
                }
                PageKind::Playlist(p) => {
                    for item in p.items.ready_mut().into_iter().flatten() {
                        f(&mut item.media);
                    }
                }
                PageKind::Manage(p) => f(&mut p.media),
                _ => {}
            }
        }
    }

    /// A media changed (its title, who sees it, its picture): every copy
    /// of it the open pages hold says what `fresh` says. One that is no
    /// longer everybody's to see leaves the lists of what is: the feeds,
    /// and its channel's public videos. All of its channel's videos, which
    /// its owner sees, keep it, and so do its own pages.
    pub(crate) fn tell_media(&mut self, fresh: &Media) {
        if fresh.id.is_empty() {
            return;
        }
        self.each_media(|media| {
            if media.id != fresh.id {
                return;
            }
            media.name = fresh.name.clone();
            media.description = fresh.description.clone();
            media.visibility = fresh.visibility.clone();
            media.status = fresh.status.clone();
            media.duration = fresh.duration;
            // (A list's picture stays where `fresh` was read without.)
            if fresh.thumbnail.is_some() {
                media.thumbnail = fresh.thumbnail.clone();
            }
            if fresh.poster.is_some() {
                media.poster = fresh.poster.clone();
            }
        });
        // (Read without who sees it, it says nothing of that.)
        if !fresh.visibility.is_empty() && fresh.visibility != "public" {
            for page in &mut self.pages {
                if let Some(videos) = page.videos_mut() {
                    take_out(videos, |media| media.id == fresh.id);
                }
            }
        }
    }

    /// The media `media_id` may no longer be for those the public lists
    /// were made for (its audience changed, and the platform lists by the
    /// viewer's content preferences): the lists that hold it are read
    /// again, for the platform to say.
    pub(crate) fn relist_media(&mut self, media_id: &str) {
        let mut holding = Vec::new();
        for page in &mut self.pages {
            let id = page.id;
            if let Some(videos) = page.videos_mut()
                && videos.items.iter().any(|media| media.id == media_id)
            {
                videos.start_over();
                holding.push(id);
            }
        }
        for id in holding {
            self.load_videos(id);
        }
    }

    /// Some media are no more (those `gone` says): the lists open hold
    /// them no longer, their own pages close, and the playlists that had
    /// them are read again.
    pub(crate) fn drop_media(&mut self, gone: impl Fn(&Media) -> bool) {
        self.pages.retain(|page| match &page.kind {
            PageKind::Media(p) => !p.media.ready().is_some_and(&gone),
            PageKind::Manage(p) => !gone(&p.media),
            _ => true,
        });
        let mut playlists = Vec::new();
        for page in &mut self.pages {
            let lists = match &mut page.kind {
                PageKind::Feed(p) => vec![&mut p.videos],
                PageKind::Channel(p) => vec![&mut p.videos, &mut p.owner.all],
                PageKind::Playlist(p) => {
                    let items = p.items.ready().into_iter().flatten();
                    if items.into_iter().any(|item| gone(&item.media)) {
                        playlists.push(page.id);
                    }
                    Vec::new()
                }
                _ => Vec::new(),
            };
            for list in lists {
                take_out(list, &gone);
            }
        }
        for id in playlists {
            self.load_playlist(id);
        }
    }

    /// A channel has a new name: every copy of it says so, on the pages
    /// open, on the cards of their lists, and where videos are added.
    fn tell_channel_name(&mut self, channel_id: &str, name: &str) {
        self.each_channel(channel_id, |c| c.name = name.to_owned());
        self.each_media(|media| {
            if let Some(channel) = &mut media.channel
                && channel.id == channel_id
            {
                channel.name = name.to_owned();
            }
        });
        for channel in self.mine.ready_mut().into_iter().flatten() {
            if channel.id == channel_id {
                channel.name = name.to_owned();
            }
        }
        for page in &mut self.pages {
            match &mut page.kind {
                PageKind::Playlist(p) if p.playlist.channel_id == channel_id => {
                    p.channel_name = name.to_owned();
                }
                PageKind::Following(p) => {
                    let listed = p.playlists.ready_mut().into_iter().flatten();
                    for entry in listed.filter(|f| f.playlist.channel_id == channel_id) {
                        entry.channel_name = name.to_owned();
                    }
                }
                PageKind::Media(p) => {
                    if let Some(queue) = &mut p.queue
                        && queue.playlist.channel_id == channel_id
                    {
                        queue.channel_name = name.to_owned();
                    }
                }
                _ => {}
            }
        }
        self.uploads.channel_renamed(channel_id, name);
    }

    /// Which channels are the user's is known (again): load what the
    /// channel pages open were waiting to show their owner.
    pub(super) fn owners_known(&mut self) {
        let ids: Vec<u64> = self.pages.iter().map(|p| p.id).collect();
        for id in ids {
            self.load_owner(id);
        }
        // The Upload page may have been waiting for a channel to add to.
        self.load_upload_playlists(false);
    }

    /// Load what the tab of a channel page shows its owner, if that is
    /// what it shows and it isn't loaded.
    pub(super) fn load_owner(&mut self, page_id: u64) {
        let Some((_, p)) = self.owned(page_id) else {
            return;
        };
        let all = &p.owner.all;
        if p.tab == ChannelTab::All && all.page == 0 && all.error.is_none() {
            self.load_all(page_id);
        }
    }

    /// Show a tab of a channel page, the owner's included.
    pub fn set_owner_tab(&mut self, page_id: u64, tab: ChannelTab) {
        self.set_channel_tab(page_id, tab);
        self.load_owner(page_id);
    }

    /// The list state of all the media of the channel showing, for the
    /// list widget.
    pub fn owner_list(&mut self) -> &mut ListState {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => &mut p.owner.all.list,
            _ => &mut self.spare_list,
        }
    }

    /// Load the next page of all of a channel's media, unless that's under
    /// way or there is none.
    pub fn load_all(&mut self, page_id: u64) {
        let Some((channel_id, p)) = self.owned(page_id) else {
            return;
        };
        let (filter, all) = (p.owner.filter, &mut p.owner.all);
        if all.loading || !all.has_more() {
            return;
        }
        all.loading = true;
        all.error = None;
        let (next, epoch) = (all.page + 1, all.epoch);
        self.run(
            move |api| api.all_media(&channel_id, filter, next),
            move |s, result| s.all_loaded(page_id, epoch, result),
        );
    }

    pub(crate) fn all_loaded(
        &mut self,
        page_id: u64,
        epoch: u64,
        result: api::Result<api::Page<Media>>,
    ) {
        let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &mut p.kind) else {
            return;
        };
        let all = &mut p.owner.all;
        if all.epoch != epoch {
            return;
        }
        all.loading = false;
        match result {
            Ok(page) => {
                all.page += 1;
                all.pages = if page.items.is_empty() {
                    all.page
                } else {
                    page.pages.max(all.page)
                };
                all.total = page.total;
                all.items.extend(page.items);
            }
            Err(e) => all.error = Some(e.message),
        }
    }

    /// List all of a channel's media again, by whether a playlist holds
    /// them.
    pub fn set_playlist_filter(&mut self, page_id: u64, filter: InPlaylist) {
        let Some((_, p)) = self.owned(page_id) else {
            return;
        };
        if p.owner.filter == filter {
            return;
        }
        p.owner.filter = filter;
        p.owner.start_over();
        self.load_all(page_id);
    }

    /// The channel's new name on the page showing, for its field.
    pub fn channel_name_field(&mut self) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Channel(p)) => &mut p.owner.name,
            _ => &mut self.spare_input,
        }
    }

    /// Start changing a channel's name, from the one it has; or give up.
    pub fn set_renaming(&mut self, page_id: u64, renaming: bool) {
        let Some((_, p)) = self.owned(page_id) else {
            return;
        };
        if p.owner.saving {
            return;
        }
        let name = p.channel.ready().map(|c| c.name.clone());
        p.owner.name.set_text(name.unwrap_or_default());
        p.owner.renaming = renaming;
    }

    /// Give the channel the name typed.
    pub fn save_rename(&mut self, page_id: u64) {
        let Some((channel_id, p)) = self.owned(page_id) else {
            return;
        };
        if p.owner.saving || !p.owner.renaming {
            return;
        }
        let name = p.owner.name.text().trim().to_string();
        if name.is_empty() {
            self.toast("A channel's name can't be empty.", ToastKind::Error);
            return;
        }
        // Nothing to change.
        if p.channel.ready().is_some_and(|c| c.name == name) {
            p.owner.renaming = false;
            return;
        }
        p.owner.saving = true;
        let (id, new) = (channel_id.clone(), name.clone());
        self.run(
            move |api| api.rename_channel(&id, &new),
            move |s, result| s.channel_renamed(page_id, &channel_id, name, result),
        );
    }

    pub(crate) fn channel_renamed(
        &mut self,
        page_id: u64,
        channel_id: &str,
        name: String,
        result: api::Result<()>,
    ) {
        if let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &mut p.kind) {
            p.owner.saving = false;
            if result.is_ok() {
                p.owner.renaming = false;
            }
        }
        match result {
            Ok(()) => {
                self.tell_channel_name(channel_id, &name);
                self.toast("The channel was renamed.", ToastKind::Success);
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    /// Let the user choose a picture file and make it the channel's icon or
    /// banner.
    pub fn pick_picture(&mut self, page_id: u64, picture: Picture) {
        // (Without the app, as in the tests, nothing could send it: no
        // file is asked for either.)
        if self.handle.is_none() {
            return;
        }
        match self.owned(page_id) {
            Some((_, p)) if p.owner.uploading.is_none() => {}
            _ => return,
        }
        let title = format!("Choose the channel's {}", picture.label());
        let Some(path) = dialog::open_file(&FileDialog::new().title(title).accept("image/*"))
        else {
            return;
        };
        let Some((channel_id, p)) = self.owned(page_id) else {
            return;
        };
        p.owner.uploading = Some(picture);
        self.run(
            move |api| {
                let bytes = std::fs::read(&path)
                    .map_err(|e| api::Error::new(format!("The file couldn't be read: {e}")))?;
                check_picture(&bytes, picture)?;
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                api.set_channel_picture(&channel_id, picture, &name, bytes)
            },
            move |s, result| s.picture_set(page_id, picture, result),
        );
    }

    pub(crate) fn picture_set(&mut self, page_id: u64, picture: Picture, result: api::Result<()>) {
        if let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &mut p.kind) {
            p.owner.uploading = None;
        }
        match result {
            Ok(()) => {
                self.toast(
                    format!("The channel's {} was updated.", picture.label()),
                    ToastKind::Success,
                );
                // The channel says where its new picture is.
                if self.page_mut(page_id).is_some_and(is_channel) {
                    self.load_channel(page_id);
                }
                self.refresh_mine();
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }
}

/// Take the media `gone` says out of a list, and out of its count.
fn take_out(list: &mut Videos, gone: impl Fn(&Media) -> bool) {
    let before = list.items.len();
    list.items.retain(|media| !gone(media));
    let dropped = (before - list.items.len()) as u64;
    list.total = list.total.saturating_sub(dropped);
}

fn is_channel(page: &mut Page) -> bool {
    matches!(page.kind, PageKind::Channel(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Account;
    use crate::auth::Kept;
    use crate::images::Images;

    fn channel(n: u32) -> Channel {
        Channel {
            id: format!("chan-{n}"),
            key: format!("key{n}"),
            name: format!("Channel {n}"),
            ..Channel::default()
        }
    }

    /// Signed in, with two channels of one's own.
    fn state() -> State {
        let mut s = State::new(Images::new(0));
        s.account = Account::SignedIn {
            user: None,
            kept: Kept::Stored,
        };
        s.mine = Loadable::Ready(vec![channel(1), channel(2)]);
        s
    }

    fn media(key: &str) -> Media {
        Media {
            id: format!("chmed-{key}"),
            channel_id: "chan-1".into(),
            key: key.into(),
            ..Media::default()
        }
    }

    fn page(items: &[&str], pages: u32) -> api::Result<api::Page<Media>> {
        Ok(api::Page {
            items: items.iter().map(|k| media(k)).collect(),
            pages,
            total: 3,
        })
    }

    fn mine(s: &State) -> &MinePage {
        match &s.top().kind {
            PageKind::Mine(p) => p,
            other => panic!("not the channels: {other:?}"),
        }
    }

    fn owner(s: &State) -> &Owner {
        match &s.top().kind {
            PageKind::Channel(p) => &p.owner,
            other => panic!("not a channel: {other:?}"),
        }
    }

    /// A channel's page, the channel known.
    fn open(s: &mut State, channel: Channel, tab: ChannelTab) -> u64 {
        s.open_channel_on(channel.key.clone(), tab);
        let id = s.top().id;
        if let Some(PageKind::Channel(p)) = s.page_mut(id).map(|p| &mut p.kind) {
            p.channel = Loadable::Ready(channel);
        }
        id
    }

    #[test]
    fn ones_channels_need_an_account() {
        let mut s = State::new(Images::new(0));
        s.open_mine();
        assert_eq!(s.pages.len(), 1);
        let mut s = state();
        s.open_mine();
        s.open_mine();
        assert_eq!(s.pages.len(), 2);
        assert_eq!(s.title(), "My channels - FF.ST");
        // Signing out closes it.
        s.sign_out();
        assert_eq!(s.pages.len(), 1);
    }

    #[test]
    fn a_channel_made_shows_at_once() {
        let mut s = state();
        s.open_mine();
        let id = s.top().id;
        s.set_creating(id, true);
        // No name, no channel.
        s.new_channel_name().set_text("   ");
        s.create_channel(id);
        assert!(!mine(&s).busy);
        s.new_channel_name().set_text(" Third ");
        s.create_channel(id);
        assert!(mine(&s).busy && mine(&s).creating);

        // Refused: the dialog stays, with what was typed.
        s.channel_created(id, Err(api::Error::new("No.")));
        assert!(mine(&s).creating && !mine(&s).busy);
        assert_eq!(mine(&s).name.text(), " Third ");

        let made = Channel {
            name: "Third".into(),
            ..channel(3)
        };
        s.channel_created(id, Ok(made));
        assert!(!mine(&s).creating && mine(&s).name.is_empty());
        assert!(s.owns("chan-3") && s.owns("key3"));
    }

    #[test]
    fn a_channel_is_deleted_only_once_its_name_was_typed() {
        let mut s = state();
        let channel_page = open(&mut s, channel(2), ChannelTab::Videos);
        s.open_mine();
        let id = s.top().id;
        s.ask_delete(id, channel(2));
        s.delete_confirmation().set_text("channel 2");
        s.delete_channel(id);
        assert!(!mine(&s).busy);
        s.delete_confirmation().set_text("Channel 2");
        s.delete_channel(id);
        assert!(mine(&s).busy);

        s.channel_deleted(id, "chan-2", Err(api::Error::new("No.")));
        assert!(mine(&s).deleting.is_some() && s.owns("chan-2"));

        s.channel_deleted(id, "chan-2", Ok(()));
        assert!(mine(&s).deleting.is_none() && mine(&s).confirm.is_empty());
        assert!(!s.owns("chan-2") && s.owns("chan-1"));
        // Its page went with it.
        assert!(s.pages.iter().all(|p| p.id != channel_page));
    }

    #[test]
    fn all_of_a_channels_media_load_for_its_owner_only() {
        let mut s = state();
        // Somebody else's channel: nothing of the owner's is asked for.
        let theirs = open(&mut s, channel(9), ChannelTab::Videos);
        s.set_owner_tab(theirs, ChannelTab::All);
        assert!(!owner(&s).all.loading);

        let id = open(&mut s, channel(1), ChannelTab::Videos);
        s.set_owner_tab(id, ChannelTab::All);
        assert!(owner(&s).all.loading);
        s.all_loaded(id, 0, page(&["a", "b"], 2));
        assert_eq!(owner(&s).all.items.len(), 2);
        assert!(owner(&s).all.has_more());
        s.load_all(id);
        s.all_loaded(id, 0, page(&["c"], 2));
        assert_eq!(owner(&s).all.items.len(), 3);
        assert!(!owner(&s).all.has_more());

        // Another filter starts the list over, and the answer to the
        // request before it is dropped.
        s.set_playlist_filter(id, InPlaylist::No);
        assert!(owner(&s).all.items.is_empty() && owner(&s).all.loading);
        s.all_loaded(id, 0, page(&["a"], 1));
        assert!(owner(&s).all.items.is_empty());
        s.all_loaded(id, 1, page(&["c"], 1));
        assert_eq!(owner(&s).all.items.len(), 1);
    }

    /// Opened to be managed before it is known whose it is: its media load
    /// once that is.
    #[test]
    fn the_owners_list_waits_for_whose_the_channel_is() {
        let mut s = state();
        s.mine = Loadable::Loading;
        let id = open(&mut s, channel(1), ChannelTab::All);
        s.load_owner(id);
        assert!(!owner(&s).all.loading);
        s.mine_loaded(Ok(vec![channel(1)]));
        assert!(owner(&s).all.loading);
    }

    #[test]
    fn renaming_reaches_every_copy_of_the_channel() {
        let mut s = state();
        let id = open(&mut s, channel(1), ChannelTab::Settings);
        s.set_renaming(id, true);
        assert_eq!(owner(&s).name.text(), "Channel 1");
        // The same name: nothing to ask.
        s.save_rename(id);
        assert!(!owner(&s).renaming && !owner(&s).saving);

        s.set_renaming(id, true);
        s.channel_name_field().set_text("  ");
        s.save_rename(id);
        assert!(owner(&s).renaming && !owner(&s).saving);

        s.channel_name_field().set_text(" Renamed ");
        s.save_rename(id);
        assert!(owner(&s).saving);
        s.channel_renamed(id, "chan-1", "Renamed".into(), Err(api::Error::new("No.")));
        assert!(owner(&s).renaming && !owner(&s).saving);
        s.channel_renamed(id, "chan-1", "Renamed".into(), Ok(()));
        assert!(!owner(&s).renaming);
        assert_eq!(s.title(), "Renamed - FF.ST");
        assert_eq!(s.mine.ready().unwrap()[0].name, "Renamed");
    }

    #[test]
    fn a_channels_picture_must_be_of_the_size_the_site_takes() {
        let png = |width, height| Pixmap::new(PhysicalSize::new(width, height)).encode_png();
        assert_eq!(check_picture(&png(512, 512), Picture::Icon), Ok(()));
        let small = check_picture(&png(64, 64), Picture::Icon).unwrap_err();
        assert!(small.message.contains("512×512") && small.message.contains("64×64"));
        assert!(check_picture(&png(512, 512), Picture::Banner).is_err());
        assert!(check_picture(b"GIF89a", Picture::Icon).is_err());
    }

    // ---- Whose a channel is, and the copies that follow a change -----------

    /// The platform's word makes a channel one's own, listed or not, for
    /// as long as it says so and whoever it said it to is signed in.
    #[test]
    fn a_channel_is_ones_own_where_the_platform_says_so() {
        let mut s = state();
        let theirs = Channel {
            manage: true,
            ..channel(9)
        };
        let id = open(&mut s, theirs, ChannelTab::All);
        assert!(!s.owns("chan-9"));
        s.channel_seen(id);
        assert!(s.owns("chan-9") && s.owns("key9") && !s.owns("chan-8"));
        // Its owner's list loads as for one listed.
        s.load_owner(id);
        assert!(owner(&s).all.loading);

        // A media the user may change says the same of its channel.
        let mut theirs = media("x");
        theirs.channel_id = "chan-8".into();
        s.media_seen(&theirs);
        assert!(!s.owns("chan-8"));
        theirs.manage = true;
        s.media_seen(&theirs);
        assert!(s.owns("chan-8"));

        // Read again without the right, it is theirs no more.
        if let Some(PageKind::Channel(p)) = s.page_mut(id).map(|p| &mut p.kind) {
            p.channel = Loadable::Ready(channel(9));
        }
        s.channel_seen(id);
        assert!(!s.owns("chan-9") && !s.owns("key9"));
        // Nor is anything, once signed out.
        s.sign_out();
        assert!(!s.owns("chan-8"));
    }

    /// The pages open on what a channel holds: the home feed with two of
    /// its videos and one of another's, the page of one, a playlist of
    /// its own.
    fn with_copies() -> State {
        let mut s = state();
        let of = |key: &str, n: u32| Media {
            channel_id: format!("chan-{n}"),
            name: format!("Video {key}"),
            channel: Some(channel(n)),
            ..media(key)
        };
        let home = s.pages[0].id;
        let listed = api::Page {
            items: vec![of("a", 1), of("b", 2), of("c", 1)],
            pages: 1,
            total: 3,
        };
        s.videos_loaded(home, 0, Ok(listed));
        s.open_media(of("a", 1));
        let playlist = api::Playlist {
            id: "chpls-1".into(),
            channel_id: "chan-1".into(),
            ..api::Playlist::default()
        };
        s.open_playlist(playlist, "Channel 1".into());
        let page = s.top().id;
        let item = api::PlaylistItem {
            id: "chpli-1".into(),
            index: 1,
            media: of("a", 1),
        };
        s.playlist_items_loaded(page, 1, Ok(vec![item]));
        s
    }

    fn home(s: &State) -> &Videos {
        match &s.pages[0].kind {
            PageKind::Feed(p) => &p.videos,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_channels_new_name_reaches_its_cards_and_its_playlists() {
        let mut s = with_copies();
        s.uploads.extra.push(channel(1));
        let id = open(&mut s, channel(1), ChannelTab::Settings);
        s.channel_renamed(id, "chan-1", "Renamed".into(), Ok(()));
        let names: Vec<&str> = home(&s)
            .items
            .iter()
            .map(|m| m.channel.as_ref().unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["Renamed", "Channel 2", "Renamed"]);
        let PageKind::Media(page) = &s.pages[1].kind else {
            unreachable!()
        };
        let on_media = page.media.ready().unwrap().channel.as_ref().unwrap();
        assert_eq!(on_media.name, "Renamed");
        let PageKind::Playlist(page) = &s.pages[2].kind else {
            unreachable!()
        };
        assert_eq!(page.channel_name, "Renamed");
        let item = &page.items.ready().unwrap()[0];
        assert_eq!(item.media.channel.as_ref().unwrap().name, "Renamed");
        assert_eq!(s.uploads.extra[0].name, "Renamed");
    }

    #[test]
    fn a_video_changed_says_so_on_every_card_of_it() {
        let mut s = with_copies();
        let fresh = Media {
            name: "A new title".into(),
            visibility: "public".into(),
            status: "valid".into(),
            thumbnail: Some("https://sample/new".into()),
            // (Read without what the cards count.)
            likes: 0,
            ..media("a")
        };
        if let PageKind::Feed(p) = &mut s.pages[0].kind {
            p.videos.items[0].likes = 7;
            p.videos.items[0].thumbnail = Some("https://sample/old".into());
        }
        s.tell_media(&fresh);
        let card = &home(&s).items[0];
        assert_eq!((card.name.as_str(), card.likes), ("A new title", 7));
        assert_eq!(card.visibility, "public");
        assert_eq!(card.thumbnail.as_deref(), Some("https://sample/new"));
        assert_eq!(home(&s).items[2].name, "Video c");
        let PageKind::Playlist(page) = &s.pages[2].kind else {
            unreachable!()
        };
        assert_eq!(page.items.ready().unwrap()[0].media.name, "A new title");
        // One read without a picture keeps the card's.
        s.tell_media(&Media {
            thumbnail: None,
            ..fresh
        });
        assert!(home(&s).items[0].thumbnail.is_some());
    }

    #[test]
    fn a_video_no_longer_public_leaves_the_public_lists() {
        let keys = |videos: &Videos| -> Vec<String> {
            videos.items.iter().map(|m| m.key.clone()).collect()
        };
        for visibility in ["unlisted", "private"] {
            let mut s = with_copies();
            // Its channel's page too, as its owner sees it.
            let id = open(&mut s, channel(1), ChannelTab::All);
            s.videos_loaded(id, 0, page(&["a", "c"], 1));
            s.all_loaded(id, 0, page(&["a", "c", "d"], 1));
            let total = owner(&s).all.total;
            let fresh = Media {
                visibility: visibility.into(),
                ..media("a")
            };
            s.tell_media(&fresh);
            assert_eq!(keys(home(&s)), ["b", "c"]);
            assert_eq!(home(&s).total, 2);
            let PageKind::Channel(channel) = &s.top().kind else {
                unreachable!()
            };
            assert_eq!(keys(&channel.videos), ["c"]);
            // All of the channel's videos keep it, saying what it is now;
            // so do its own page and the playlist it is in.
            assert_eq!(keys(&owner(&s).all), ["a", "c", "d"]);
            assert_eq!(owner(&s).all.total, total);
            assert_eq!(owner(&s).all.items[0].visibility, visibility);
            assert!(matches!(&s.pages[1].kind, PageKind::Media(p) if p.key == "a"));
            let PageKind::Playlist(playlist) = &s.pages[2].kind else {
                unreachable!()
            };
            assert_eq!(playlist.items.ready().unwrap().len(), 1);
        }

        // One read without who sees it changes nothing of where it is.
        let mut s = with_copies();
        s.tell_media(&media("a"));
        assert_eq!(home(&s).items.len(), 3);
    }

    #[test]
    fn a_video_for_another_audience_has_its_lists_read_again() {
        let mut s = with_copies();
        let id = open(&mut s, channel(2), ChannelTab::Videos);
        s.videos_loaded(id, 0, page(&["b"], 1));
        let asked = s.asked.get();
        s.relist_media(&media("a").id);
        // The home feed held it: it starts over. The other channel's
        // videos didn't.
        assert!(home(&s).items.is_empty() && home(&s).loading);
        let PageKind::Channel(channel) = &s.top().kind else {
            unreachable!()
        };
        assert_eq!(channel.videos.items.len(), 1);
        assert_eq!(s.asked.get(), asked + 1);
    }

    #[test]
    fn a_channel_deleted_takes_its_videos_off_the_lists_and_closes_their_pages() {
        let mut s = with_copies();
        s.open_mine();
        let id = s.top().id;
        s.ask_delete(id, channel(1));
        s.delete_confirmation().set_text("Channel 1");
        s.delete_channel(id);
        s.channel_deleted(id, "chan-1", Ok(()));
        let keys: Vec<&str> = home(&s).items.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["b"]);
        assert_eq!(home(&s).total, 1);
        // The video's page and the playlist's went; the list of one's
        // channels stays.
        assert_eq!(s.pages.len(), 2);
        assert!(matches!(s.top().kind, PageKind::Mine(_)));
    }
}
