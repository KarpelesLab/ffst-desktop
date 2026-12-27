//! Managing a media of one's own: the page its owner changes it on (its
//! details, its thumbnails, its chapters, its files), and a media page
//! waiting for the platform to finish preparing its video.

use stipple::prelude::*;

use super::{Loadable, MediaPage, PageKind, Playback, State};
use crate::api::manage::{
    AUDIENCES, CHAPTER_TYPES, Changes, Chapter, Details, PROJECTIONS, Preview, STEREOS,
    Translations, VISIBILITIES, Variant, unnamed_chapter,
};
use crate::api::{self, Media};
use crate::format;

/// How often a media being prepared is asked about again.
const REFRESH: Duration = Duration::from_secs(10);
/// How long an opening or an ending usually is, in seconds: where the
/// content starts again after one added with what follows it.
pub const SKIP: f64 = 90.0;

/// A media page waiting for its video to be prepared.
#[derive(Debug, Default)]
pub(super) struct Preparing {
    /// The media was seen not ready: it plays once it is.
    waited: bool,
    /// Counts the times it was asked to be looked at again later, so only
    /// the last is.
    refreshes: u64,
}

/// What the manage page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManageTab {
    Details,
    Thumbnails,
    Chapters,
    Variants,
    Info,
}

impl ManageTab {
    pub const ALL: [ManageTab; 5] = [
        ManageTab::Details,
        ManageTab::Thumbnails,
        ManageTab::Chapters,
        ManageTab::Variants,
        ManageTab::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ManageTab::Details => "Details",
            ManageTab::Thumbnails => "Thumbnails",
            ManageTab::Chapters => "Chapters",
            ManageTab::Variants => "Variants",
            ManageTab::Info => "Info",
        }
    }
}

/// One choice among a few: the values the platform knows them by, what
/// each is called, and the menu that picks one.
#[derive(Debug)]
pub struct Choice {
    values: Vec<String>,
    pub labels: Vec<String>,
    pub select: Select,
}

impl Choice {
    /// `current` chosen among `options` (value, name); none: the first. A
    /// value the app doesn't know is offered as itself, so that saving
    /// doesn't change it.
    fn new(options: &[(&str, &str)], current: &str) -> Self {
        let mut values: Vec<String> = options.iter().map(|o| o.0.to_owned()).collect();
        let mut labels: Vec<String> = options.iter().map(|o| o.1.to_owned()).collect();
        let selected = match values.iter().position(|v| v == current) {
            Some(i) => i,
            None if current.is_empty() => 0,
            None => {
                values.push(current.to_owned());
                labels.push(current.to_owned());
                values.len() - 1
            }
        };
        Choice {
            values,
            labels,
            select: Select::new(Some(selected)),
        }
    }

    fn index(&self) -> usize {
        self.select
            .selected()
            .unwrap_or(0)
            .min(self.values.len().saturating_sub(1))
    }

    /// The value chosen.
    pub fn value(&self) -> &str {
        self.values.get(self.index()).map_or("", String::as_str)
    }
}

/// The edit form: the title and the description in the language chosen,
/// and who the media is for.
#[derive(Debug)]
pub struct Form {
    pub name: TextInput,
    pub description: TextInput,
    /// The language the two fields are written in.
    pub language: Choice,
    /// The one they hold now (the menu may just have chosen another).
    held: usize,
    names: Translations,
    descriptions: Translations,
    pub visibility: Choice,
    pub audience: Choice,
    pub projection: Choice,
    pub stereo: Choice,
}

impl Form {
    fn new(details: &Details) -> Self {
        // The languages the texts are in come first, then the others the
        // platform has.
        let mut codes: Vec<&str> = details
            .name
            .keys()
            .chain(details.description.keys())
            .map(String::as_str)
            .collect();
        codes.sort_unstable();
        codes.dedup();
        let written = codes.len();
        for language in &details.languages {
            if !codes.contains(&language.code.as_str()) {
                codes.push(&language.code);
            }
        }
        if codes.is_empty() {
            codes.push("en-US");
        }
        let options: Vec<(&str, String)> = codes
            .iter()
            .enumerate()
            .map(|(i, code)| {
                let name = details.languages.iter().find(|l| l.code == *code);
                let label = match name {
                    Some(l) if !l.name.is_empty() => format!("{} ({code})", l.name),
                    _ => (*code).to_owned(),
                };
                // Say which ones there is something in.
                let label = match i < written {
                    true => format!("{label} · written"),
                    false => label,
                };
                (*code, label)
            })
            .collect();
        let options: Vec<(&str, &str)> = options.iter().map(|(c, l)| (*c, l.as_str())).collect();
        let first = match details.name.contains_key("en-US") || written == 0 {
            true if codes.contains(&"en-US") => "en-US",
            _ => codes[0],
        };
        let mut language = Choice::new(&options, first);
        language.select = Select::new(Some(language.index())).searchable(true);
        let mut form = Form {
            name: TextInput::new(),
            description: TextInput::new(),
            held: language.index(),
            language,
            names: details.name.clone(),
            descriptions: details.description.clone(),
            visibility: Choice::new(&VISIBILITIES, &details.visibility),
            audience: Choice::new(&AUDIENCES, &details.audience),
            projection: Choice::new(&PROJECTIONS, &details.projection),
            stereo: Choice::new(&STEREOS, &details.stereo),
        };
        form.show();
        form
    }

    /// Nothing to edit yet.
    fn empty() -> Self {
        Form::new(&Details::default())
    }

    /// Keep what the fields hold as the texts in the language they are in.
    /// (A language nothing was written in stays without a text.)
    fn stash(&mut self) {
        let Some(code) = self.language.values.get(self.held) else {
            return;
        };
        for (field, texts) in [
            (&self.name, &mut self.names),
            (&self.description, &mut self.descriptions),
        ] {
            let text = field.text().trim();
            if !text.is_empty() || texts.contains_key(code) {
                texts.insert(code.clone(), text.to_owned());
            }
        }
    }

    /// Put the texts in the language chosen into the fields.
    fn show(&mut self) {
        self.held = self.language.index();
        let code = self.language.value();
        self.name
            .set_text(self.names.get(code).cloned().unwrap_or_default());
        self.description
            .set_text(self.descriptions.get(code).cloned().unwrap_or_default());
    }

    /// What the form says now, as it is sent.
    fn changes(&mut self) -> Changes {
        self.stash();
        Changes {
            name: self.names.clone(),
            description: self.descriptions.clone(),
            visibility: self.visibility.value().to_owned(),
            audience: self.audience.value().to_owned(),
            projection: self.projection.value().to_owned(),
            stereo: self.stereo.value().to_owned(),
        }
    }
}

/// A chapter being written: a new one, or one being changed.
#[derive(Debug)]
pub struct ChapterDraft {
    pub kind: Choice,
    pub name: TextInput,
    /// Where it starts, as `1:23`. Empty on a new one: where the video is.
    pub time: TextInput,
}

impl ChapterDraft {
    fn new() -> Self {
        ChapterDraft {
            kind: Choice::new(&CHAPTER_TYPES, ""),
            name: TextInput::new(),
            time: TextInput::new(),
        }
    }

    fn of(chapter: &Chapter) -> Self {
        ChapterDraft {
            kind: Choice::new(&CHAPTER_TYPES, &chapter.kind),
            name: TextInput::from_text(chapter.name.clone()),
            time: TextInput::from_text(time_text(chapter.position)),
        }
    }

    /// Openings and endings have no name.
    pub fn unnamed(&self) -> bool {
        unnamed_chapter(self.kind.value())
    }
}

/// The text fields of the manage page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Description,
    ChapterName,
    ChapterTime,
    EditedChapterName,
    EditedChapterTime,
    StreamTitle,
}

/// Its menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Language,
    Visibility,
    Audience,
    Projection,
    Stereo,
    ChapterKind,
    EditedChapterKind,
}

/// What the page asks before deleting it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Deleting the media.
    Media,
    /// Deleting a thumbnail, or a chapter, by its id.
    Preview(String),
    Chapter(String),
}

#[derive(Debug)]
pub struct ManagePage {
    /// The media page it was opened from: the video there is the one
    /// thumbnails and chapters are made from.
    pub source: u64,
    pub channel_id: String,
    pub media_id: String,
    /// The media as that page knew it.
    pub media: Media,
    pub tab: ManageTab,
    pub details: Loadable<Details>,
    pub form: Form,
    /// A change is being sent: nothing else is until it answered.
    pub busy: bool,
    pub confirm: Option<Confirm>,
    /// Each list is loaded the first time its tab is shown.
    pub previews: Option<Loadable<Vec<Preview>>>,
    pub chapters: Option<Loadable<Vec<Chapter>>>,
    pub variants: Option<Loadable<Vec<Variant>>>,
    pub new_chapter: ChapterDraft,
    /// The chapter being changed, by its id.
    pub edited_chapter: Option<(String, ChapterDraft)>,
    /// The stream being given a title: its variant's id and its own.
    pub edited_stream: Option<(String, String)>,
    pub stream_title: TextInput,
}

impl ManagePage {
    fn new(source: u64, media: Media) -> Self {
        ManagePage {
            source,
            channel_id: media.channel_id.clone(),
            media_id: media.id.clone(),
            media,
            tab: ManageTab::Details,
            details: Loadable::Loading,
            form: Form::empty(),
            busy: false,
            confirm: None,
            previews: None,
            chapters: None,
            variants: None,
            new_chapter: ChapterDraft::new(),
            edited_chapter: None,
            edited_stream: None,
            stream_title: TextInput::new(),
        }
    }

    /// The media's name, as last known.
    pub fn name(&self) -> &str {
        &self.media.name
    }

    fn input(&mut self, field: Field) -> Option<&mut TextInput> {
        Some(match field {
            Field::Name => &mut self.form.name,
            Field::Description => &mut self.form.description,
            Field::ChapterName => &mut self.new_chapter.name,
            Field::ChapterTime => &mut self.new_chapter.time,
            Field::EditedChapterName => &mut self.edited_chapter.as_mut()?.1.name,
            Field::EditedChapterTime => &mut self.edited_chapter.as_mut()?.1.time,
            Field::StreamTitle => &mut self.stream_title,
        })
    }

    fn menu(&mut self, menu: Menu) -> Option<&mut Select> {
        Some(match menu {
            Menu::Language => &mut self.form.language.select,
            Menu::Visibility => &mut self.form.visibility.select,
            Menu::Audience => &mut self.form.audience.select,
            Menu::Projection => &mut self.form.projection.select,
            Menu::Stereo => &mut self.form.stereo.select,
            Menu::ChapterKind => &mut self.new_chapter.kind.select,
            Menu::EditedChapterKind => &mut self.edited_chapter.as_mut()?.1.kind.select,
        })
    }
}

/// A position in a video as it is written in a chapter's time field:
/// `1:23`, `1:02:03`, with the fraction of a second if there is one.
pub fn time_text(seconds: f64) -> String {
    let millis = (seconds.max(0.0) * 1000.0).round() as u64;
    let (h, m, s, ms) = (
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000,
    );
    let mut text = match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    };
    if ms > 0 {
        text.push_str(format!(".{ms:03}").trim_end_matches('0'));
    }
    text
}

/// The seconds a time written `83`, `1:23`, `1:23.5` or `1:02:03` says.
pub fn parse_time(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds = 0.0;
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        // Only the seconds have a fraction, and only the first part may
        // go past 59.
        let value: f64 = match last {
            true => part.parse().ok()?,
            false => part.parse::<u32>().ok()?.into(),
        };
        if !value.is_finite() || value < 0.0 || (i > 0 && value >= 60.0) {
            return None;
        }
        seconds = seconds * 60.0 + value;
    }
    Some(seconds)
}

impl Media {
    /// The platform has no video to play for it (yet): it is being
    /// prepared, or was deleted. A media nothing is known of counts as
    /// ready.
    pub fn not_ready(&self) -> bool {
        !self.status.is_empty() && self.status != "valid"
    }

    /// It is being encoded: it will be ready by itself.
    pub fn preparing(&self) -> bool {
        self.status == "preparing"
    }

    /// What to say of a media there is no video to play for: in a few
    /// words, and in a sentence. `None` for one that is ready.
    pub fn not_ready_words(&self) -> Option<(&'static str, &'static str)> {
        if !self.not_ready() {
            return None;
        }
        Some(match self.status.as_str() {
            "preparing" => (
                "This video is being prepared",
                "It is being encoded. This page shows it as soon as it is ready.",
            ),
            "deleted" => (
                "This video has been deleted",
                "The video you are looking for has been deleted.",
            ),
            _ => ("This video is not ready yet", "Please check back later."),
        })
    }
}

impl State {
    // ---- A media being prepared ------------------------------------------

    /// What a media page knows of its media was fetched again. One being
    /// prepared is asked about again in a while, and played when ready.
    pub(super) fn media_arrived(&mut self, page_id: u64) {
        let handle = self.handle.clone();
        let Some(p) = self.media_page(page_id) else {
            return;
        };
        let Some(media) = p.media.ready() else {
            return;
        };
        if media.not_ready() {
            p.preparing.waited = true;
            if !media.preparing() {
                return;
            }
            p.preparing.refreshes += 1;
            let count = p.preparing.refreshes;
            if let Some(handle) = handle {
                handle.after(REFRESH, move |s: &mut State| {
                    let waiting = s.media_page(page_id).is_some_and(|p| {
                        p.preparing.refreshes == count
                            && p.media.ready().is_some_and(Media::not_ready)
                    });
                    if waiting {
                        s.load_media(page_id);
                    }
                });
            }
        } else if std::mem::take(&mut p.preparing.waited) || matches!(p.playback, Playback::Idle) {
            // Ready (now, or all along though its card said otherwise).
            if !matches!(p.playback, Playback::Playing(_) | Playback::Starting) {
                self.play(page_id, false);
            }
        }
    }

    // ---- The manage page -------------------------------------------------

    pub(super) fn manage_page(&self, page_id: u64) -> Option<&ManagePage> {
        match self.pages.iter().find(|p| p.id == page_id).map(|p| &p.kind) {
            Some(PageKind::Manage(p)) => Some(p),
            _ => None,
        }
    }

    fn manage_mut(&mut self, page_id: u64) -> Option<&mut ManagePage> {
        match self.page_mut(page_id).map(|p| &mut p.kind) {
            Some(PageKind::Manage(p)) => Some(p),
            _ => None,
        }
    }

    /// The media page a manage page was opened from, while it is open.
    pub fn manage_source(&self, page: &ManagePage) -> Option<&MediaPage> {
        match self
            .pages
            .iter()
            .find(|p| p.id == page.source)
            .map(|p| &p.kind)
        {
            Some(PageKind::Media(p)) => Some(p),
            _ => None,
        }
    }

    /// Where the video of the media being managed stands, if it is loaded.
    pub fn manage_position(&self, page: &ManagePage) -> Option<Duration> {
        self.manage_source(page)?
            .player()
            .map(|p| p.video.position())
    }

    /// A text field of the manage page showing, for its widget.
    pub fn manage_input(&mut self, field: Field) -> &mut TextInput {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Manage(p)) => match p.input(field) {
                Some(input) => input,
                None => &mut self.spare_input,
            },
            _ => &mut self.spare_input,
        }
    }

    /// A menu of the manage page showing, for its widget.
    pub fn manage_menu(&mut self, menu: Menu) -> &mut Select {
        match self.pages.last_mut().map(|p| &mut p.kind) {
            Some(PageKind::Manage(p)) => match p.menu(menu) {
                Some(select) => select,
                None => &mut self.spare_select,
            },
            _ => &mut self.spare_select,
        }
    }

    /// Open the page that manages the media of page `media_page`: one of
    /// the user's own.
    pub fn open_manage(&mut self, media_page: u64) {
        let Some(media) = self
            .media_page(media_page)
            .and_then(|p| p.media.ready().cloned())
        else {
            return;
        };
        if !self.owns(&media.channel_id) || media.id.is_empty() {
            self.toast("This video isn't yours to manage.", ToastKind::Error);
            return;
        }
        let id = self.push(PageKind::Manage(ManagePage::new(media_page, media)));
        self.load_details(id);
    }

    /// Open the page that manages `media`, known from a list: over its
    /// own page, as on the site, where its video is the one thumbnails
    /// and chapters are made from.
    pub fn manage_media(&mut self, media: Media) {
        self.open_media(media);
        let page = self.top().id;
        self.open_manage(page);
    }

    /// Fetch (again) everything the manage page `page_id` has shown.
    pub(super) fn reload_manage(&mut self, page_id: u64) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        p.details = Loadable::Loading;
        let lists = (
            p.previews.take().is_some(),
            p.chapters.take().is_some(),
            p.variants.take().is_some(),
        );
        p.edited_chapter = None;
        p.edited_stream = None;
        p.confirm = None;
        self.load_details(page_id);
        if lists.0 {
            self.load_previews(page_id);
        }
        if lists.1 {
            self.load_chapters(page_id);
        }
        if lists.2 {
            self.load_variants(page_id);
        }
    }

    fn load_details(&mut self, page_id: u64) {
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.media_details(&channel, &media),
            move |s, result| s.details_loaded(page_id, result),
        );
    }

    pub(crate) fn details_loaded(&mut self, page_id: u64, result: api::Result<Details>) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        p.details = match result {
            // (The platform says what the user may do to it, where it says
            // anything.)
            Ok(details) if matches!(details.access.as_str(), "R") => {
                Loadable::Failed("This video isn't yours to manage.".into())
            }
            Ok(details) => {
                // (Asked again after a thumbnail changed, the form keeps
                // what is being written in it.)
                if p.details.ready().is_none() {
                    p.form = Form::new(&details);
                }
                p.media.status = details.status.clone();
                Loadable::Ready(details)
            }
            Err(e) => Loadable::Failed(e.message),
        };
    }

    pub fn set_manage_tab(&mut self, page_id: u64, tab: ManageTab) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        p.tab = tab;
        p.confirm = None;
        match tab {
            ManageTab::Thumbnails if p.previews.is_none() => self.load_previews(page_id),
            ManageTab::Chapters if p.chapters.is_none() => self.load_chapters(page_id),
            ManageTab::Variants if p.variants.is_none() => self.load_variants(page_id),
            _ => {}
        }
    }

    /// Ask before deleting something, or (`None`) take the question back.
    pub fn manage_confirm(&mut self, page_id: u64, confirm: Option<Confirm>) {
        if let Some(p) = self.manage_mut(page_id)
            && !p.busy
        {
            p.confirm = confirm;
        }
    }

    /// Mark the page busy with a change, unless it already is.
    fn begin(&mut self, page_id: u64) -> Option<&mut ManagePage> {
        let p = self.manage_mut(page_id)?;
        if p.busy {
            return None;
        }
        p.busy = true;
        Some(p)
    }

    /// A change answered: the page takes the next, and a failure is said.
    fn finished<T>(&mut self, page_id: u64, result: api::Result<T>) -> Option<T> {
        if let Some(p) = self.manage_mut(page_id) {
            p.busy = false;
        }
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.toast(e.message, ToastKind::Error);
                None
            }
        }
    }

    // ---- Details ---------------------------------------------------------

    /// The language menu chose: the fields show the texts in that one.
    pub fn manage_language_chosen(&mut self, page_id: u64) {
        if let Some(p) = self.manage_mut(page_id) {
            p.form.stash();
            p.form.show();
        }
    }

    /// Send what the edit form holds.
    pub fn save_details(&mut self, page_id: u64) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        if p.details.ready().is_none() || p.busy {
            return;
        }
        let changes = p.form.changes();
        if changes.name.values().all(|name| name.is_empty()) {
            self.toast("A video needs a title.", ToastKind::Error);
            return;
        }
        p.busy = true;
        let (channel, media, sent) = (p.channel_id.clone(), p.media_id.clone(), changes.clone());
        self.run(
            move |api| api.update_media(&channel, &media, &sent),
            move |s, result| s.details_saved(page_id, changes, result),
        );
    }

    pub(crate) fn details_saved(
        &mut self,
        page_id: u64,
        changes: Changes,
        result: api::Result<()>,
    ) {
        if self.finished(page_id, result).is_none() {
            return;
        }
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        // (Who it is for decides which lists have it: see below.)
        let mut relist = None;
        if let Some(details) = p.details.ready_mut() {
            if details.audience != changes.audience && changes.visibility == "public" {
                relist = Some(details.id.clone());
            }
            details.name = changes.name;
            details.description = changes.description;
            details.visibility = changes.visibility;
            details.audience = changes.audience;
            details.projection = changes.projection;
            details.stereo = changes.stereo;
        }
        self.toast("Saved.", ToastKind::Success);
        // The page it came from shows the new title, and so do its cards.
        self.media_changed(page_id);
        // What the platform lists for the viewer goes by a video's
        // audience: the lists that have this one are its to make again.
        if let Some(media_id) = relist {
            self.relist_media(&media_id);
        }
    }

    /// The media of the manage page `page_id` changed: read it again, for
    /// the page it was opened from and for every copy of it the lists
    /// open hold.
    fn media_changed(&mut self, page_id: u64) {
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let (source, channel, media) = (p.source, p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.media(&channel, &media),
            move |s, result| {
                if let Ok(fresh) = &result {
                    s.tell_media(fresh);
                }
                s.media_loaded(source, result);
            },
        );
    }

    /// Delete the media (asked and confirmed), and leave its pages.
    pub fn delete_media(&mut self, page_id: u64) {
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.delete_media(&channel, &media),
            move |s, result| s.media_deleted(page_id, result),
        );
    }

    pub(crate) fn media_deleted(&mut self, page_id: u64, result: api::Result<()>) {
        if let Some(p) = self.manage_mut(page_id) {
            p.confirm = None;
        }
        if self.finished(page_id, result).is_none() {
            return;
        }
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let (source, media_id) = (p.source, p.media_id.clone());
        // Back to where the video was opened from, which lists it no more.
        self.pages.retain(|p| p.id != page_id && p.id != source);
        self.drop_media(|media| media.id == media_id);
        self.toast("The video was deleted.", ToastKind::Success);
    }

    // ---- Deleting from the owner's list ----------------------------------

    /// Ask whether to delete `media`, a row of the list of all the videos
    /// of the channel page `page_id`; or (`None`) take the question back.
    pub fn ask_delete_listed(&mut self, page_id: u64, media: Option<Media>) {
        if let Some((_, p)) = self.owned(page_id)
            && !p.owner.removing
        {
            p.owner.deleting = media;
        }
    }

    /// Delete the media the channel page `page_id` asks about.
    pub fn delete_listed(&mut self, page_id: u64) {
        let Some((_, p)) = self.owned(page_id) else {
            return;
        };
        let Some(media) = p.owner.deleting.as_ref().filter(|_| !p.owner.removing) else {
            return;
        };
        let (channel, id) = (media.channel_id.clone(), media.id.clone());
        p.owner.removing = true;
        let media_id = id.clone();
        self.run(
            move |api| api.delete_media(&channel, &id),
            move |s, result| s.listed_deleted(page_id, &media_id, result),
        );
    }

    pub(crate) fn listed_deleted(&mut self, page_id: u64, media_id: &str, result: api::Result<()>) {
        if let Some(PageKind::Channel(p)) = self.page_mut(page_id).map(|p| &mut p.kind) {
            p.owner.removing = false;
            if result.is_ok() {
                p.owner.deleting = None;
            }
        }
        match result {
            Ok(()) => {
                self.drop_media(|media| media.id == media_id);
                self.toast("The video was deleted.", ToastKind::Success);
            }
            Err(e) => self.toast(e.message, ToastKind::Error),
        }
    }

    // ---- Thumbnails ------------------------------------------------------

    fn load_previews(&mut self, page_id: u64) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        if p.previews.is_none() {
            p.previews = Some(Loadable::Loading);
        }
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.previews(&channel, &media),
            move |s, result| s.previews_loaded(page_id, result),
        );
    }

    pub(crate) fn previews_loaded(&mut self, page_id: u64, result: api::Result<Vec<Preview>>) {
        if let Some(p) = self.manage_mut(page_id) {
            p.previews = Some(result.into());
        }
    }

    /// Make a thumbnail of the picture the video stands on.
    pub fn create_preview(&mut self, page_id: u64) {
        let Some(at) = self
            .manage_page(page_id)
            .and_then(|p| self.manage_position(p))
        else {
            self.toast(
                "Load the video and stop on the picture to use.",
                ToastKind::Info,
            );
            return;
        };
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let media = p.media_id.clone();
        self.run(
            move |api| api.create_preview(&media, at.as_secs_f64()),
            move |s, result| s.preview_made(page_id, result),
        );
    }

    /// Make a thumbnail of a picture file the user chooses.
    pub fn upload_preview(&mut self, page_id: u64) {
        // (Nothing is asked of the user where nothing can be sent.)
        if self.handle.is_none() || self.manage_page(page_id).is_none_or(|p| p.busy) {
            return;
        }
        use stipple::platform::dialog::{FileDialog, open_file};
        let Some(path) = open_file(&FileDialog::new().title("Choose a picture")) else {
            return;
        };
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let bytes = std::fs::read(&path)
                    .map_err(|e| api::Error::new(format!("{name} couldn't be read: {e}")))?;
                api.upload_preview(&channel, &media, &name, bytes)
            },
            move |s, result| s.preview_made(page_id, result),
        );
    }

    pub(crate) fn preview_made(&mut self, page_id: u64, result: api::Result<()>) {
        if self.finished(page_id, result).is_none() {
            return;
        }
        self.toast("Thumbnail added.", ToastKind::Success);
        self.previews_changed(page_id);
    }

    /// The thumbnails changed: list them again, and ask again which the
    /// media shows.
    fn previews_changed(&mut self, page_id: u64) {
        self.load_previews(page_id);
        self.load_details(page_id);
        self.media_changed(page_id);
    }

    pub fn delete_preview(&mut self, page_id: u64, preview_id: String) {
        if self.begin(page_id).is_none() {
            return;
        }
        let id = preview_id.clone();
        self.run(
            move |api| api.delete_preview(&id),
            move |s, result| s.preview_deleted(page_id, preview_id, result),
        );
    }

    pub(crate) fn preview_deleted(
        &mut self,
        page_id: u64,
        preview_id: String,
        result: api::Result<()>,
    ) {
        if let Some(p) = self.manage_mut(page_id) {
            p.confirm = None;
        }
        if self.finished(page_id, result).is_none() {
            return;
        }
        if let Some(previews) = self
            .manage_mut(page_id)
            .and_then(|p| p.previews.as_mut())
            .and_then(Loadable::ready_mut)
        {
            previews.retain(|p| p.id != preview_id);
        }
        self.previews_changed(page_id);
    }

    // ---- Chapters --------------------------------------------------------

    fn load_chapters(&mut self, page_id: u64) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        if p.chapters.is_none() {
            p.chapters = Some(Loadable::Loading);
        }
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.chapters(&channel, &media),
            move |s, result| s.chapters_loaded(page_id, result),
        );
    }

    pub(crate) fn chapters_loaded(&mut self, page_id: u64, result: api::Result<Vec<Chapter>>) {
        if let Some(p) = self.manage_mut(page_id) {
            p.chapters = Some(result.into());
        }
    }

    /// Add the chapter being written: at the time written, or with none
    /// where the video stands. `with_content` also starts the content
    /// again [`SKIP`] seconds later, as after an opening.
    pub fn add_chapter(&mut self, page_id: u64, with_content: bool) {
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let written = p.new_chapter.time.text().trim();
        let at = match written.is_empty() {
            true => self.manage_position(p).map(|at| at.as_secs_f64()),
            false => parse_time(written),
        };
        let Some(at) = at else {
            let why = match written.is_empty() {
                true => "Write the time the chapter starts at, or load the video and stop there.",
                false => "A time is written like 1:23 or 1:02:03.",
            };
            self.toast(why, ToastKind::Info);
            return;
        };
        let kind = p.new_chapter.kind.value().to_owned();
        let name = match (p.new_chapter.unnamed(), p.new_chapter.name.text().trim()) {
            (true, _) => String::new(),
            (false, "") => format!("Chapter at {}", format::duration(at.floor())),
            (false, name) => name.to_owned(),
        };
        let Some(p) = self.begin(page_id) else {
            return;
        };
        p.new_chapter.name.clear();
        p.new_chapter.time.clear();
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| {
                let mut added = vec![api.add_chapter(&channel, &media, &kind, at, &name)?];
                if with_content {
                    added.push(api.add_chapter(&channel, &media, "content", at + SKIP, "")?);
                }
                Ok(added)
            },
            move |s, result| s.chapters_changed(page_id, None, result),
        );
    }

    /// Chapters were added, `replaced` taken away (as far as the platform
    /// answered: after a failure they are listed again).
    pub(crate) fn chapters_changed(
        &mut self,
        page_id: u64,
        replaced: Option<String>,
        result: api::Result<Vec<Chapter>>,
    ) {
        let Some(added) = self.finished(page_id, result) else {
            self.load_chapters(page_id);
            return;
        };
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        p.confirm = None;
        if p.edited_chapter.as_ref().map(|e| &e.0) == replaced.as_ref() {
            p.edited_chapter = None;
        }
        if let Some(chapters) = p.chapters.as_mut().and_then(Loadable::ready_mut) {
            chapters.retain(|c| Some(&c.id) != replaced.as_ref());
            chapters.extend(added);
            chapters.sort_by(|a, b| a.position.total_cmp(&b.position));
        }
    }

    /// Start changing a chapter, or (`None`) stop.
    pub fn edit_chapter(&mut self, page_id: u64, chapter_id: Option<String>) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        let chapters = p.chapters.as_ref().and_then(Loadable::ready);
        p.edited_chapter = chapter_id.and_then(|id| {
            let chapter = chapters?.iter().find(|c| c.id == id)?;
            Some((id, ChapterDraft::of(chapter)))
        });
        p.confirm = None;
    }

    /// Send the chapter being changed.
    pub fn save_chapter(&mut self, page_id: u64) {
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let Some((id, draft)) = &p.edited_chapter else {
            return;
        };
        let chapters = p.chapters.as_ref().and_then(Loadable::ready);
        let Some(old) = chapters.and_then(|all| all.iter().find(|c| c.id == *id)) else {
            return;
        };
        let Some(at) = parse_time(draft.time.text()) else {
            self.toast("A time is written like 1:23 or 1:02:03.", ToastKind::Info);
            return;
        };
        let kind = draft.kind.value().to_owned();
        let name = match draft.unnamed() {
            true => String::new(),
            false => draft.name.text().trim().to_owned(),
        };
        let moved = (at - old.position).abs() >= 0.0005;
        let changed = Chapter {
            id: id.clone(),
            kind,
            position: old.position,
            name,
        };
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        let replaced = Some(changed.id.clone());
        self.run(
            move |api| {
                let Chapter { id, kind, name, .. } = &changed;
                if moved {
                    // The site has no request that moves a chapter: the
                    // one it starts a chapter with, then the one it
                    // deletes one with.
                    let new = api.add_chapter(&channel, &media, kind, at, name)?;
                    api.delete_chapter(&channel, &media, id)?;
                    Ok(vec![new])
                } else {
                    api.update_chapter(&channel, &media, id, kind, name)?;
                    Ok(vec![changed])
                }
            },
            move |s, result| s.chapters_changed(page_id, replaced, result),
        );
    }

    pub fn delete_chapter(&mut self, page_id: u64, chapter_id: String) {
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let (channel, media, id) = (p.channel_id.clone(), p.media_id.clone(), chapter_id.clone());
        self.run(
            move |api| {
                api.delete_chapter(&channel, &media, &id)?;
                Ok(Vec::new())
            },
            move |s, result| s.chapters_changed(page_id, Some(chapter_id), result),
        );
    }

    /// Take the video being managed to `seconds` (a chapter's start).
    pub fn manage_seek(&mut self, page_id: u64, seconds: f64) {
        let Some(player) = self
            .manage_page(page_id)
            .and_then(|p| self.manage_source(p))
            .and_then(|p| p.player())
        else {
            return;
        };
        player.video.seek(Duration::from_secs_f64(seconds.max(0.0)));
    }

    // ---- Variants --------------------------------------------------------

    fn load_variants(&mut self, page_id: u64) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        if p.variants.is_none() {
            p.variants = Some(Loadable::Loading);
        }
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        self.run(
            move |api| api.variants(&channel, &media),
            move |s, result| s.variants_loaded(page_id, result),
        );
    }

    pub(crate) fn variants_loaded(&mut self, page_id: u64, result: api::Result<Vec<Variant>>) {
        if let Some(p) = self.manage_mut(page_id) {
            p.variants = Some(result.into());
        }
    }

    /// Start giving a stream (its variant's id and its own) a title, or
    /// (`None`) stop.
    pub fn edit_stream(&mut self, page_id: u64, stream: Option<(String, String)>) {
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        let variants = p.variants.as_ref().and_then(Loadable::ready);
        let title = stream.as_ref().and_then(|(variant, id)| {
            let variant = variants?.iter().find(|v| v.id == *variant)?;
            Some(variant.streams.iter().find(|s| s.id == *id)?.title.clone())
        });
        p.edited_stream = stream.filter(|_| title.is_some());
        p.stream_title.set_text(title.unwrap_or_default());
    }

    /// Send the title written for the stream being changed.
    pub fn save_stream(&mut self, page_id: u64) {
        let Some(p) = self.manage_page(page_id) else {
            return;
        };
        let Some((variant, stream)) = p.edited_stream.clone() else {
            return;
        };
        let title = p.stream_title.text().trim().to_owned();
        let Some(p) = self.begin(page_id) else {
            return;
        };
        let (channel, media) = (p.channel_id.clone(), p.media_id.clone());
        let (sent, id) = (title.clone(), stream.clone());
        self.run(
            move |api| api.rename_stream(&channel, &media, &variant, &id, &sent),
            move |s, result| s.stream_renamed(page_id, stream, title, result),
        );
    }

    pub(crate) fn stream_renamed(
        &mut self,
        page_id: u64,
        stream_id: String,
        title: String,
        result: api::Result<()>,
    ) {
        if self.finished(page_id, result).is_none() {
            return;
        }
        let Some(p) = self.manage_mut(page_id) else {
            return;
        };
        p.edited_stream = None;
        let variants = p.variants.as_mut().and_then(Loadable::ready_mut);
        for stream in variants
            .into_iter()
            .flatten()
            .flat_map(|v| &mut v.streams)
            .filter(|s| s.id == stream_id)
        {
            stream.title = title.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Channel;
    use crate::api::manage::Language;
    use crate::images::Images;

    /// A state whose user owns `chan-1`, on the manage page of a media of
    /// it, and that page's id.
    fn managing() -> (State, u64) {
        let mut s = State::new(Images::new(0));
        s.mine = Loadable::Ready(vec![Channel {
            id: "chan-1".into(),
            key: "mine".into(),
            ..Channel::default()
        }]);
        s.open_media(Media {
            id: "chmed-1".into(),
            channel_id: "chan-1".into(),
            key: "k".into(),
            name: "A video".into(),
            status: "valid".into(),
            ..Media::default()
        });
        let media_page = s.top().id;
        s.open_manage(media_page);
        let id = s.top().id;
        assert!(s.manage_page(id).is_some(), "{:?}", s.top().kind);
        (s, id)
    }

    fn details() -> Details {
        Details {
            id: "chmed-1".into(),
            channel_id: "chan-1".into(),
            status: "valid".into(),
            visibility: "unlisted".into(),
            audience: "all".into(),
            projection: String::new(),
            stereo: "sideways".into(),
            name: Translations::from([
                ("en-US".into(), "A video".into()),
                ("ja-JP".into(), "動画".into()),
            ]),
            description: Translations::from([("en-US".into(), "About it.".into())]),
            languages: vec![
                Language {
                    code: "de-DE".into(),
                    name: "Deutsche".into(),
                },
                Language {
                    code: "en-US".into(),
                    name: "English".into(),
                },
            ],
            access: "O".into(),
            ..Details::default()
        }
    }

    fn chapter(id: &str, position: f64) -> Chapter {
        Chapter {
            id: id.into(),
            kind: "content".into(),
            position,
            name: format!("Part {id}"),
        }
    }

    #[test]
    fn times_are_written_and_read() {
        assert_eq!(time_text(0.0), "0:00");
        assert_eq!(time_text(83.0), "1:23");
        assert_eq!(time_text(83.5), "1:23.5");
        assert_eq!(time_text(3723.042), "1:02:03.042");
        for (text, seconds) in [
            ("83", 83.0),
            (" 1:23 ", 83.0),
            ("1:23.5", 83.5),
            ("1:02:03", 3723.0),
            ("90:00", 5400.0),
        ] {
            assert_eq!(parse_time(text), Some(seconds), "{text}");
        }
        for text in ["", "abc", "1:75", "1:2:3:4", "-5", "1.5:00", "1::3"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
        assert_eq!(parse_time(&time_text(3723.042)), Some(3723.042));
    }

    #[test]
    fn only_ones_own_media_is_managed() {
        let mut s = State::new(Images::new(0));
        s.open_media(Media {
            id: "chmed-1".into(),
            channel_id: "chan-2".into(),
            ..Media::default()
        });
        let id = s.top().id;
        s.open_manage(id);
        assert!(matches!(s.top().kind, PageKind::Media(_)));
        assert_eq!(s.toasts.len(), 1);

        // And where the platform says the user may only read it.
        let (mut s, id) = managing();
        s.details_loaded(
            id,
            Ok(Details {
                access: "R".into(),
                ..details()
            }),
        );
        assert!(matches!(
            s.manage_page(id).unwrap().details,
            Loadable::Failed(_)
        ));
    }

    #[test]
    fn the_form_holds_the_media_and_sends_every_language() {
        let (mut s, id) = managing();
        s.details_loaded(id, Ok(details()));
        let form = &s.manage_page(id).unwrap().form;
        // The languages with a text first, then the platform's others.
        assert_eq!(form.language.values, ["en-US", "ja-JP", "de-DE"]);
        assert_eq!(
            form.language.labels,
            [
                "English (en-US) · written",
                "ja-JP · written",
                "Deutsche (de-DE)"
            ]
        );
        assert_eq!(form.language.value(), "en-US");
        assert_eq!(form.name.text(), "A video");
        assert_eq!(form.description.text(), "About it.");
        assert_eq!(form.visibility.value(), "unlisted");
        // Nothing said: the site's default. Unknown: kept as it is.
        assert_eq!(form.projection.value(), "flat");
        assert_eq!(form.stereo.value(), "sideways");

        // Retitled in English, then written in German; Japanese untouched.
        s.manage_input(Field::Name).set_text("A film ");
        s.manage_menu(Menu::Language).set_selected(Some(2));
        s.manage_language_chosen(id);
        assert_eq!(s.manage_input(Field::Name).text(), "");
        s.manage_input(Field::Name).set_text("Ein Film");
        s.manage_menu(Menu::Visibility).set_selected(Some(2));
        let changes = s.manage_mut(id).unwrap().form.changes();
        assert_eq!(
            changes,
            Changes {
                name: Translations::from([
                    ("de-DE".into(), "Ein Film".into()),
                    ("en-US".into(), "A film".into()),
                    ("ja-JP".into(), "動画".into()),
                ]),
                // No German description was written: none is sent.
                description: Translations::from([("en-US".into(), "About it.".into())]),
                visibility: "private".into(),
                audience: "all".into(),
                projection: "flat".into(),
                stereo: "sideways".into(),
            }
        );

        s.save_details(id);
        assert!(s.manage_page(id).unwrap().busy);
        s.details_saved(id, changes.clone(), Ok(()));
        let page = s.manage_page(id).unwrap();
        assert!(!page.busy);
        assert_eq!(page.details.ready().unwrap().name, changes.name);
        assert_eq!(page.details.ready().unwrap().visibility, "private");
    }

    #[test]
    fn a_media_isnt_saved_without_a_title() {
        let (mut s, id) = managing();
        s.details_loaded(
            id,
            Ok(Details {
                name: Translations::new(),
                ..details()
            }),
        );
        s.save_details(id);
        assert!(!s.manage_page(id).unwrap().busy);
        assert_eq!(s.toasts.len(), 1);
    }

    #[test]
    fn a_failed_change_is_said_and_can_be_made_again() {
        let (mut s, id) = managing();
        s.details_loaded(id, Ok(details()));
        s.save_details(id);
        let changes = s.manage_mut(id).unwrap().form.changes();
        s.details_saved(id, changes, Err(api::Error::new("No.")));
        let page = s.manage_page(id).unwrap();
        assert!(!page.busy);
        assert_eq!(page.details.ready().unwrap().visibility, "unlisted");
        assert_eq!(s.toasts.len(), 1);
    }

    #[test]
    fn a_change_of_audience_has_the_lists_that_hold_the_media_read_again() {
        let listed = |s: &mut State| {
            let home = s.pages[0].id;
            let card = Media {
                id: "chmed-1".into(),
                key: "k".into(),
                ..Media::default()
            };
            let page = api::Page {
                items: vec![card],
                pages: 1,
                total: 1,
            };
            s.videos_loaded(home, 0, Ok(page));
        };
        let held = |s: &State| match &s.pages[0].kind {
            PageKind::Feed(p) => p.videos.items.len(),
            _ => unreachable!(),
        };
        let public = || Details {
            visibility: "public".into(),
            ..details()
        };
        // For adults only from now on: whether the viewer still has it
        // listed is the platform's to say.
        let (mut s, id) = managing();
        listed(&mut s);
        s.details_loaded(id, Ok(public()));
        let mut changes = s.manage_mut(id).unwrap().form.changes();
        changes.audience = "adults".into();
        s.details_saved(id, changes, Ok(()));
        assert_eq!(held(&s), 0);

        // Another title is told to the card where it is.
        let (mut s, id) = managing();
        listed(&mut s);
        s.details_loaded(id, Ok(public()));
        let changes = s.manage_mut(id).unwrap().form.changes();
        s.details_saved(id, changes, Ok(()));
        assert_eq!(held(&s), 1);
    }

    #[test]
    fn deleting_the_media_leaves_its_pages_and_the_lists() {
        let (mut s, id) = managing();
        let home = s.pages[0].id;
        let listed = |id: &str| Media {
            id: id.into(),
            key: id.into(),
            ..Media::default()
        };
        s.videos_loaded(
            home,
            0,
            Ok(api::Page {
                items: vec![listed("chmed-1"), listed("chmed-2")],
                pages: 1,
                total: 2,
            }),
        );
        s.manage_confirm(id, Some(Confirm::Media));
        s.delete_media(id);
        // A second press while it is being deleted asks nothing more.
        s.delete_media(id);
        s.media_deleted(id, Err(api::Error::new("No.")));
        assert_eq!(s.pages.len(), 3);
        assert_eq!(s.manage_page(id).unwrap().confirm, None);

        s.delete_media(id);
        s.media_deleted(id, Ok(()));
        assert_eq!(s.pages.len(), 1);
        let PageKind::Feed(feed) = &s.top().kind else {
            unreachable!()
        };
        assert_eq!(feed.videos.items.len(), 1);
        assert_eq!(feed.videos.items[0].id, "chmed-2");
    }

    #[test]
    fn chapters_are_added_changed_moved_and_deleted() {
        let (mut s, id) = managing();
        s.set_manage_tab(id, ManageTab::Chapters);
        assert_eq!(s.manage_page(id).unwrap().chapters, Some(Loadable::Loading));
        s.chapters_loaded(id, Ok(vec![chapter("a", 10.0), chapter("c", 300.0)]));
        let ids = |s: &State| -> Vec<String> {
            let chapters = s.manage_page(id).unwrap().chapters.as_ref().unwrap();
            chapters
                .ready()
                .unwrap()
                .iter()
                .map(|c| c.id.clone())
                .collect()
        };

        // No video loaded and no time written: nowhere to add it.
        s.add_chapter(id, false);
        assert!(!s.manage_page(id).unwrap().busy);
        assert_eq!(s.toasts.len(), 1);
        s.manage_input(Field::ChapterTime).set_text("soon");
        s.add_chapter(id, false);
        assert!(!s.manage_page(id).unwrap().busy);

        s.manage_input(Field::ChapterTime).set_text("1:30");
        s.add_chapter(id, false);
        let page = s.manage_page(id).unwrap();
        assert!(page.busy && page.new_chapter.time.is_empty());
        s.chapters_changed(id, None, Ok(vec![chapter("b", 90.0)]));
        assert_eq!(ids(&s), ["a", "b", "c"]);

        // Changing one fills its fields; a new time moves it.
        s.edit_chapter(id, Some("b".into()));
        assert_eq!(s.manage_input(Field::EditedChapterTime).text(), "1:30");
        assert_eq!(s.manage_input(Field::EditedChapterName).text(), "Part b");
        s.manage_input(Field::EditedChapterTime).set_text("6:00");
        s.save_chapter(id);
        assert!(s.manage_page(id).unwrap().busy);
        s.chapters_changed(id, Some("b".into()), Ok(vec![chapter("d", 360.0)]));
        assert_eq!(ids(&s), ["a", "c", "d"]);
        assert!(s.manage_page(id).unwrap().edited_chapter.is_none());

        s.manage_confirm(id, Some(Confirm::Chapter("a".into())));
        s.delete_chapter(id, "a".into());
        s.chapters_changed(id, Some("a".into()), Ok(Vec::new()));
        assert_eq!(ids(&s), ["c", "d"]);
        assert_eq!(s.manage_page(id).unwrap().confirm, None);

        // Opened on an opening, the name is left out.
        s.edit_chapter(id, Some("c".into()));
        s.manage_menu(Menu::EditedChapterKind).set_selected(Some(1));
        let page = s.manage_page(id).unwrap();
        assert!(page.edited_chapter.as_ref().unwrap().1.unnamed());
    }

    #[test]
    fn thumbnails_are_listed_and_deleted() {
        let (mut s, id) = managing();
        s.set_manage_tab(id, ManageTab::Thumbnails);
        let preview = |id: &str| Preview {
            id: id.into(),
            ..Preview::default()
        };
        s.previews_loaded(id, Ok(vec![preview("p1"), preview("p2")]));
        // No video loaded: no picture to make one of.
        s.create_preview(id);
        assert!(!s.manage_page(id).unwrap().busy);
        assert_eq!(s.toasts.len(), 1);
        // (And no file is asked for where nothing can be sent.)
        s.upload_preview(id);
        assert!(!s.manage_page(id).unwrap().busy);

        s.manage_confirm(id, Some(Confirm::Preview("p1".into())));
        s.delete_preview(id, "p1".into());
        s.preview_deleted(id, "p1".into(), Ok(()));
        let page = s.manage_page(id).unwrap();
        let left = page.previews.as_ref().unwrap().ready().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "p2");
        assert!(!page.busy && page.confirm.is_none());
    }

    #[test]
    fn a_stream_is_given_a_title() {
        use crate::api::manage::Stream;
        let (mut s, id) = managing();
        s.set_manage_tab(id, ManageTab::Variants);
        s.variants_loaded(
            id,
            Ok(vec![Variant {
                id: "v1".into(),
                streams: vec![Stream {
                    id: "s1".into(),
                    kind: "audio".into(),
                    title: "Old".into(),
                    ..Stream::default()
                }],
                ..Variant::default()
            }]),
        );
        // One that isn't there isn't edited.
        s.edit_stream(id, Some(("v1".into(), "s9".into())));
        assert!(s.manage_page(id).unwrap().edited_stream.is_none());
        s.edit_stream(id, Some(("v1".into(), "s1".into())));
        assert_eq!(s.manage_input(Field::StreamTitle).text(), "Old");
        s.manage_input(Field::StreamTitle).set_text(" Commentary ");
        s.save_stream(id);
        assert!(s.manage_page(id).unwrap().busy);
        s.stream_renamed(id, "s1".into(), "Commentary".into(), Ok(()));
        let page = s.manage_page(id).unwrap();
        let variants = page.variants.as_ref().unwrap().ready().unwrap();
        assert_eq!(variants[0].streams[0].title, "Commentary");
        assert!(page.edited_stream.is_none() && !page.busy);
    }

    #[test]
    fn a_media_being_prepared_waits_and_plays_when_ready() {
        let mut s = State::new(Images::new(0));
        let preparing = Media {
            id: "chmed-1".into(),
            key: "k".into(),
            status: "preparing".into(),
            ..Media::default()
        };
        assert!(preparing.not_ready() && preparing.preparing());
        assert!(!Media::default().not_ready());
        s.open_media(preparing.clone());
        let id = s.top().id;
        s.media_loaded(id, Ok(preparing.clone()));
        let page = s.media_page(id).unwrap();
        assert!(page.preparing.waited);
        assert_eq!(page.preparing.refreshes, 1);
        // Asked about again: once more.
        s.media_loaded(id, Ok(preparing.clone()));
        assert_eq!(s.media_page(id).unwrap().preparing.refreshes, 2);
        s.media_loaded(
            id,
            Ok(Media {
                status: "valid".into(),
                ..preparing
            }),
        );
        assert!(!s.media_page(id).unwrap().preparing.waited);
    }

    // ---- From the owner's list --------------------------------------------

    /// The page of `chan-1` on all of its videos, two of them listed, and
    /// its id.
    fn listing() -> (State, u64) {
        let mut s = State::new(Images::new(0));
        s.mine = Loadable::Ready(vec![Channel {
            id: "chan-1".into(),
            key: "mine".into(),
            ..Channel::default()
        }]);
        s.manage_channel("mine");
        let id = s.top().id;
        if let Some(PageKind::Channel(p)) = s.page_mut(id).map(|p| &mut p.kind) {
            p.channel = Loadable::Ready(Channel {
                id: "chan-1".into(),
                key: "mine".into(),
                ..Channel::default()
            });
        }
        let page = api::Page {
            items: vec![listed("chmed-1"), listed("chmed-2")],
            pages: 1,
            total: 2,
        };
        s.all_loaded(id, 0, Ok(page));
        (s, id)
    }

    fn listed(id: &str) -> Media {
        Media {
            id: id.into(),
            channel_id: "chan-1".into(),
            key: id.into(),
            name: format!("Video {id}"),
            ..Media::default()
        }
    }

    fn owner(s: &State, id: u64) -> &crate::app::Owner {
        match s.pages.iter().find(|p| p.id == id).map(|p| &p.kind) {
            Some(PageKind::Channel(p)) => &p.owner,
            _ => panic!("no such channel page"),
        }
    }

    #[test]
    fn a_video_is_deleted_from_the_owners_list_once_confirmed() {
        let (mut s, id) = listing();
        // Nothing asked, nothing deleted.
        s.delete_listed(id);
        assert!(!owner(&s, id).removing);
        s.ask_delete_listed(id, Some(listed("chmed-1")));
        s.ask_delete_listed(id, None);
        assert!(owner(&s, id).deleting.is_none());

        s.ask_delete_listed(id, Some(listed("chmed-1")));
        s.delete_listed(id);
        assert!(owner(&s, id).removing);
        // While it is being deleted the question stays as it is.
        s.ask_delete_listed(id, None);
        assert!(owner(&s, id).deleting.is_some());
        s.listed_deleted(id, "chmed-1", Err(api::Error::new("No.")));
        assert!(owner(&s, id).deleting.is_some() && !owner(&s, id).removing);
        assert_eq!(owner(&s, id).all.items.len(), 2);

        // Its own page, open under another, closes with it.
        s.open_media(listed("chmed-1"));
        s.open_media(listed("chmed-2"));
        s.delete_listed(id);
        s.listed_deleted(id, "chmed-1", Ok(()));
        assert!(owner(&s, id).deleting.is_none());
        let left: Vec<&str> = owner(&s, id)
            .all
            .items
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(left, ["chmed-2"]);
        assert_eq!(owner(&s, id).all.total, 1);
        assert_eq!(s.pages.len(), 3);
        assert!(matches!(&s.top().kind, PageKind::Media(p) if p.key == "chmed-2"));

        // Somebody else's channel page asks nothing.
        s.mine = Loadable::Ready(Vec::new());
        s.ask_delete_listed(id, Some(listed("chmed-2")));
        assert!(owner(&s, id).deleting.is_none());
    }

    #[test]
    fn a_video_of_the_list_is_managed_over_its_own_page() {
        let (mut s, id) = listing();
        s.manage_media(listed("chmed-2"));
        let page = s.top().id;
        let manage = s.manage_page(page).expect("the manage page");
        assert_eq!(manage.media_id, "chmed-2");
        assert!(s.manage_source(manage).is_some());
        assert_eq!(s.pages.len(), 4);
        // Deleted from there, the list it came from holds it no more.
        s.manage_confirm(page, Some(Confirm::Media));
        s.delete_media(page);
        s.media_deleted(page, Ok(()));
        assert_eq!(s.top().id, id);
        assert_eq!(owner(&s, id).all.items.len(), 1);
    }

    #[test]
    fn a_video_not_ready_is_said_so_in_the_same_words_everywhere() {
        let of = |status: &str| Media {
            status: status.into(),
            ..Media::default()
        };
        assert_eq!(of("valid").not_ready_words(), None);
        assert_eq!(of("").not_ready_words(), None);
        let title = |status: &str| of(status).not_ready_words().map(|w| w.0);
        assert_eq!(title("preparing"), Some("This video is being prepared"));
        assert_eq!(title("deleted"), Some("This video has been deleted"));
        assert_eq!(title("processing"), Some("This video is not ready yet"));
    }
}
