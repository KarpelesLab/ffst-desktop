//! What the owner of a channel asks the platform: all of its media, and
//! changes to the channel itself. The calls and what they send are the
//! site's (its "My channels" page and the owner's tabs of a channel's).

use std::collections::HashMap;
use std::io::Cursor;

use klbfw::json;
use serde_json::Value;

use super::{
    Api, Channel, Error, Media, Page, Result, THUMBNAIL, channel, media, optional, page_of,
};

/// How many media a page of an owner's listing holds: what the site asks
/// for.
const OWNER_PAGE_SIZE: u32 = 50;

/// A channel's banner, as the site asks for it to show it.
pub(super) const BANNER: &str = "scale_crop=750x250&format=webp&alias=banner_preview";
/// What a banner is cropped to, height over width.
pub const BANNER_ASPECT: f64 = 250.0 / 750.0;

/// Where a channel's banner is, if it has one: among its resources, in
/// the size asked for, else as it was uploaded.
pub(super) fn banner(channel: &Value) -> Option<String> {
    let resources = channel["Resources"].as_array()?;
    let image = &resources.iter().find(|r| r["Type"] == "banner")?["Image"];
    optional(&image["Variation"], "banner_preview").or_else(|| optional(image, "Url"))
}

/// Which of a channel's media its owner lists, by whether a playlist holds
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InPlaylist {
    #[default]
    Any,
    Yes,
    No,
}

impl InPlaylist {
    pub const ALL: [InPlaylist; 3] = [InPlaylist::Any, InPlaylist::Yes, InPlaylist::No];

    pub fn label(self) -> &'static str {
        match self {
            InPlaylist::Any => "All",
            InPlaylist::Yes => "In a playlist",
            InPlaylist::No => "Not in a playlist",
        }
    }
}

/// A picture of a channel its owner can replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    Icon,
    Banner,
}

impl Picture {
    /// What the platform calls it.
    fn resource(self) -> &'static str {
        match self {
            Picture::Icon => "icon",
            Picture::Banner => "banner",
        }
    }

    /// The only size the site takes for it, in pixels.
    pub fn size(self) -> (u32, u32) {
        match self {
            Picture::Icon => (512, 512),
            Picture::Banner => (1500, 500),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Picture::Icon => "icon",
            Picture::Banner => "banner",
        }
    }
}

impl Media {
    /// Who can see it, in a word: `Public`, `Unlisted`, `Private`. Empty
    /// where the platform didn't say.
    pub fn visibility_label(&self) -> String {
        match self.visibility.as_str() {
            "public" => "Public".into(),
            "unlisted" => "Unlisted".into(),
            "private" => "Private".into(),
            other => other.to_owned(),
        }
    }
}

/// What the type of a picture file is, from how it starts: the kinds the
/// site takes for a channel's pictures.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// What asks for a page of all of a channel's media.
fn all_media_params(filter: InPlaylist, page: u32) -> Value {
    let mut params = json!({
        "_expand": "/Channel,/Likes,/Comments",
        "image_variation": THUMBNAIL,
        "page_no": page,
        "results_per_page": OWNER_PAGE_SIZE,
    });
    match filter {
        InPlaylist::Any => {}
        InPlaylist::Yes => params["Playlists"] = json!({ "$gt": 0 }),
        InPlaylist::No => params["Playlists"] = json!("0"),
    }
    params
}

impl Api {
    /// A page of all of a channel's media, as its owner sees them: private
    /// and unlisted ones, and those not ready yet, included.
    pub fn all_media(
        &self,
        channel_id: &str,
        filter: InPlaylist,
        page: u32,
    ) -> Result<Page<Media>> {
        let r = self.get(
            &format!("Channel/{channel_id}/Media"),
            all_media_params(filter, page),
        )?;
        let items = r.data.as_ref().and_then(Value::as_array);
        Ok(page_of(&r, items.map(Vec::as_slice), media))
    }

    /// Make a channel for the signed-in user.
    pub fn create_channel(&self, name: &str) -> Result<Channel> {
        let r = self.post("Channel", json!({ "Name": name }))?;
        Ok(channel(r.data.as_ref().unwrap_or(&Value::Null)))
    }

    /// Delete a channel, with all it holds.
    pub fn delete_channel(&self, channel_id: &str) -> Result<()> {
        self.client
            .do_request(&format!("Channel/{channel_id}"), "DELETE", json!({}))?;
        Ok(())
    }

    pub fn rename_channel(&self, channel_id: &str, name: &str) -> Result<()> {
        let path = format!("Channel/{channel_id}");
        self.client
            .do_request(&path, "PATCH", json!({ "Name": name }))?;
        Ok(())
    }

    /// Replace a picture of a channel with the picture file `bytes`, named
    /// `file_name`. Its kind and size are for the caller to have checked
    /// ([`picture_type`], [`Picture::size`]).
    pub fn set_channel_picture(
        &self,
        channel_id: &str,
        picture: Picture,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let kind = picture_type(&bytes)
            .ok_or_else(|| Error::new("That file isn't a PNG, JPEG or WebP picture."))?;
        // What the site's uploader says of a file, beside which picture it
        // is for (the uploader adds the size itself).
        let params = HashMap::from([
            ("resource".to_owned(), json!(picture.resource())),
            ("filename".to_owned(), json!(file_name)),
            ("type".to_owned(), json!(kind)),
        ]);
        klbfw::upload(
            &self.client,
            &format!("Channel/{channel_id}:setResource"),
            "POST",
            params,
            Cursor::new(bytes),
            kind,
            None,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of `Channel/{id}/Media` as the site reads it for an owner: the
    /// media itself, with who can see it and whether it is ready.
    #[test]
    fn an_owners_media_says_who_sees_it_and_whether_it_is_ready() {
        let m = media(&json!({
            "Channel_Media__": "chmed-1", "Channel__": "chan-1", "Key": "k1",
            "Name": "Draft", "Visibility": "private", "Status": "processing",
            "Views": "0", "Playlists": "0", "Duration": "0",
            "Created": {"unix": 1791820318, "unixms": "1791820318545"},
            "Preview": [],
            "Likes": {"Like_Count": 0, "Liked": null},
            "Comments": {"Comment_Count": 0, "Key": "chmed-1.x"},
            "Channel": {"Channel__": "chan-1", "Key": "mine", "Name": "Mine"},
        }));
        assert_eq!(m.visibility_label(), "Private");
        assert!(m.not_ready());
        // Never published: listed by when it was made.
        assert_eq!(m.published, 1791820318);
        assert_eq!(m.channel.as_ref().unwrap().key, "mine");

        let m = media(&json!({"Key": "k2", "Visibility": "unlisted", "Status": "valid"}));
        assert_eq!(m.visibility_label(), "Unlisted");
        assert!(!m.not_ready());
        // A listing that doesn't say stays silent.
        let m = media(&json!({"Key": "k3"}));
        assert_eq!(m.visibility_label(), "");
        assert!(!m.not_ready());
    }

    /// A channel as `GET Channel` lists the user's own.
    #[test]
    fn a_channel_of_ones_own_has_its_date() {
        let c = channel(&json!({
            "Channel__": "chan-1", "Key": "mine", "Name": "Mine",
            "Visibility": "unlisted", "Description": null,
            "Created": {"unix": 1759389828, "unixms": "1759389828622"},
            "Likes": {"Like_Count": 1, "Liked": null},
            "Follows": {"Follow_Count": 4, "Followed": null},
        }));
        assert_eq!((c.id.as_str(), c.key.as_str()), ("chan-1", "mine"));
        assert_eq!(c.created, 1759389828);
        assert_eq!(channel(&json!({"Key": "k"})).created, 0);
    }

    /// The resources of a channel as `GET Channel/VP-NET` answers them
    /// (its icon, read live), with a banner in the same shape.
    #[test]
    fn a_channels_banner_is_among_its_resources() {
        let resource = |kind: &str, image: Value| json!({ "Type": kind, "Image": image });
        let icon = resource(
            "icon",
            json!({
                "Url": "https://static/icon",
                "Variation": { "banner_preview": "https://static/icon-750" },
            }),
        );
        let sized = json!({
            "Url": "https://static/banner",
            "banner_preview": "https://static/banner-750",
            "Variation": { "banner_preview": "https://static/banner-750" },
        });
        let c = channel(&json!({ "Resources": [icon.clone(), resource("banner", sized)] }));
        assert_eq!(c.banner.as_deref(), Some("https://static/banner-750"));
        // Not asked for in a size: as it was uploaded.
        let whole = resource("banner", json!({ "Url": "https://static/banner" }));
        let c = channel(&json!({ "Resources": [icon.clone(), whole] }));
        assert_eq!(c.banner.as_deref(), Some("https://static/banner"));
        assert_eq!(channel(&json!({ "Resources": [icon] })).banner, None);
        assert_eq!(channel(&json!({ "Key": "k" })).banner, None);
    }

    /// The `access` of an answer, as the site reads it for a channel and
    /// for a media.
    #[test]
    fn the_platform_says_who_may_change_what() {
        let access =
            |available: &str| json!({ "chan-1": { "required": "R", "available": available } });
        for (available, may) in [
            ("R", false),
            ("W", true),
            ("A", true),
            ("O", true),
            ("", false),
        ] {
            assert_eq!(
                super::super::may_change(Some(&access(available)), "chan-1"),
                may
            );
        }
        // Said of another object, or of none, or not said.
        assert!(!super::super::may_change(Some(&access("O")), "chan-2"));
        assert!(!super::super::may_change(
            Some(&json!({ "": { "available": "O" } })),
            ""
        ));
        assert!(!super::super::may_change(None, "chan-1"));
    }

    #[test]
    fn all_media_are_asked_for_as_the_site_does() {
        let any = all_media_params(InPlaylist::Any, 2);
        assert_eq!(
            any,
            json!({
                "_expand": "/Channel,/Likes,/Comments",
                "image_variation": "scale_crop=358x180&format=png&alias=thumbnail",
                "page_no": 2,
                "results_per_page": 50,
            })
        );
        assert_eq!(
            all_media_params(InPlaylist::Yes, 1)["Playlists"],
            json!({"$gt": 0})
        );
        assert_eq!(all_media_params(InPlaylist::No, 1)["Playlists"], json!("0"));
    }

    #[test]
    fn a_picture_file_is_known_by_how_it_starts() {
        assert_eq!(picture_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(picture_type(b"\xff\xd8\xff\xe0JFIF"), Some("image/jpeg"));
        assert_eq!(picture_type(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(picture_type(b"GIF89a"), None);
        assert_eq!(picture_type(b""), None);
        assert_eq!(Picture::Icon.size(), (512, 512));
        assert_eq!(Picture::Banner.size(), (1500, 500));
    }
}
