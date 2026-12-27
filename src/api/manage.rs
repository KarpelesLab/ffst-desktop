//! What the owner of a media does to it: its title and who sees it, its
//! thumbnails, its chapters, and what the platform made of the file.
//!
//! The requests are the ones the site's owner tabs make, in the shapes it
//! sends them.

use std::collections::BTreeMap;
use std::collections::HashMap;

use super::*;

/// A text in every language it is written in, by language (`en-US`).
pub type Translations = BTreeMap<String, String>;

/// How many of a media's thumbnails, chapters or streams are asked for at
/// once: more than any has (the platform's own page is 20).
const ALL: u32 = 100;

/// The values the site offers for each choice of the edit form, and what it
/// calls them. The first of each is what a media without one is taken for.
pub const VISIBILITIES: [(&str, &str); 3] = [
    ("public", "Public"),
    ("unlisted", "Unlisted"),
    ("private", "Private"),
];
pub const AUDIENCES: [(&str, &str); 3] = [("all", "All"), ("kids", "Kids"), ("adults", "Adults")];
pub const PROJECTIONS: [(&str, &str); 3] = [
    ("flat", "Flat"),
    ("equirectangular", "Equirectangular (360°)"),
    ("cubemap", "Cubemap"),
];
pub const STEREOS: [(&str, &str); 3] = [
    ("mono", "Mono"),
    ("top_bottom", "Top / Bottom"),
    ("left_right", "Left / Right"),
];
/// What a chapter can be. Openings and endings mark a part to skip, and
/// have no name.
pub const CHAPTER_TYPES: [(&str, &str); 9] = [
    ("content", "Content"),
    ("opening", "Opening"),
    ("ending", "Ending"),
    ("ads", "Advertisement"),
    ("sponsor", "Sponsor"),
    ("self_promo", "Self Promotion"),
    ("prev_ep_summary", "Previous Episode Summary"),
    ("next_ep_summary", "Next Episode Summary"),
    ("intro_logo", "Intro Logo"),
];

/// Whether chapters of this type go without a name.
pub fn unnamed_chapter(kind: &str) -> bool {
    matches!(kind, "opening" | "ending")
}

/// A language the platform has texts in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Language {
    /// `en-US`.
    pub code: String,
    /// As its speakers call it.
    pub name: String,
}

/// A media as its owner sees it: what the edit form holds and the details
/// the platform keeps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub id: String,
    pub channel_id: String,
    pub key: String,
    /// `valid` once it can be played (see [`Media::not_ready`]).
    pub status: String,
    pub visibility: String,
    pub audience: String,
    pub projection: String,
    pub stereo: String,
    /// The title and the description, in each language they have.
    pub name: Translations,
    pub description: Translations,
    /// The languages a text can be written in (none: the platform didn't
    /// say).
    pub languages: Vec<Language>,
    pub width: u32,
    pub height: u32,
    /// Seconds.
    pub duration: f64,
    pub views: u64,
    /// Unix times; 0 for never.
    pub created: i64,
    pub published: i64,
    pub license: String,
    pub comments: String,
    pub region: String,
    pub short_link: Option<String>,
    /// The thumbnail the media shows: the first.
    pub default_preview: Option<String>,
    /// What the user may do to it, as the platform says: `R` to read, `W`,
    /// `A` or `O` to change it.
    pub access: String,
}

/// What the edit form sends.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub name: Translations,
    pub description: Translations,
    pub visibility: String,
    pub audience: String,
    pub projection: String,
    pub stereo: String,
}

/// A thumbnail of a media.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preview {
    /// `Channel_Media_Preview__`.
    pub id: String,
    pub picture: Option<String>,
    /// `1920x1080`.
    pub size: String,
    /// Unix time.
    pub created: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chapter {
    /// `Channel_Media_Chapter__`.
    pub id: String,
    /// One of [`CHAPTER_TYPES`].
    pub kind: String,
    /// Where it starts, in seconds.
    pub position: f64,
    pub name: String,
}

/// A version of a media: the files it was made from and the streams the
/// platform encoded from them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Variant {
    /// `Channel_Media_Variant__`.
    pub id: String,
    /// Unix time.
    pub created: i64,
    pub sources: Vec<Source>,
    pub streams: Vec<Stream>,
}

/// A file a variant was made from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    pub filename: String,
    pub blocked: bool,
}

/// A stream of a variant: a picture track, a sound track, subtitles, the
/// seek bar's sprites.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stream {
    /// `Channel_Media_Variant_Stream__`.
    pub id: String,
    /// `video`, `audio`, `subs`, `sprite`…
    pub kind: String,
    /// What it is encoded as: `h264`, `aac`.
    pub param: String,
    pub title: String,
    pub key: String,
    pub language: String,
    pub enabled: bool,
}

impl Stream {
    /// What it is listed as: its title, else its key.
    pub fn label(&self) -> &str {
        [&self.title, &self.key]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or("Untitled", String::as_str)
    }
}

impl Api {
    fn patch(&self, path: &str, params: Value) -> Result<Response> {
        Ok(self.client.do_request(path, "PATCH", params)?)
    }

    fn delete(&self, path: &str) -> Result<Response> {
        Ok(self.client.do_request(path, "DELETE", json!({}))?)
    }

    /// A media as its owner edits it: with its texts in every language,
    /// and the languages there are.
    pub fn media_details(&self, channel_id: &str, media_id: &str) -> Result<Details> {
        let r = self.get(&format!("Channel/{channel_id}/Media/{media_id}"), json!({}))?;
        let data = r.data.as_ref().unwrap_or(&Value::Null);
        let mut media = details(data, r.access.as_ref());
        // The media itself comes with its texts in one language only.
        for (key, into) in [
            ("Name_Text__", &mut media.name),
            ("Description_Text__", &mut media.description),
        ] {
            if let Some(id) = optional(data, key) {
                let r = self.get(&format!("Text/{id}"), json!({}))?;
                *into = translations(r.data.as_ref().unwrap_or(&Value::Null));
            }
        }
        // Without them, the texts are edited in the languages they have.
        media.languages = self
            .get("Language", json!({}))
            .map(|r| list(r.data.as_ref(), language))
            .unwrap_or_default();
        Ok(media)
    }

    /// Change what the edit form holds.
    pub fn update_media(&self, channel_id: &str, media_id: &str, to: &Changes) -> Result<()> {
        self.patch(
            &format!("Channel/{channel_id}/Media/{media_id}"),
            changes(to),
        )?;
        Ok(())
    }

    pub fn delete_media(&self, channel_id: &str, media_id: &str) -> Result<()> {
        self.delete(&format!("Channel/{channel_id}/Media/{media_id}"))?;
        Ok(())
    }

    /// A media's thumbnails; the first is the one it shows.
    pub fn previews(&self, channel_id: &str, media_id: &str) -> Result<Vec<Preview>> {
        let r = self.get(
            &format!("Channel/{channel_id}/Media/{media_id}/Preview"),
            json!({ "image_variation": THUMBNAIL, "results_per_page": ALL }),
        )?;
        Ok(list(r.data.as_ref(), preview))
    }

    /// Make a thumbnail of the picture at `seconds` into the video.
    pub fn create_preview(&self, media_id: &str, seconds: f64) -> Result<()> {
        self.post(
            &format!("Channel/Media/{media_id}/Preview:createFromTimestamp"),
            json!({ "timestamp": seconds }),
        )?;
        Ok(())
    }

    /// Make a thumbnail of a picture file.
    pub fn upload_preview(
        &self,
        channel_id: &str,
        media_id: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let kind = picture_type(filename)
            .ok_or_else(|| Error::new("A thumbnail is a JPEG, PNG, WebP or GIF picture."))?;
        let params = HashMap::from([
            ("filename".to_owned(), json!(filename)),
            ("type".to_owned(), json!(kind)),
        ]);
        klbfw::upload::upload(
            &self.client,
            &format!("Channel/{channel_id}/Media/{media_id}/Preview:upload"),
            "POST",
            params,
            std::io::Cursor::new(bytes),
            kind,
            None,
        )?;
        Ok(())
    }

    pub fn delete_preview(&self, preview_id: &str) -> Result<()> {
        self.delete(&format!("Channel/Media/Preview/{preview_id}"))?;
        Ok(())
    }

    /// A media's chapters, in the video's order.
    pub fn chapters(&self, channel_id: &str, media_id: &str) -> Result<Vec<Chapter>> {
        let r = self.get(
            &format!("Channel/{channel_id}/Media/{media_id}/Chapter"),
            json!({ "results_per_page": ALL }),
        )?;
        let mut chapters = list(r.data.as_ref(), chapter);
        chapters.sort_by(|a, b| a.position.total_cmp(&b.position));
        Ok(chapters)
    }

    /// Start a chapter at `position` seconds.
    pub fn add_chapter(
        &self,
        channel_id: &str,
        media_id: &str,
        kind: &str,
        position: f64,
        name: &str,
    ) -> Result<Chapter> {
        let r = self.post(
            &format!("Channel/{channel_id}/Media/{media_id}/Chapter"),
            json!({ "Type": kind, "Position": position, "Name": name }),
        )?;
        Ok(chapter(r.data.as_ref().unwrap_or(&Value::Null)))
    }

    /// Change what a chapter is and what it is called.
    pub fn update_chapter(
        &self,
        channel_id: &str,
        media_id: &str,
        chapter_id: &str,
        kind: &str,
        name: &str,
    ) -> Result<()> {
        self.patch(
            &format!("Channel/{channel_id}/Media/{media_id}/Chapter/{chapter_id}"),
            json!({ "Type": kind, "Name": name }),
        )?;
        Ok(())
    }

    pub fn delete_chapter(&self, channel_id: &str, media_id: &str, chapter_id: &str) -> Result<()> {
        self.delete(&format!(
            "Channel/{channel_id}/Media/{media_id}/Chapter/{chapter_id}"
        ))?;
        Ok(())
    }

    /// A media's variants, each with its files and its streams.
    pub fn variants(&self, channel_id: &str, media_id: &str) -> Result<Vec<Variant>> {
        let base = format!("Channel/{channel_id}/Media/{media_id}/Variant");
        let r = self.get(&base, json!({ "results_per_page": ALL }))?;
        let mut variants = list(r.data.as_ref(), variant);
        for variant in &mut variants {
            let all = json!({ "results_per_page": ALL });
            let r = self.get(&format!("{base}/{}/Source", variant.id), all.clone())?;
            variant.sources = list(r.data.as_ref(), source);
            let r = self.get(&format!("{base}/{}/Stream", variant.id), all)?;
            variant.streams = list(r.data.as_ref(), stream);
        }
        Ok(variants)
    }

    /// Give a stream a title (an empty one takes it away).
    pub fn rename_stream(
        &self,
        channel_id: &str,
        media_id: &str,
        variant_id: &str,
        stream_id: &str,
        title: &str,
    ) -> Result<()> {
        let title = Some(title.trim()).filter(|t| !t.is_empty());
        self.patch(
            &format!(
                "Channel/{channel_id}/Media/{media_id}/Variant/{variant_id}/Stream/{stream_id}"
            ),
            json!({ "Title": title }),
        )?;
        Ok(())
    }
}

/// The type of a picture file the platform makes thumbnails of, by its
/// name.
fn picture_type(filename: &str) -> Option<&'static str> {
    let (_, extension) = filename.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    })
}

fn details(v: &Value, access: Option<&Value>) -> Details {
    let id = text(v, "Channel_Media__");
    let access = access.map(|a| text(&a[id.as_str()], "available"));
    Details {
        channel_id: text(v, "Channel__"),
        key: text(v, "Key"),
        status: text(v, "Status"),
        visibility: text(v, "Visibility"),
        audience: text(v, "Audience"),
        projection: text(v, "Projection"),
        stereo: text(v, "Stereo"),
        name: Translations::new(),
        description: Translations::new(),
        languages: Vec::new(),
        width: count(&v["Width"]) as u32,
        height: count(&v["Height"]) as u32,
        duration: number(&v["Duration"]),
        views: count(&v["Views"]),
        created: unix(&v["Created"]),
        published: unix(&v["Published"]),
        license: text(v, "License"),
        comments: text(v, "Comments_Flag"),
        region: text(v, "Region_Restriction"),
        short_link: optional(v, "ShortLink"),
        default_preview: optional(&v["Preview"][0], "Channel_Media_Preview__"),
        access: access.unwrap_or_default(),
        id,
    }
}

/// A `Text` object's values, by language.
fn translations(v: &Value) -> Translations {
    v["Values"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(language, value)| Some((language.clone(), value.as_str()?.to_owned())))
        .collect()
}

fn language(v: &Value) -> Language {
    Language {
        code: text(v, "Language__"),
        name: text(v, "Local_Name"),
    }
}

fn changes(to: &Changes) -> Value {
    json!({
        "Name": to.name,
        "Description": to.description,
        "Audience": to.audience,
        "Visibility": to.visibility,
        "Projection": to.projection,
        "Stereo": to.stereo,
    })
}

fn preview(v: &Value) -> Preview {
    let picture = &v["Media"];
    Preview {
        id: text(v, "Channel_Media_Preview__"),
        picture: optional(&picture["Variation"], "thumbnail")
            .or_else(|| optional(picture, "thumbnail"))
            .or_else(|| optional(picture, "Url")),
        size: text(v, "Size"),
        created: unix(&v["Created"]),
    }
}

fn chapter(v: &Value) -> Chapter {
    Chapter {
        id: text(v, "Channel_Media_Chapter__"),
        kind: text(v, "Type"),
        position: number(&v["Position"]),
        name: text(v, "Name"),
    }
}

fn variant(v: &Value) -> Variant {
    Variant {
        id: text(v, "Channel_Media_Variant__"),
        created: unix(&v["Created"]),
        sources: Vec::new(),
        streams: Vec::new(),
    }
}

fn source(v: &Value) -> Source {
    Source {
        filename: text(v, "Filename"),
        blocked: v["Blocked"].as_str() == Some("Y"),
    }
}

fn stream(v: &Value) -> Stream {
    Stream {
        id: text(v, "Channel_Media_Variant_Stream__"),
        kind: text(v, "Type"),
        param: text(v, "Param"),
        title: text(v, "Title"),
        key: text(v, "Key"),
        language: text(v, "Language__"),
        enabled: v["Enabled"].as_str() == Some("Y"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A media as `Channel/{channel}/Media/{media}` sends it, with the
    /// answer's `access` beside it.
    #[test]
    fn details_read_what_the_edit_form_holds() {
        let v = json!({
            "Channel_Media__": "chmed-1", "Channel__": "chan-1", "Key": "Cy1R0b",
            "Name_Text__": "text-1", "Description_Text__": "text-2",
            "Visibility": "unlisted", "Audience": "all", "AI": "unknown",
            "Comments_Flag": "enabled", "License": "private",
            "Width": "1920", "Height": "1080", "Status": "preparing",
            "Views": "122", "Duration": "228.345011", "Region_Restriction": "*",
            "Created": {"unix": 1791820318}, "Published": {"unix": 1791820790},
            "Projection": "flat", "Stereo": "mono", "Name": "A video", "Description": null,
            "Preview": [{"Channel_Media_Preview__": "chmpr-1"}],
            "ShortLink": "https://tik.jp/aTLwF",
        });
        let access = json!({
            "chan-1": {"required": "R", "available": "O"},
            "chmed-1": {"required": "R", "available": "W"},
        });
        let d = details(&v, Some(&access));
        assert_eq!(
            (d.id.as_str(), d.channel_id.as_str()),
            ("chmed-1", "chan-1")
        );
        assert_eq!(
            [
                &d.status,
                &d.visibility,
                &d.audience,
                &d.projection,
                &d.stereo
            ],
            ["preparing", "unlisted", "all", "flat", "mono"]
        );
        assert_eq!((d.width, d.height, d.views), (1920, 1080, 122));
        assert_eq!((d.created, d.published), (1791820318, 1791820790));
        assert_eq!(d.default_preview.as_deref(), Some("chmpr-1"));
        assert_eq!(d.access, "W");
        assert_eq!((d.comments.as_str(), d.region.as_str()), ("enabled", "*"));
        // Nothing said about access: none is claimed.
        assert_eq!(details(&v, None).access, "");
    }

    #[test]
    fn a_texts_values_are_read_by_language() {
        let t = translations(&json!({
            "Text__": "text-1", "Key": "Name",
            "Values": {"en-US": "A video", "ja-JP": "動画", "xx": null},
        }));
        assert_eq!(t.len(), 2);
        assert_eq!(t["ja-JP"], "動画");
        // A text without values (or no text at all) has none.
        assert!(translations(&json!({"Values": []})).is_empty());
        assert!(translations(&Value::Null).is_empty());

        let l = language(&json!({"Language__": "de-DE", "Local_Name": "Deutsche"}));
        assert_eq!((l.code.as_str(), l.name.as_str()), ("de-DE", "Deutsche"));
    }

    /// The edit form's request, as the site's `MediaEditTab` sends it.
    #[test]
    fn changes_are_sent_as_the_site_sends_them() {
        let to = Changes {
            name: Translations::from([("en-US".into(), "A video".into())]),
            description: Translations::new(),
            visibility: "private".into(),
            audience: "adults".into(),
            projection: "flat".into(),
            stereo: "mono".into(),
        };
        assert_eq!(
            changes(&to),
            json!({
                "Name": {"en-US": "A video"},
                "Description": {},
                "Audience": "adults",
                "Visibility": "private",
                "Projection": "flat",
                "Stereo": "mono",
            })
        );
    }

    /// A thumbnail as `…/Preview` lists it when asked for a variation.
    #[test]
    fn previews_take_the_smallest_picture_there_is() {
        let v = json!({
            "Channel_Media_Preview__": "chmpr-1", "Type": "thumbnail", "Size": "1920x1080",
            "Filename": "a.jpg", "Source": "manual", "Created": {"unix": 1791820479},
            "Media": {"Url": "https://x/full", "thumbnail": "https://x/t",
                "Variation": {"thumbnail": "https://x/v"}},
        });
        let p = preview(&v);
        assert_eq!(p.id, "chmpr-1");
        assert_eq!(p.picture.as_deref(), Some("https://x/v"));
        assert_eq!((p.size.as_str(), p.created), ("1920x1080", 1791820479));
        let p = preview(&json!({"Media": {"Url": "https://x/full"}}));
        assert_eq!(p.picture.as_deref(), Some("https://x/full"));
        assert_eq!(preview(&json!({})).picture, None);
    }

    #[test]
    fn chapters_read_their_position_as_a_number_or_a_string() {
        let c = chapter(&json!({
            "Channel_Media_Chapter__": "chmch-1", "Type": "opening",
            "Position": "12.5", "Name": null,
        }));
        assert_eq!((c.id.as_str(), c.kind.as_str()), ("chmch-1", "opening"));
        assert_eq!((c.position, c.name.as_str()), (12.5, ""));
        assert_eq!(
            chapter(&json!({"Position": 90, "Name": "Part 2"})).position,
            90.0
        );
        assert!(unnamed_chapter("ending") && !unnamed_chapter("content"));
    }

    /// A variant's files and streams as `…/Variant/{id}/Source` and
    /// `…/Stream` list them.
    #[test]
    fn variants_sources_and_streams() {
        let v = variant(&json!({
            "Channel_Media_Variant__": "chmva-1", "Created": {"unix": 1791820318},
        }));
        assert_eq!((v.id.as_str(), v.created), ("chmva-1", 1791820318));
        let s = source(&json!({"Filename": "a.mp4", "Blocked": "N"}));
        assert_eq!((s.filename.as_str(), s.blocked), ("a.mp4", false));
        assert!(source(&json!({"Blocked": "Y"})).blocked);

        let video = stream(&json!({
            "Channel_Media_Variant_Stream__": "chmvs-1", "Language__": null,
            "Type": "video", "Param": "h264", "Enabled": "Y", "Key": "0", "Title": null,
        }));
        assert_eq!(video.label(), "0");
        assert!(video.enabled && video.language.is_empty());
        assert_eq!(
            (video.kind.as_str(), video.param.as_str()),
            ("video", "h264")
        );
        let sprite = stream(&json!({"Type": "sprite", "Enabled": "N", "Key": null}));
        assert_eq!(sprite.label(), "Untitled");
        assert!(!sprite.enabled);
        let named = stream(&json!({"Title": "Commentary", "Key": "2", "Language__": "en-US"}));
        assert_eq!(
            (named.label(), named.language.as_str()),
            ("Commentary", "en-US")
        );
    }

    #[test]
    fn pictures_are_told_by_their_name() {
        assert_eq!(picture_type("Cover.JPG"), Some("image/jpeg"));
        assert_eq!(picture_type("a.b.webp"), Some("image/webp"));
        assert_eq!(picture_type("notes.txt"), None);
        assert_eq!(picture_type("png"), None);
    }
}
