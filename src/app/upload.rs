//! Adding videos to the user's channels: a queue of files being sent, a few
//! at a time, and an address the platform is fetching.
//!
//! Both belong to the app rather than to the page that shows them: they go
//! on while the user looks at something else.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use stipple::prelude::*;

use super::{PageKind, State};
use crate::api::{self, Api, Channel, FromUrl, Job, Uploaded};
use crate::titles;

/// How many files are sent at a time, as on the site.
pub const AT_ONCE: usize = 3;
/// How long between two looks at a job fetching an address, as on the
/// site.
const POLL_EVERY: Duration = Duration::from_secs(10);

/// Where a file of the queue stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    /// Waiting: to be told to go, or for one of the files being sent to
    /// finish.
    Queued,
    Uploading,
    Done,
    /// With what went wrong.
    Failed(String),
    Cancelled,
}

/// A file of the queue.
#[derive(Debug)]
pub struct Item {
    /// Unique for the run: what its worker's news are addressed to.
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    /// Bytes.
    pub size: u64,
    /// The channel it goes to: the one chosen when it was added.
    pub channel: Channel,
    pub state: FileState,
    /// Bytes arrived so far.
    pub sent: u64,
    /// Told to go: sent as soon as there is room.
    pub started: bool,
    /// Cancelled while a part of it was on its way: it stops after that
    /// part.
    pub stopping: bool,
    /// What the platform made of it.
    pub media: Option<Uploaded>,
    /// Which try this is: a try's news are not for the next one.
    attempt: u64,
    cancel: Arc<AtomicBool>,
}

impl Item {
    /// From 0 to 1.
    pub fn progress(&self) -> f64 {
        match (&self.state, self.size) {
            (FileState::Done, _) => 1.0,
            (_, 0) => 0.0,
            (_, size) => (self.sent as f64 / size as f64).min(1.0),
        }
    }

    /// Whether another try can be asked for.
    pub fn can_retry(&self) -> bool {
        matches!(self.state, FileState::Failed(_) | FileState::Cancelled)
    }

    /// Whether there is something to cancel.
    pub fn can_cancel(&self) -> bool {
        match self.state {
            FileState::Queued => self.started,
            FileState::Uploading => !self.stopping,
            _ => false,
        }
    }
}

/// What sends a file: the platform, or a stand-in for it in the tests.
pub trait Uploader: Send + Sync {
    /// Send the file at `path` to the channel `channel_id`, saying how many
    /// bytes have arrived as it goes, and stopping early once `cancel` is
    /// set.
    fn upload(
        &self,
        api: &Api,
        channel_id: &str,
        path: &Path,
        cancel: &AtomicBool,
        sent: Box<dyn Fn(u64) + Send + Sync>,
    ) -> api::Result<Uploaded>;
}

struct Platform;

impl Uploader for Platform {
    fn upload(
        &self,
        api: &Api,
        channel_id: &str,
        path: &Path,
        cancel: &AtomicBool,
        sent: Box<dyn Fn(u64) + Send + Sync>,
    ) -> api::Result<Uploaded> {
        api.upload_media(channel_id, path, cancel, sent)
    }
}

/// How far the platform is with an address it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlStage {
    /// Asking the platform to fetch it.
    Starting,
    Waiting,
    Fetching,
    Processing,
    /// Added: its key, to open its page, once that is known.
    Done(Option<String>),
    Failed(String),
}

/// An address given to the platform to fetch.
#[derive(Debug, Clone)]
pub struct UrlJob {
    /// The channel the video goes to.
    pub channel: Channel,
    pub stage: UrlStage,
}

impl UrlJob {
    /// Still under way.
    pub fn busy(&self) -> bool {
        !matches!(self.stage, UrlStage::Done(_) | UrlStage::Failed(_))
    }

    /// Where it stands, in words.
    pub fn status(&self) -> String {
        match &self.stage {
            UrlStage::Starting | UrlStage::Waiting => "The download is starting…".into(),
            UrlStage::Fetching => "The download is under way…".into(),
            UrlStage::Processing => "Downloaded; the video is being processed…".into(),
            UrlStage::Done(_) => format!("Added to {}.", self.channel.name),
            UrlStage::Failed(error) => error.clone(),
        }
    }
}

/// What the Upload page shows and does.
pub struct Uploads {
    /// The files, in the order they were added.
    pub items: Vec<Item>,
    /// Which of the user's channels new videos go to.
    pub channel: Select,
    /// The system's file dialog is open.
    pub picking: bool,
    /// Files are being dragged over the page.
    pub hover: bool,
    /// The address to add a video from, and what to call it.
    pub link: TextInput,
    pub name: TextInput,
    pub description: TextInput,
    /// The name the app last made up from the address: one the user typed
    /// instead is theirs to keep.
    guessed: String,
    /// The address being fetched, or the last one that was.
    pub job: Option<UrlJob>,
    /// Counts the addresses given: news of an earlier one are dropped, and
    /// the thread following it stops.
    run: Arc<AtomicU64>,
    uploader: Arc<dyn Uploader>,
    next_id: u64,
}

impl std::fmt::Debug for Uploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Uploads")
            .field("items", &self.items)
            .field("job", &self.job)
            .finish_non_exhaustive()
    }
}

impl Default for Uploads {
    fn default() -> Self {
        Uploads {
            items: Vec::new(),
            channel: Select::new(Some(0)),
            picking: false,
            hover: false,
            link: TextInput::new(),
            name: TextInput::new(),
            description: TextInput::new(),
            guessed: String::new(),
            job: None,
            run: Arc::default(),
            uploader: Arc::new(Platform),
            next_id: 1,
        }
    }
}

impl Uploads {
    /// Send files with `uploader` instead of to the platform.
    #[cfg(test)]
    pub fn with_uploader(uploader: Arc<dyn Uploader>) -> Self {
        Uploads {
            uploader,
            ..Uploads::default()
        }
    }

    /// The files that a press on "Upload" would send: those never tried,
    /// and those that didn't make it.
    pub fn pending(&self) -> usize {
        let waiting = |i: &&Item| i.state == FileState::Queued && !i.started;
        self.items
            .iter()
            .filter(|i| waiting(i) || i.can_retry())
            .count()
    }

    /// Some file is being sent, or about to be.
    pub fn uploading(&self) -> bool {
        self.items.iter().any(|i| match i.state {
            FileState::Uploading => true,
            FileState::Queued => i.started,
            _ => false,
        })
    }

    pub fn has_failures(&self) -> bool {
        self.items
            .iter()
            .any(|i| matches!(i.state, FileState::Failed(_)))
    }

    pub fn has_finished(&self) -> bool {
        self.items.iter().any(|i| i.state == FileState::Done)
    }

    fn item_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// Stop everything and forget it: whoever it was for is gone.
    pub(super) fn forget(&mut self) {
        for item in &self.items {
            item.cancel.store(true, Ordering::Relaxed);
        }
        self.items.clear();
        self.run.fetch_add(1, Ordering::Relaxed);
        self.job = None;
        self.channel = Select::new(Some(0));
    }
}

impl State {
    /// Open the page to add videos from.
    pub fn open_upload(&mut self) {
        if !self.signed_in() {
            self.ask_to_sign_in("Sign in to upload videos.");
            return;
        }
        if !matches!(self.top().kind, PageKind::Upload) {
            self.push(PageKind::Upload);
        }
    }

    /// The channel new videos go to: the one chosen among the user's own,
    /// which is the first of them until another is.
    pub fn upload_channel(&self) -> Option<&Channel> {
        let mine = self.mine.ready()?;
        mine.get(self.uploads.channel.selected().unwrap_or(0))
    }

    // ---- Files ----------------------------------------------------------

    /// Let the user choose a file in the system's dialog, and queue it.
    pub fn choose_upload_file(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        if self.uploads.picking {
            return;
        }
        let ask = || {
            let dialog = stipple::platform::dialog::FileDialog::new().title("Choose a video");
            stipple::platform::dialog::open_file(&dialog)
        };
        if cfg!(target_os = "linux") {
            // The dialog is another program's window here, and asking for
            // it waits for its answer: on a thread, the window stays alive
            // meanwhile.
            self.uploads.picking = true;
            std::thread::spawn(move || {
                let chosen = ask();
                handle.update(move |s| {
                    s.uploads.picking = false;
                    s.add_upload_files(chosen.into_iter().collect());
                });
            });
        } else {
            // The other systems' dialogs belong to the thread of the
            // window, which they hold until they close.
            let chosen = ask();
            self.add_upload_files(chosen.into_iter().collect());
        }
    }

    /// Queue files (chosen or dropped) for the channel chosen. Nothing is
    /// read but each one's size.
    pub fn add_upload_files(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut files = Vec::new();
        let mut refused = None;
        for path in paths {
            match std::fs::metadata(&path) {
                Ok(about) if about.is_file() => files.push((path, about.len())),
                Ok(_) => refused = Some("Folders can't be uploaded, only files.".to_owned()),
                Err(e) => refused = Some(format!("{} couldn't be read: {e}", path.display())),
            }
        }
        if let Some(refused) = refused {
            self.toast(refused, ToastKind::Error);
        }
        self.queue_uploads(files);
    }

    /// Queue files, each with its size, for the channel chosen.
    pub(crate) fn queue_uploads(&mut self, mut files: Vec<(PathBuf, u64)>) {
        if files.is_empty() {
            return;
        }
        let Some(channel) = self.upload_channel().cloned() else {
            self.toast("Choose a channel to upload to first.", ToastKind::Info);
            return;
        };
        let name = |path: &Path| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        };
        // By name, whatever order the system handed them in.
        files.sort_by_cached_key(|(path, _)| name(path).to_uppercase());
        for (path, size) in files {
            // The same file twice is once too many, unless it already went.
            let queued = |i: &Item| i.path == path && i.channel.id == channel.id;
            if self
                .uploads
                .items
                .iter()
                .any(|i| queued(i) && i.state != FileState::Done)
            {
                continue;
            }
            let id = self.uploads.next_id;
            self.uploads.next_id += 1;
            self.uploads.items.push(Item {
                id,
                name: name(&path),
                path,
                size,
                channel: channel.clone(),
                state: FileState::Queued,
                sent: 0,
                started: false,
                stopping: false,
                media: None,
                attempt: 0,
                cancel: Arc::default(),
            });
        }
    }

    /// Send every file that is waiting, and again those that didn't make
    /// it.
    pub fn start_uploads(&mut self) {
        for item in &mut self.uploads.items {
            if item.state == FileState::Queued || item.can_retry() {
                item.state = FileState::Queued;
                item.started = true;
            }
        }
        self.pump_uploads();
    }

    /// Try a file again.
    pub fn retry_upload(&mut self, id: u64) {
        if let Some(item) = self.uploads.item_mut(id)
            && item.can_retry()
        {
            item.state = FileState::Queued;
            item.started = true;
            self.pump_uploads();
        }
    }

    /// Stop sending a file, or keep it from being sent.
    pub fn cancel_upload(&mut self, id: u64) {
        let Some(item) = self.uploads.item_mut(id) else {
            return;
        };
        match item.state {
            FileState::Queued if item.started => item.state = FileState::Cancelled,
            // Its worker says when it has stopped: the part on its way
            // still arrives.
            FileState::Uploading => {
                item.cancel.store(true, Ordering::Relaxed);
                item.stopping = true;
            }
            _ => {}
        }
        self.pump_uploads();
    }

    pub fn cancel_uploads(&mut self) {
        let ids: Vec<u64> = self.uploads.items.iter().map(|i| i.id).collect();
        for id in ids {
            self.cancel_upload(id);
        }
    }

    /// Take a file off the queue. One on its way stays: it is cancelled
    /// first.
    pub fn remove_upload(&mut self, id: u64) {
        self.uploads
            .items
            .retain(|i| i.id != id || i.state == FileState::Uploading);
    }

    /// Take the files that arrived off the queue.
    pub fn clear_uploaded(&mut self) {
        self.uploads.items.retain(|i| i.state != FileState::Done);
    }

    /// Start as many of the waiting files as there is room for.
    fn pump_uploads(&mut self) {
        loop {
            let items = &mut self.uploads.items;
            let active = items
                .iter()
                .filter(|i| i.state == FileState::Uploading)
                .count();
            let next = items
                .iter_mut()
                .find(|i| i.state == FileState::Queued && i.started);
            let Some(item) = next.filter(|_| active < AT_ONCE) else {
                return;
            };
            item.state = FileState::Uploading;
            item.sent = 0;
            item.stopping = false;
            item.media = None;
            item.attempt += 1;
            item.cancel = Arc::default();
            // Without the app (the tests of the queue alone) nothing is
            // sent: the news are given by hand.
            let Some(handle) = self.handle.clone() else {
                continue;
            };
            let (id, attempt) = (item.id, item.attempt);
            let (path, channel) = (item.path.clone(), item.channel.id.clone());
            let cancel = item.cancel.clone();
            let (api, uploader) = (self.api.clone(), self.uploads.uploader.clone());
            std::thread::spawn(move || {
                let news = handle.clone();
                let sent = Box::new(move |sent| {
                    news.update(move |s| s.upload_progress(id, attempt, sent));
                });
                let result = uploader.upload(&api, &channel, &path, &cancel, sent);
                handle.update(move |s| s.upload_finished(id, attempt, result));
            });
        }
    }

    /// A worker says how much of its file has arrived.
    pub(crate) fn upload_progress(&mut self, id: u64, attempt: u64, sent: u64) {
        if let Some(item) = self.uploads.item_mut(id)
            && item.attempt == attempt
            && item.state == FileState::Uploading
        {
            item.sent = sent.min(item.size);
        }
    }

    /// A worker is done with its file, one way or the other.
    pub(crate) fn upload_finished(&mut self, id: u64, attempt: u64, result: api::Result<Uploaded>) {
        let Some(item) = self.uploads.item_mut(id) else {
            return;
        };
        if item.attempt != attempt || item.state != FileState::Uploading {
            return;
        }
        let cancelled = item.cancel.load(Ordering::Relaxed);
        item.stopping = false;
        match result {
            // Also when it was cancelled too late: the video is there.
            Ok(media) => {
                item.state = FileState::Done;
                item.sent = item.size;
                item.media = Some(media);
                // Wherever the user went meanwhile.
                if !matches!(self.top().kind, PageKind::Upload) {
                    let name = self.uploads.item_mut(id).map(|i| i.name.clone());
                    let message = format!("{} is uploaded.", name.unwrap_or_default());
                    let toast = self.toasts.push(message, ToastKind::Success);
                    self.toasts
                        .action(toast, "Open", move |s: &mut State| s.open_uploaded(id));
                    if let Some(handle) = &self.handle {
                        let life = Duration::from_secs(8);
                        self.toasts
                            .dismiss_after(toast, life, handle, |s: &mut State| &mut s.toasts);
                    }
                }
            }
            Err(_) if cancelled => item.state = FileState::Cancelled,
            Err(e) => item.state = FileState::Failed(e.message),
        }
        self.pump_uploads();
    }

    /// Open the page of the video a file became.
    pub fn open_uploaded(&mut self, id: u64) {
        let Some(item) = self.uploads.items.iter().find(|i| i.id == id) else {
            return;
        };
        let channel = item.channel.key.clone();
        match item.media.as_ref().map(|m| m.key.clone()) {
            Some(key) if !key.is_empty() => self.open_media_at(channel, key),
            // The platform didn't say where it is: its channel has it.
            _ => self.open_channel(channel),
        }
    }

    // ---- From an address ------------------------------------------------

    /// The address changed: name the video after it, unless the user
    /// named it.
    pub fn upload_link_changed(&mut self) {
        let uploads = &mut self.uploads;
        if !uploads.name.is_empty() && uploads.name.text() != uploads.guessed {
            return;
        }
        uploads.guessed = titles::name_from_url(uploads.link.text());
        uploads.name.set_text(uploads.guessed.clone());
    }

    /// Whether the address typed can be given to the platform now.
    pub fn can_add_from_url(&self) -> bool {
        !self.uploads.link.text().trim().is_empty()
            && self.upload_channel().is_some()
            && !self.uploads.job.as_ref().is_some_and(UrlJob::busy)
    }

    /// Give the address typed to the platform, to fetch into the channel
    /// chosen.
    pub fn add_from_url(&mut self) {
        if !self.can_add_from_url() {
            return;
        }
        let Some(channel) = self.upload_channel().cloned() else {
            return;
        };
        let uploads = &mut self.uploads;
        let from = FromUrl {
            url: uploads.link.text().trim().to_owned(),
            name: uploads.name.text().trim().to_owned(),
            description: uploads.description.text().trim().to_owned(),
        };
        let run = uploads.run.fetch_add(1, Ordering::Relaxed) + 1;
        let channel_id = channel.id.clone();
        uploads.job = Some(UrlJob {
            channel,
            stage: UrlStage::Starting,
        });
        self.run(
            move |api| api.upload_from_url(&channel_id, &from),
            move |s, result| s.url_started(run, result),
        );
    }

    /// The job of the address given as number `run`, if that is still the
    /// one followed.
    fn url_job(&mut self, run: u64) -> Option<&mut UrlJob> {
        (self.uploads.run.load(Ordering::Relaxed) == run)
            .then_some(self.uploads.job.as_mut())
            .flatten()
            .filter(|job| job.busy())
    }

    /// The platform took the address (the id of its job), or didn't.
    pub(crate) fn url_started(&mut self, run: u64, result: api::Result<String>) {
        let Some(job) = self.url_job(run) else {
            return;
        };
        let job_id = match result {
            Ok(id) => id,
            Err(e) => {
                job.stage = UrlStage::Failed(format!("The download couldn't be started: {e}"));
                return;
            }
        };
        job.stage = UrlStage::Waiting;
        let channel = job.channel.id.clone();
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let (api, current) = (self.api.clone(), self.uploads.run.clone());
        // Look at the job now and then until it ends, or until another
        // address (or nobody) took its place.
        std::thread::spawn(move || {
            let followed = || current.load(Ordering::Relaxed) == run;
            while followed() {
                let result = api.url_job(&job_id);
                let over = !matches!(result, Ok(Job::Waiting | Job::Running | Job::Processing));
                // What it made is told by id, and a page is opened by key.
                let key = match &result {
                    Ok(Job::Done(ids)) => ids.first().and_then(|id| {
                        let media = api.media(&channel, id).ok()?;
                        Some(media.key).filter(|key| !key.is_empty())
                    }),
                    _ => None,
                };
                handle.update(move |s| s.url_polled(run, result, key));
                if over {
                    return;
                }
                std::thread::sleep(POLL_EVERY);
            }
        });
    }

    /// What a look at the job said; with the key of the video it made,
    /// when it is done and that could be found.
    pub(crate) fn url_polled(&mut self, run: u64, result: api::Result<Job>, key: Option<String>) {
        let Some(job) = self.url_job(run) else {
            return;
        };
        job.stage = match result {
            Ok(Job::Waiting) => UrlStage::Waiting,
            Ok(Job::Running) => UrlStage::Fetching,
            Ok(Job::Processing) => UrlStage::Processing,
            Ok(Job::Done(_)) => UrlStage::Done(key),
            Ok(Job::Failed) => UrlStage::Failed("The download failed.".into()),
            Ok(Job::Unreadable) => {
                UrlStage::Failed("The platform's answer about the download can't be read.".into())
            }
            Err(e) => UrlStage::Failed(format!("The download couldn't be followed: {e}")),
        };
        if matches!(job.stage, UrlStage::Done(_)) {
            // The form is for the next one.
            let uploads = &mut self.uploads;
            uploads.link.clear();
            uploads.name.clear();
            uploads.description.clear();
            uploads.guessed.clear();
        }
    }

    /// Open the page of the video the address became.
    pub fn open_added(&mut self) {
        let Some(job) = &self.uploads.job else {
            return;
        };
        let channel = job.channel.key.clone();
        match &job.stage {
            UrlStage::Done(Some(key)) => {
                let key = key.clone();
                self.open_media_at(channel, key);
            }
            UrlStage::Done(None) => self.open_channel(channel),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Account, Loadable};
    use crate::auth::Kept;
    use crate::images::Images;

    fn channel(n: u32) -> Channel {
        Channel {
            id: format!("chan-{n}"),
            key: format!("mine{n}"),
            name: format!("My channel {n}"),
            ..Channel::default()
        }
    }

    /// Someone signed in, with two channels of their own.
    fn state() -> State {
        let mut state = State::new(Images::new(0));
        state.account = Account::SignedIn {
            user: None,
            kept: Kept::SessionOnly,
        };
        state.mine = Loadable::Ready(vec![channel(1), channel(2)]);
        state
    }

    fn queue(s: &mut State, names: &[&str]) {
        let files = names
            .iter()
            .map(|n| (PathBuf::from(format!("/videos/{n}")), 1_000));
        s.queue_uploads(files.collect());
    }

    fn states(s: &State) -> Vec<(&str, &FileState)> {
        let items = s.uploads.items.iter();
        items.map(|i| (i.name.as_str(), &i.state)).collect()
    }

    fn item<'a>(s: &'a State, name: &str) -> &'a Item {
        let found = s.uploads.items.iter().find(|i| i.name == name);
        found.unwrap_or_else(|| panic!("no {name} in the queue"))
    }

    /// What the worker of `name` would say when its file has arrived.
    fn finish(s: &mut State, name: &str, result: api::Result<Uploaded>) {
        let (id, attempt) = (item(s, name).id, item(s, name).attempt);
        s.upload_finished(id, attempt, result);
    }

    fn uploaded(key: &str) -> api::Result<Uploaded> {
        Ok(Uploaded {
            id: format!("chmed-{key}"),
            key: key.into(),
        })
    }

    use FileState::*;

    #[test]
    fn files_queue_by_name_for_the_channel_chosen_and_wait_to_be_told() {
        let mut s = state();
        s.uploads.channel.set_selected(Some(1));
        queue(&mut s, &["b.mkv", "A.mp4", "c.webm"]);
        assert_eq!(
            states(&s),
            [("A.mp4", &Queued), ("b.mkv", &Queued), ("c.webm", &Queued)]
        );
        assert!(s.uploads.items.iter().all(|i| i.channel.id == "chan-2"));
        assert_eq!(s.uploads.pending(), 3);
        assert!(!s.uploads.uploading());

        // The same file again is not queued twice; for the other channel
        // it is another upload.
        queue(&mut s, &["A.mp4"]);
        assert_eq!(s.uploads.items.len(), 3);
        s.uploads.channel.set_selected(Some(0));
        queue(&mut s, &["A.mp4"]);
        assert_eq!(s.uploads.items.len(), 4);
        assert_eq!(s.uploads.items[3].channel.id, "chan-1");
    }

    #[test]
    fn nothing_queues_without_a_channel() {
        let mut s = state();
        s.mine = Loadable::Ready(Vec::new());
        queue(&mut s, &["a.mp4"]);
        assert!(s.uploads.items.is_empty());
        assert_eq!(s.toasts.items().len(), 1);
    }

    #[test]
    fn three_go_at_a_time_and_the_next_takes_a_freed_place() {
        let mut s = state();
        queue(&mut s, &["a", "b", "c", "d", "e"]);
        s.start_uploads();
        assert_eq!(
            states(&s),
            [
                ("a", &Uploading),
                ("b", &Uploading),
                ("c", &Uploading),
                ("d", &Queued),
                ("e", &Queued)
            ]
        );
        assert!(s.uploads.uploading());
        assert_eq!(s.uploads.pending(), 0);

        let (id, attempt) = (item(&s, "b").id, item(&s, "b").attempt);
        s.upload_progress(id, attempt, 250);
        assert_eq!(item(&s, "b").progress(), 0.25);
        // More than there is, is all there is.
        s.upload_progress(id, attempt, 5_000);
        assert_eq!(item(&s, "b").sent, 1_000);

        finish(&mut s, "b", uploaded("bee"));
        assert_eq!(item(&s, "b").state, Done);
        assert_eq!(item(&s, "b").progress(), 1.0);
        assert_eq!(item(&s, "b").media.as_ref().unwrap().key, "bee");
        assert_eq!(item(&s, "d").state, Uploading);
        assert_eq!(item(&s, "e").state, Queued);

        finish(&mut s, "a", Err(api::Error::new("The disk is full.")));
        assert_eq!(item(&s, "a").state, Failed("The disk is full.".into()));
        assert_eq!(item(&s, "e").state, Uploading);
        assert!(s.uploads.has_failures());
        assert_eq!(s.uploads.pending(), 1);

        for name in ["c", "d", "e"] {
            finish(&mut s, name, uploaded(name));
        }
        assert!(!s.uploads.uploading());
        assert!(s.uploads.has_finished());
    }

    #[test]
    fn a_failed_file_goes_again_alone_or_with_the_rest() {
        let mut s = state();
        queue(&mut s, &["a", "b"]);
        s.start_uploads();
        finish(&mut s, "a", Err(api::Error::new("No.")));
        finish(&mut s, "b", Err(api::Error::new("No.")));
        // Files added since wait to be told.
        queue(&mut s, &["c"]);

        let first = item(&s, "a").attempt;
        s.retry_upload(item(&s, "a").id);
        assert_eq!(
            states(&s),
            [
                ("a", &Uploading),
                ("b", &Failed("No.".into())),
                ("c", &Queued)
            ]
        );
        // What the first try still has to say isn't about this one.
        let id = item(&s, "a").id;
        s.upload_progress(id, first, 900);
        s.upload_finished(id, first, uploaded("stale"));
        assert_eq!((item(&s, "a").sent, &item(&s, "a").state), (0, &Uploading));

        // "Retry failed" takes what failed and what never went.
        assert_eq!(s.uploads.pending(), 2);
        s.start_uploads();
        assert_eq!(
            states(&s),
            [("a", &Uploading), ("b", &Uploading), ("c", &Uploading)]
        );
        // Nothing to try again in a file on its way, or arrived.
        finish(&mut s, "a", uploaded("a"));
        let attempt = item(&s, "b").attempt;
        s.retry_upload(item(&s, "a").id);
        s.retry_upload(item(&s, "b").id);
        assert_eq!(item(&s, "a").state, Done);
        assert_eq!(item(&s, "b").attempt, attempt);
    }

    #[test]
    fn cancelling_stops_a_file_waiting_at_once_and_one_on_its_way_when_it_says() {
        let mut s = state();
        queue(&mut s, &["a", "b", "c", "d"]);
        s.start_uploads();

        // Waiting for a place: never sent.
        assert!(item(&s, "d").can_cancel());
        s.cancel_upload(item(&s, "d").id);
        assert_eq!(item(&s, "d").state, Cancelled);

        // On its way: its worker is told, and says when it stopped.
        s.cancel_upload(item(&s, "a").id);
        let a = item(&s, "a");
        assert_eq!((&a.state, a.stopping), (&Uploading, true));
        assert!(a.cancel.load(Ordering::Relaxed));
        assert!(!a.can_cancel());
        // It still holds its place.
        s.retry_upload(item(&s, "d").id);
        assert_eq!(item(&s, "d").state, Queued);
        finish(&mut s, "a", Err(api::Error::new("Cancelled")));
        assert_eq!(item(&s, "a").state, Cancelled);
        assert!(!item(&s, "a").stopping);
        assert_eq!(item(&s, "d").state, Uploading);

        // Cancelled too late: the video is there, and the queue says so.
        s.cancel_upload(item(&s, "b").id);
        finish(&mut s, "b", uploaded("bee"));
        assert_eq!(item(&s, "b").state, Done);

        // A cancelled file can go again, with a flag of its own.
        s.retry_upload(item(&s, "a").id);
        let a = item(&s, "a");
        assert_eq!(a.state, Uploading);
        assert!(!a.cancel.load(Ordering::Relaxed));

        s.cancel_uploads();
        assert!(
            s.uploads
                .items
                .iter()
                .all(|i| i.state == Done || i.stopping)
        );
    }

    #[test]
    fn files_leave_the_queue_unless_on_their_way() {
        let mut s = state();
        queue(&mut s, &["a", "b", "c"]);
        s.start_uploads();
        finish(&mut s, "b", uploaded("bee"));
        finish(&mut s, "c", Err(api::Error::new("No.")));
        for name in ["a", "c"] {
            s.remove_upload(item(&s, name).id);
        }
        assert_eq!(states(&s), [("a", &Uploading), ("b", &Done)]);
        s.clear_uploaded();
        assert_eq!(states(&s), [("a", &Uploading)]);
        // Its worker's news find it still.
        finish(&mut s, "a", uploaded("a"));
        assert_eq!(states(&s), [("a", &Done)]);
    }

    #[test]
    fn a_file_that_arrived_opens_as_its_page() {
        let mut s = state();
        queue(&mut s, &["a", "b"]);
        s.start_uploads();
        finish(&mut s, "a", uploaded("its-key"));
        // Uploaded while the user was elsewhere: a toast says so.
        assert_eq!(s.toasts.items().len(), 1);
        assert_eq!(s.toasts.items()[0].action_label(), Some("Open"));
        s.open_uploaded(item(&s, "a").id);
        let PageKind::Media(page) = &s.top().kind else {
            panic!("not its page: {:?}", s.top().kind);
        };
        assert_eq!(
            (page.channel.as_str(), page.key.as_str()),
            ("mine1", "its-key")
        );

        // The platform didn't say what it is called: its channel has it.
        finish(&mut s, "b", Ok(Uploaded::default()));
        s.open_uploaded(item(&s, "b").id);
        let PageKind::Channel(page) = &s.top().kind else {
            panic!("not its channel: {:?}", s.top().kind);
        };
        assert_eq!(page.key, "mine1");
    }

    #[test]
    fn real_files_queue_with_their_size_and_folders_dont() {
        let dir = std::env::temp_dir().join(format!("ffst-queue-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("clip.mp4"), [0; 1234]).unwrap();
        let mut s = state();
        s.add_upload_files(vec![
            dir.join("clip.mp4"),
            dir.join("folder"),
            dir.join("missing.mp4"),
        ]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(states(&s), [("clip.mp4", &Queued)]);
        assert_eq!(s.uploads.items[0].size, 1234);
        assert_eq!(s.toasts.items().len(), 1);
    }

    #[test]
    fn whoever_it_was_for_gone_everything_stops_and_is_forgotten() {
        let mut s = state();
        queue(&mut s, &["a"]);
        s.start_uploads();
        let cancel = item(&s, "a").cancel.clone();
        let (id, attempt) = (item(&s, "a").id, item(&s, "a").attempt);
        s.uploads.link.set_text("https://example.com/a.mp4");
        s.add_from_url();
        // What signing out does (which the tests leave alone: it also
        // forgets the sign-in the OS keeps).
        s.uploads.forget();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(s.uploads.items.is_empty());
        assert!(s.uploads.job.is_none());
        // News from before are nobody's.
        s.upload_finished(id, attempt, uploaded("a"));
        s.url_started(1, Ok("job-1".into()));
        assert!(s.uploads.items.is_empty());
        assert!(s.uploads.job.is_none());
    }

    #[test]
    fn the_address_names_the_video_until_the_user_does() {
        let mut s = state();
        s.uploads
            .link
            .set_text("https://example.com/Some.Show.S01E02.1080p.mkv");
        s.upload_link_changed();
        assert_eq!(s.uploads.name.text(), "Some Show S01E02");
        // Another address, another guess.
        s.uploads
            .link
            .set_text("magnet:?xt=urn:btih:abc&dn=Other+Film+720p");
        s.upload_link_changed();
        assert_eq!(s.uploads.name.text(), "Other Film");
        // The user's own name stays.
        s.uploads.name.set_text("My title");
        s.uploads.link.set_text("https://example.com/third.mp4");
        s.upload_link_changed();
        assert_eq!(s.uploads.name.text(), "My title");
        // Emptied, it is guessed again.
        s.uploads.name.clear();
        s.upload_link_changed();
        assert_eq!(s.uploads.name.text(), "third");
    }

    fn stage(s: &State) -> &UrlStage {
        &s.uploads.job.as_ref().expect("a job").stage
    }

    #[test]
    fn an_address_is_followed_until_its_video_is_there() {
        let mut s = state();
        assert!(!s.can_add_from_url());
        s.add_from_url();
        assert!(s.uploads.job.is_none());

        s.uploads.channel.set_selected(Some(1));
        s.uploads.link.set_text("  https://example.com/clip.mp4 ");
        s.upload_link_changed();
        s.uploads.description.set_text("About it.");
        assert!(s.can_add_from_url());
        s.add_from_url();
        assert_eq!(stage(&s), &UrlStage::Starting);
        assert_eq!(s.uploads.job.as_ref().unwrap().channel.id, "chan-2");
        // One at a time.
        assert!(!s.can_add_from_url());

        s.url_started(1, Ok("job-1".into()));
        assert_eq!(stage(&s), &UrlStage::Waiting);
        s.url_polled(1, Ok(Job::Running), None);
        assert_eq!(stage(&s), &UrlStage::Fetching);
        s.url_polled(1, Ok(Job::Processing), None);
        assert_eq!(stage(&s), &UrlStage::Processing);
        assert_eq!(s.uploads.link.text().trim(), "https://example.com/clip.mp4");
        s.url_polled(
            1,
            Ok(Job::Done(vec!["chmed-1".into()])),
            Some("clip".into()),
        );
        assert_eq!(stage(&s), &UrlStage::Done(Some("clip".into())));
        // The form is ready for another.
        assert!(s.uploads.link.is_empty());
        assert!(s.uploads.name.is_empty());
        assert!(s.uploads.description.is_empty());
        // Nothing more is heard about it.
        s.url_polled(1, Ok(Job::Failed), None);
        assert_eq!(stage(&s), &UrlStage::Done(Some("clip".into())));

        s.open_added();
        let PageKind::Media(page) = &s.top().kind else {
            panic!("not its page: {:?}", s.top().kind);
        };
        assert_eq!(
            (page.channel.as_str(), page.key.as_str()),
            ("mine2", "clip")
        );
    }

    #[test]
    fn an_address_that_fails_says_so_and_can_be_given_again() {
        let failed = |s: &State| matches!(stage(s), UrlStage::Failed(_));
        let mut s = state();
        s.uploads.link.set_text("https://example.com/clip.mp4");

        s.add_from_url();
        s.url_started(1, Err(api::Error::new("No such host.")));
        assert_eq!(
            stage(&s),
            &UrlStage::Failed("The download couldn't be started: No such host.".into())
        );
        // What was typed is still there to try again.
        assert!(s.can_add_from_url());

        s.add_from_url();
        // The first one's news are not this one's.
        s.url_polled(1, Ok(Job::Running), None);
        assert_eq!(stage(&s), &UrlStage::Starting);
        s.url_started(2, Ok("job-2".into()));
        s.url_polled(2, Ok(Job::Failed), None);
        assert!(failed(&s));

        s.add_from_url();
        s.url_started(3, Ok("job-3".into()));
        s.url_polled(3, Ok(Job::Unreadable), None);
        assert!(failed(&s));

        s.add_from_url();
        s.url_started(4, Ok("job-4".into()));
        s.url_polled(4, Err(api::Error::new("Timed out.")), None);
        assert!(failed(&s));
        assert_eq!(s.uploads.link.text(), "https://example.com/clip.mp4");

        // Done without saying what it made: the channel is where to look.
        s.add_from_url();
        s.url_started(5, Ok("job-5".into()));
        s.url_polled(5, Ok(Job::Done(Vec::new())), None);
        assert_eq!(stage(&s), &UrlStage::Done(None));
        s.open_added();
        assert!(matches!(&s.top().kind, PageKind::Channel(p) if p.key == "mine1"));
    }
}
