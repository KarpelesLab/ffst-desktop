//! Playlists: what one holds, in its order, and what its owner does to it.
//!
//! The changes are sent as the site sends them: each is built by a function
//! here ([`create`], [`move_item`], …) that says the method, the path and
//! the parameters, which the tests check, and sent by a method of [`Api`].

use klbfw::json;
use serde_json::{Map, Value};

use super::{
    Api, COVER, Media, Page, Playlist, Result, THUMBNAIL, count, list, media, optional, page_of,
    playlist, text,
};

/// How many items of a playlist, or videos of a channel, are asked for at
/// a time.
const PER_PAGE: u32 = 100;
/// No playlist is read past this many pages, whatever the platform says
/// there are.
const MOST_PAGES: u32 = 200;
/// How many of a channel's playlists its page asks for at a time, as the
/// site does.
const LISTED: u32 = 12;

/// Who a playlist is listed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    /// Open to whoever has its address.
    Unlisted,
    Private,
}

impl Visibility {
    pub const ALL: [Visibility; 3] = [
        Visibility::Public,
        Visibility::Unlisted,
        Visibility::Private,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Visibility::Public => "Public",
            Visibility::Unlisted => "Unlisted",
            Visibility::Private => "Private",
        }
    }

    fn param(self) -> &'static str {
        match self {
            Visibility::Public => "public",
            Visibility::Unlisted => "unlisted",
            Visibility::Private => "private",
        }
    }

    pub(super) fn read(v: &Value) -> Option<Self> {
        let name = v.as_str()?;
        Self::ALL.into_iter().find(|v| v.param() == name)
    }
}

/// One entry of a playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaylistItem {
    /// `Channel_Playlist_Item__`.
    pub id: String,
    /// Its place, from 1.
    pub index: u64,
    /// Its key is empty when the media is gone from under the playlist.
    pub media: Media,
}

impl PlaylistItem {
    /// Whether there is a video to play.
    pub fn playable(&self) -> bool {
        !self.media.key.is_empty()
    }

    /// What to call it.
    pub fn name(&self) -> &str {
        if self.media.name.is_empty() {
            "Unavailable video"
        } else {
            &self.media.name
        }
    }
}

/// What a playlist is about on another site: a film's page on IMDb, a
/// series' on MyAnimeList.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExternalLink {
    /// `Channel_Playlist_External__`.
    pub id: String,
    /// The site's name.
    pub provider: String,
    pub title: String,
    pub url: String,
}

/// A site a playlist can be linked to: what the platform calls it, its
/// name, and what an id there looks like.
pub struct Provider {
    pub key: &'static str,
    pub name: &'static str,
    pub example: &'static str,
}

pub const PROVIDERS: [Provider; 6] = [
    Provider {
        key: "imdb",
        name: "IMDb",
        example: "tt0111161",
    },
    Provider {
        key: "tmdb",
        name: "TMDB",
        example: "movie/278",
    },
    Provider {
        key: "tvdb",
        name: "TheTVDB",
        example: "series/81189",
    },
    Provider {
        key: "myanimelist",
        name: "MyAnimeList",
        example: "1",
    },
    Provider {
        key: "anilist",
        name: "AniList",
        example: "1",
    },
    Provider {
        key: "kitsu",
        name: "Kitsu",
        example: "1",
    },
];

/// The provider (an index into [`PROVIDERS`]) and the id a link to one of
/// their pages names: `https://www.imdb.com/title/tt0111161/` is IMDb's
/// `tt0111161`. `None` for anything else, an id alone included.
pub fn detect_link(input: &str) -> Option<(usize, String)> {
    let input = input.trim();
    let scheme = input.get(..8)?.to_ascii_lowercase();
    let rest = if scheme.starts_with("https://") {
        &input[8..]
    } else if scheme.starts_with("http://") {
        &input[7..]
    } else {
        return None;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.split([':', '?', '#']).next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = path.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.split('/').collect();
    // The part after one named as `under` says, if `id` finds one in it.
    fn find<'a>(
        parts: &[&'a str],
        under: &[&'static str],
        id: fn(&str) -> Option<&str>,
    ) -> Option<(&'static str, &'a str)> {
        parts.windows(2).find_map(|pair| {
            let kind = under.iter().find(|u| pair[0].eq_ignore_ascii_case(u))?;
            Some((*kind, id(pair[1])?))
        })
    }
    let after = |under, id| find(&parts, under, id);
    fn digits(s: &str) -> Option<&str> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        Some(&s[..end]).filter(|d| !d.is_empty())
    }
    fn any(s: &str) -> Option<&str> {
        Some(s).filter(|s| !s.is_empty())
    }
    // `tt` and a number.
    fn imdb(s: &str) -> Option<&str> {
        let number = digits(s.get(2..)?)?;
        s[..2]
            .eq_ignore_ascii_case("tt")
            .then(|| &s[..2 + number.len()])
    }
    let (provider, id) = if host.ends_with("imdb.com") {
        ("imdb", after(&["title"], imdb)?.1.to_owned())
    } else if host.ends_with("themoviedb.org") {
        let (kind, id) = after(&["movie", "tv"], digits)?;
        ("tmdb", format!("{kind}/{id}"))
    } else if host.ends_with("thetvdb.com") {
        let (kind, id) = after(&["series", "movies"], any)?;
        ("tvdb", format!("{kind}/{id}"))
    } else if host.ends_with("myanimelist.net") {
        ("myanimelist", after(&["anime"], digits)?.1.to_owned())
    } else if host.ends_with("anilist.co") {
        ("anilist", after(&["anime"], digits)?.1.to_owned())
    } else if host.ends_with("kitsu.io") || host.ends_with("kitsu.app") {
        ("kitsu", after(&["anime"], any)?.1.to_owned())
    } else {
        return None;
    };
    let index = PROVIDERS.iter().position(|p| p.key == provider)?;
    Some((index, id))
}

/// A playlist's name in every language it has one in, with `new` in place
/// of `current`: the language the name shown is in, or the first, or
/// English where it has none yet. The platform takes them all at once.
pub fn renamed(mut values: Map<String, Value>, current: &str, new: &str) -> Map<String, Value> {
    let language = values
        .iter()
        .find(|(_, v)| v.as_str() == Some(current))
        .or_else(|| values.iter().next())
        .map_or_else(|| "en-US".to_owned(), |(language, _)| language.clone());
    values.insert(language, json!(new));
    values
}

/// A change asked of the platform.
#[derive(Debug, PartialEq)]
pub struct Call {
    pub method: &'static str,
    pub path: String,
    pub params: Value,
}

fn call(method: &'static str, path: String, params: Value) -> Call {
    Call {
        method,
        path,
        params,
    }
}

/// Make a playlist on a channel.
pub fn create(channel_id: &str, name: &str, visibility: Visibility) -> Call {
    call(
        "POST",
        format!("Channel/{channel_id}/Playlist"),
        json!({ "Name": name, "Visibility": visibility.param() }),
    )
}

pub fn set_visibility(playlist_id: &str, visibility: Visibility) -> Call {
    call(
        "PATCH",
        format!("Channel/Playlist/{playlist_id}"),
        json!({ "Visibility": visibility.param() }),
    )
}

/// Name a playlist: `names` by language (see [`renamed`]).
pub fn rename(playlist_id: &str, names: Map<String, Value>) -> Call {
    call(
        "PATCH",
        format!("Channel/Playlist/{playlist_id}"),
        json!({ "Name": names }),
    )
}

/// Keep a playlist in the user's watchlist (follow it), or take it out.
pub fn follow(channel_id: &str, playlist_id: &str, follow: bool) -> Call {
    let verb = if follow { "follow" } else { "unfollow" };
    call(
        "POST",
        format!("Channel/{channel_id}/Playlist/{playlist_id}:{verb}"),
        json!({}),
    )
}

/// What a page of a channel's playlists is asked for with: the public
/// ones, or `all` of them for its owner; those whose names start with
/// `search`, when there is one.
fn listed(channel_id: &str, all: bool, search: &str, page: u32) -> Value {
    let mut params = json!({
        "Channel__": channel_id,
        "page_no": page,
        "results_per_page": LISTED,
        "image_variation": [COVER],
    });
    if !all {
        params["Visibility"] = json!("public");
    }
    let search = search.trim();
    if !search.is_empty() {
        params["Name"] = json!({ "$prefix": search });
    }
    params
}

/// What the user's watchlist is asked for with, as the site asks: the
/// playlists they follow, each with its channel.
fn watchlist() -> Value {
    json!({ "Followed": true, "_expand": "/Channel", "image_variation": [COVER] })
}

/// A playlist the user keeps in their watchlist, and whose it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Followed {
    pub playlist: Playlist,
    /// Its channel's name (its key, where it has none).
    pub channel_name: String,
}

fn followed(v: &Value) -> Followed {
    let channel = &v["Channel"];
    let channel_name = [text(channel, "Name"), text(channel, "Key")]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    Followed {
        // (Listed because it is followed, whatever else the answer says.)
        playlist: Playlist {
            followed: true,
            ..playlist(v)
        },
        channel_name,
    }
}

/// Put a media at the end of a playlist.
pub fn add_item(playlist_id: &str, media_id: &str) -> Call {
    call(
        "POST",
        format!("Channel/Playlist/{playlist_id}/Item"),
        json!({ "Channel_Media__": media_id }),
    )
}

pub fn remove_item(item_id: &str) -> Call {
    call(
        "DELETE",
        format!("Channel/Playlist/Item/{item_id}"),
        json!({}),
    )
}

/// Give an item the place `index` (from 1); those between move over.
pub fn move_item(item_id: &str, index: u64) -> Call {
    call(
        "POST",
        format!("Channel/Playlist/Item/{item_id}:moveTo"),
        json!({ "new_index": index }),
    )
}

/// Give a media another title.
pub fn rename_media(channel_id: &str, media_id: &str, name: &str) -> Call {
    call(
        "PATCH",
        format!("Channel/{channel_id}/Media/{media_id}"),
        json!({ "Name": name }),
    )
}

/// Link a playlist to a page on a provider's site (a [`Provider::key`]).
pub fn add_link(channel_id: &str, playlist_id: &str, provider: &str, id: &str) -> Call {
    call(
        "POST",
        format!("Channel/{channel_id}/Playlist/{playlist_id}/External"),
        json!({ "Provider": provider, "External_Id": id }),
    )
}

/// Fetch again what the provider says of a link.
pub fn refresh_link(link_id: &str) -> Call {
    call(
        "POST",
        format!("Channel/Playlist/External/{link_id}:refresh"),
        json!({}),
    )
}

pub fn remove_link(link_id: &str) -> Call {
    call(
        "DELETE",
        format!("Channel/Playlist/External/{link_id}"),
        json!({}),
    )
}

impl Api {
    /// Ask for a change; what the platform answers with.
    pub fn send(&self, call: Call) -> Result<Value> {
        let r = self
            .client
            .do_request(&call.path, call.method, call.params)?;
        Ok(r.data.unwrap_or(Value::Null))
    }

    /// Make a playlist; the playlist made.
    pub fn create_playlist(
        &self,
        channel_id: &str,
        name: &str,
        visibility: Visibility,
    ) -> Result<Playlist> {
        Ok(playlist(&self.send(create(channel_id, name, visibility))?))
    }

    /// A page of a channel's playlists (see [`listed`]).
    pub fn channel_playlists(
        &self,
        channel_id: &str,
        all: bool,
        search: &str,
        page: u32,
    ) -> Result<Page<Playlist>> {
        let r = self.get("Channel/Playlist", listed(channel_id, all, search, page))?;
        let items = r.data.as_ref().and_then(Value::as_array);
        Ok(page_of(&r, items.map(Vec::as_slice), playlist))
    }

    /// The user's watchlist: the playlists they follow.
    pub fn followed_playlists(&self) -> Result<Vec<Followed>> {
        let r = self.get("Channel/Playlist", watchlist())?;
        Ok(list(r.data.as_ref(), followed))
    }

    /// Every playlist of a channel, as its owner sees them: the unlisted
    /// and the private ones too.
    pub fn all_playlists(&self, channel_id: &str) -> Result<Vec<Playlist>> {
        let mut playlists = Vec::new();
        let mut page = 1;
        loop {
            let r = self.get(
                "Channel/Playlist",
                json!({
                    "Channel__": channel_id,
                    "page_no": page,
                    "results_per_page": PER_PAGE,
                    "image_variation": [COVER],
                }),
            )?;
            let got = list(r.data.as_ref(), playlist);
            let pages = count(&r.paging.as_ref().unwrap_or(&Value::Null)["page_max"]) as u32;
            let last = got.is_empty() || page >= pages.min(MOST_PAGES);
            playlists.extend(got);
            if last {
                return Ok(playlists);
            }
            page += 1;
        }
    }

    /// Everything a playlist holds, in its order.
    pub fn playlist_items(&self, channel: &str, playlist: &str) -> Result<Vec<PlaylistItem>> {
        let mut items = Vec::new();
        let mut page = 1;
        loop {
            let r = self.get(
                &format!("Channel/{channel}/Playlist/{playlist}/Item"),
                json!({
                    "_expand": "/Channel_Media,/Channel_Media/Channel",
                    "image_variation": THUMBNAIL,
                    "page_no": page,
                    "results_per_page": PER_PAGE,
                }),
            )?;
            let got = list(r.data.as_ref(), item);
            let pages = count(&r.paging.as_ref().unwrap_or(&Value::Null)["page_max"]) as u32;
            let last = got.is_empty() || page >= pages.min(MOST_PAGES);
            items.extend(got);
            if last {
                return Ok(items);
            }
            page += 1;
        }
    }

    /// A page of a channel's videos as its owner sees them: those nobody
    /// else is shown too.
    pub fn channel_media(&self, channel_id: &str, page: u32) -> Result<Page<Media>> {
        let r = self.get(
            &format!("Channel/{channel_id}/Media"),
            json!({
                "_expand": "/Channel,/Likes,/Comments",
                "image_variation": THUMBNAIL,
                "page_no": page,
                "results_per_page": PER_PAGE,
            }),
        )?;
        let items = r.data.as_ref().and_then(Value::as_array);
        Ok(page_of(&r, items.map(Vec::as_slice), media))
    }

    /// A text of the platform (a playlist's name) in every language it is
    /// written in.
    pub fn text_values(&self, text_id: &str) -> Result<Map<String, Value>> {
        let r = self.get(&format!("Text/{text_id}"), json!({}))?;
        let data = r.data.unwrap_or(Value::Null);
        Ok(data["Values"].as_object().cloned().unwrap_or_default())
    }
}

fn item(v: &Value) -> PlaylistItem {
    PlaylistItem {
        id: text(v, "Channel_Playlist_Item__"),
        index: count(&v["Index"]),
        media: media(&v["Channel_Media"]),
    }
}

pub(super) fn links(v: &Value) -> Vec<ExternalLink> {
    list(Some(v), |link| {
        let provider = optional(link, "Provider_Name").unwrap_or_else(|| {
            let key = text(link, "Provider");
            match PROVIDERS.iter().find(|p| p.key == key) {
                Some(provider) => provider.name.to_owned(),
                None => key,
            }
        });
        ExternalLink {
            id: text(link, "Channel_Playlist_External__"),
            provider,
            title: optional(link, "Title").unwrap_or_else(|| text(link, "External_Id")),
            url: text(link, "Url"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A playlist as `Channel/{channel}/Playlist/{key}` sends it.
    #[test]
    fn a_playlist_says_who_sees_it_and_what_it_is_linked_to() {
        let p = playlist(&json!({
            "Channel_Playlist__": "chpls-1", "Channel__": "chan-1",
            "Name_Text__": "text-1", "Key": "U2Mcee", "Items": "24",
            "Visibility": "unlisted", "Name": "A Series",
            "External": [
                {"Channel_Playlist_External__": "chpex-1", "Provider": "myanimelist",
                 "External_Id": "52482", "Title": "A Series, there",
                 "Url": "https://myanimelist.net/anime/52482", "Provider_Name": "MyAnimeList"},
                {"Channel_Playlist_External__": "chpex-2", "Provider": "imdb",
                 "External_Id": "tt1", "Title": null, "Url": "https://www.imdb.com/title/tt1"},
            ],
            "Image": {"Url": "https://x/cover"},
        }));
        assert_eq!((p.id.as_str(), p.items), ("chpls-1", 24));
        assert_eq!(p.visibility, Some(Visibility::Unlisted));
        assert_eq!(p.name_text, "text-1");
        let links: Vec<_> = p
            .links
            .iter()
            .map(|l| (l.provider.as_str(), l.title.as_str()))
            .collect();
        assert_eq!(links, [("MyAnimeList", "A Series, there"), ("IMDb", "tt1")]);
        // One from a list that says less.
        let p = playlist(&json!({"Key": "k", "Visibility": "secret"}));
        assert_eq!(p.visibility, None);
        assert!(p.links.is_empty());
    }

    /// A playlist of `Channel/Playlist` asked for with [`watchlist`].
    #[test]
    fn a_watchlist_names_each_playlists_channel() {
        assert_eq!(
            watchlist().to_string(),
            r#"{"Followed":true,"_expand":"/Channel","image_variation":["scale_crop=160x240&format=webp&quality=80&alias=thumb"]}"#
        );
        let f = followed(&json!({
            "Channel_Playlist__": "chpls-1", "Channel__": "chan-1", "Key": "U2Mcee",
            "Name": "A Series", "Items": 24, "Image": {"thumb": "https://x/thumb"},
            "Follows": {"Follow_Count": 3, "Followed": true},
            "Channel": {"Channel__": "chan-1", "Key": "DotKino", "Name": "Dot Kino"},
        }));
        assert_eq!(f.channel_name, "Dot Kino");
        let p = &f.playlist;
        assert_eq!(
            (p.id.as_str(), p.channel_id.as_str()),
            ("chpls-1", "chan-1")
        );
        assert_eq!((p.items, p.followers, p.followed), (24, 3, true));
        assert_eq!(p.cover.as_deref(), Some("https://x/thumb"));
        // A channel without a name goes by its key.
        let f = followed(&json!({"Key": "k", "Channel": {"Key": "DotKino"}}));
        assert_eq!(f.channel_name, "DotKino");
        assert!(f.playlist.followed);
    }

    #[test]
    fn an_item_has_its_place_and_its_media() {
        let i = item(&json!({
            "Channel_Playlist_Item__": "chpli-1", "Index": 3,
            "Channel_Media": {"Channel_Media__": "chmed-1", "Key": "Kh8Rk6", "Name": "One",
                "Channel": {"Channel__": "chan-1", "Key": "DotKino"}},
        }));
        assert_eq!((i.id.as_str(), i.index), ("chpli-1", 3));
        assert_eq!(i.media.channel.as_ref().unwrap().key, "DotKino");
        assert!(i.playable());
        // The media deleted from under it.
        let gone = item(&json!({"Channel_Playlist_Item__": "chpli-2", "Index": "4"}));
        assert_eq!(gone.index, 4);
        assert!(!gone.playable());
        assert_eq!(gone.name(), "Unavailable video");
    }

    /// What the site sends, for each change.
    #[test]
    fn changes_are_asked_for_as_the_site_asks() {
        let sent = |c: Call| (c.method, c.path, c.params.to_string());
        assert_eq!(
            sent(create("chan-1", "Mornings", Visibility::Private)),
            (
                "POST",
                "Channel/chan-1/Playlist".into(),
                r#"{"Name":"Mornings","Visibility":"private"}"#.into()
            )
        );
        assert_eq!(
            sent(set_visibility("chpls-1", Visibility::Unlisted)),
            (
                "PATCH",
                "Channel/Playlist/chpls-1".into(),
                r#"{"Visibility":"unlisted"}"#.into()
            )
        );
        let names = renamed(Map::new(), "", "Evenings");
        assert_eq!(
            sent(rename("chpls-1", names)),
            (
                "PATCH",
                "Channel/Playlist/chpls-1".into(),
                r#"{"Name":{"en-US":"Evenings"}}"#.into()
            )
        );
        assert_eq!(
            sent(follow("chan-1", "chpls-1", true)),
            (
                "POST",
                "Channel/chan-1/Playlist/chpls-1:follow".into(),
                "{}".into()
            )
        );
        assert_eq!(
            sent(follow("chan-1", "chpls-1", false)).1,
            "Channel/chan-1/Playlist/chpls-1:unfollow"
        );
        assert_eq!(
            sent(add_item("chpls-1", "chmed-1")),
            (
                "POST",
                "Channel/Playlist/chpls-1/Item".into(),
                r#"{"Channel_Media__":"chmed-1"}"#.into()
            )
        );
        assert_eq!(
            sent(remove_item("chpli-1")),
            (
                "DELETE",
                "Channel/Playlist/Item/chpli-1".into(),
                "{}".into()
            )
        );
        assert_eq!(
            sent(move_item("chpli-1", 4)),
            (
                "POST",
                "Channel/Playlist/Item/chpli-1:moveTo".into(),
                r#"{"new_index":4}"#.into()
            )
        );
        assert_eq!(
            sent(rename_media("chan-1", "chmed-1", "One")),
            (
                "PATCH",
                "Channel/chan-1/Media/chmed-1".into(),
                r#"{"Name":"One"}"#.into()
            )
        );
        assert_eq!(
            sent(add_link("chan-1", "chpls-1", "tmdb", "movie/278")),
            (
                "POST",
                "Channel/chan-1/Playlist/chpls-1/External".into(),
                r#"{"External_Id":"movie/278","Provider":"tmdb"}"#.into()
            )
        );
        assert_eq!(
            sent(refresh_link("chpex-1")),
            (
                "POST",
                "Channel/Playlist/External/chpex-1:refresh".into(),
                "{}".into()
            )
        );
        assert_eq!(
            sent(remove_link("chpex-1")),
            (
                "DELETE",
                "Channel/Playlist/External/chpex-1".into(),
                "{}".into()
            )
        );
    }

    /// As the site's channel page asks: twelve at a time, the public ones
    /// unless its owner asks, by the start of their names.
    #[test]
    fn a_channels_playlists_are_listed_a_page_at_a_time_and_searched_by_name() {
        assert_eq!(
            listed("chan-1", false, "", 1),
            json!({
                "Channel__": "chan-1", "Visibility": "public", "page_no": 1,
                "results_per_page": 12, "image_variation": [COVER],
            })
        );
        let mine = listed("chan-1", true, " Sas ", 3);
        assert_eq!(mine["Visibility"], Value::Null);
        assert_eq!(mine["page_no"], json!(3));
        assert_eq!(mine["Name"], json!({ "$prefix": "Sas" }));
    }

    #[test]
    fn a_new_name_takes_the_place_of_the_one_shown() {
        let values = |v: Value| v.as_object().unwrap().clone();
        let both = values(json!({"en-US": "A Series", "ja-JP": "シリーズ"}));
        assert_eq!(
            Value::Object(renamed(both.clone(), "シリーズ", "新")),
            json!({"en-US": "A Series", "ja-JP": "新"})
        );
        // Shown in none of them (changed since): the first.
        assert_eq!(
            Value::Object(renamed(both, "Other", "New")),
            json!({"en-US": "New", "ja-JP": "シリーズ"})
        );
    }

    #[test]
    fn a_link_pasted_names_its_provider_and_its_id() {
        let found = |input: &str| detect_link(input).map(|(i, id)| (PROVIDERS[i].key, id));
        assert_eq!(
            found("https://www.imdb.com/title/tt0111161/?ref_=x"),
            Some(("imdb", "tt0111161".into()))
        );
        assert_eq!(
            found("https://www.themoviedb.org/tv/1399-game"),
            Some(("tmdb", "tv/1399".into()))
        );
        assert_eq!(
            found("https://thetvdb.com/series/breaking-bad#cast"),
            Some(("tvdb", "series/breaking-bad".into()))
        );
        assert_eq!(
            found(" https://myanimelist.net/anime/52482/Sasaki_to_Pii-chan "),
            Some(("myanimelist", "52482".into()))
        );
        assert_eq!(
            found("HTTP://anilist.co/anime/1/Cowboy-Bebop/"),
            Some(("anilist", "1".into()))
        );
        assert_eq!(
            found("https://kitsu.app/anime/cowboy-bebop"),
            Some(("kitsu", "cowboy-bebop".into()))
        );
        // An id alone, another site, a page that is no title's.
        assert_eq!(found("tt0111161"), None);
        assert_eq!(found("https://example.com/title/tt0111161"), None);
        assert_eq!(found("https://www.imdb.com/name/nm0000151"), None);
        assert_eq!(found("https://www.imdb.com/title/ttx"), None);
        assert_eq!(found(""), None);
    }
}

/// Against the real platform, as nobody: `cargo test live -- --ignored`.
#[cfg(test)]
mod live {
    use super::*;

    /// A playlist is found, and its videos listed, by the keys its address
    /// holds. `FFST_PLAYLIST=@channel/~playlist` names the one to ask for.
    #[test]
    #[ignore = "talks to ff.st"]
    fn live_a_playlist_answers_to_its_address() {
        let Ok(address) = std::env::var("FFST_PLAYLIST") else {
            return;
        };
        let Some(crate::route::Route::Playlist(channel, key)) = crate::route::route(&address)
        else {
            panic!("not a playlist's address: {address}");
        };
        let api = Api::anonymous();
        let playlist = api.playlist(&channel, &key).expect("the playlist");
        assert_eq!(playlist.key, key);
        assert!(!playlist.name.is_empty() && playlist.items > 0);
        assert!(playlist.visibility.is_some() && !playlist.name_text.is_empty());
        let items = api.playlist_items(&channel, &key).expect("its videos");
        assert_eq!(items.len() as u64, playlist.items);
        assert!(
            items
                .iter()
                .enumerate()
                .all(|(i, item)| item.index == i as u64 + 1 && !item.id.is_empty())
        );
        let names = api.text_values(&playlist.name_text).expect("its names");
        assert!(names.values().any(|v| v.as_str() == Some(&playlist.name)));
        println!("{} · {} videos", playlist.name, playlist.items);
    }
}
