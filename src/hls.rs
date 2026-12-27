//! Just enough of HLS (RFC 8216) for what the platform serves: a
//! multivariant playlist naming the video's renditions and, apart from
//! them, its sound; and each rendition's own playlist, a complete list of
//! fragmented MP4 segments after one init segment.
//!
//! What it doesn't read it refuses, saying what: live playlists, MPEG-TS
//! segments, byte ranges, encryption, discontinuities.

use std::time::Duration;

/// What a rendition's picture is coded with, as far as choosing goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Codec {
    // In the order they are preferred at the same size: the cheapest to
    // decode first.
    H264,
    Hevc,
    Av1,
    Other,
}

impl Codec {
    /// From a `CODECS` attribute: the first one that names a picture's.
    fn of(codecs: &str) -> Codec {
        codecs
            .split(',')
            .map(|c| match c.trim().split('.').next().unwrap_or("") {
                "avc1" | "avc3" => Codec::H264,
                "hvc1" | "hev1" => Codec::Hevc,
                "av01" => Codec::Av1,
                _ => Codec::Other,
            })
            .min()
            .unwrap_or(Codec::Other)
    }

    pub fn name(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::Av1 => "AV1",
            Codec::Other => "",
        }
    }
}

/// One rendition of the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    /// Its playlist.
    pub url: String,
    /// The most bits a second it takes to fetch (the sound's included).
    pub bandwidth: u64,
    pub width: u32,
    pub height: u32,
    pub codec: Codec,
    /// The group its sound is in, when the sound is apart.
    pub audio: Option<String>,
}

/// One rendition of the sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub url: String,
    pub group: String,
    pub name: String,
    pub language: Option<String>,
    pub default: bool,
}

impl Sound {
    /// What its menu entry says, as the site's does: its name (or its
    /// place among the stream's, `place` counting from 0) and its
    /// language.
    pub fn label(&self, place: usize) -> String {
        let name = match self.name.trim() {
            "" => format!("Audio {}", place + 1),
            name => name.to_owned(),
        };
        match self.language.as_deref().map(str::trim) {
            Some(language) if !language.is_empty() => format!("{name} ({language})"),
            _ => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub sounds: Vec<Sound>,
}

impl Master {
    /// The sound that goes with `variant`: the default of its group, else
    /// the group's first.
    pub fn sound_for(&self, variant: &Variant) -> Option<&Sound> {
        let group = variant.audio.as_deref()?;
        let mut of_group = self.sounds.iter().filter(|s| s.group == group);
        let first = of_group.next()?;
        Some(
            std::iter::once(first)
                .chain(of_group)
                .find(|s| s.default)
                .unwrap_or(first),
        )
    }

    /// The sounds there are to choose from with `variant`: its group's,
    /// in the playlist's order.
    pub fn sounds_of(&self, variant: &Variant) -> Vec<&Sound> {
        let group = variant.audio.as_deref();
        self.sounds
            .iter()
            .filter(|s| Some(s.group.as_str()) == group)
            .collect()
    }

    /// The sound that goes with `variant` for someone who listens in
    /// `languages`, the preferred first: of its group, the one in the
    /// first of them the group has; in none (or with none to go by), the
    /// one [`sound_for`](Self::sound_for) gives.
    pub fn sound_in(&self, variant: &Variant, languages: &[String]) -> Option<&Sound> {
        let group = variant.audio.as_deref()?;
        let of_group = self.sounds.iter().filter(|s| s.group == group);
        let spoken = of_group.clone().map(|s| s.language.as_deref());
        crate::api::preferred_track(languages, spoken)
            .and_then(|i| of_group.clone().nth(i))
            .or_else(|| self.sound_for(variant))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub url: String,
    /// Where it starts, by the playlist: the lengths before it added up.
    pub start: Duration,
    pub length: Duration,
}

impl Segment {
    pub fn end(&self) -> Duration {
        self.start + self.length
    }
}

/// One rendition's segments.
#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    /// The init segment (`ftyp` and `moov`) every segment needs first.
    pub init: String,
    pub segments: Vec<Segment>,
}

impl Playlist {
    pub fn length(&self) -> Duration {
        self.segments.last().map_or(Duration::ZERO, Segment::end)
    }

    /// The segment `at` is in: the last that starts at or before it.
    pub fn index_at(&self, at: Duration) -> Option<usize> {
        if self.segments.is_empty() || at >= self.length() {
            return None;
        }
        Some(
            self.segments
                .partition_point(|s| s.start <= at)
                .saturating_sub(1),
        )
    }
}

/// `uri`, as a playlist at `base` names it.
pub fn resolve(base: &str, uri: &str) -> String {
    if uri.contains("://") {
        return uri.to_owned();
    }
    // Where the path starts: after the scheme and the host.
    let host_end = base
        .find("://")
        .map(|i| i + 3)
        .and_then(|from| base[from..].find('/').map(|i| from + i))
        .unwrap_or(base.len());
    if uri.starts_with('/') {
        return format!("{}{uri}", &base[..host_end]);
    }
    // Beside the playlist: its address without the query, up to the last
    // slash of its path.
    let path_end = base.find(['?', '#']).unwrap_or(base.len());
    let dir_end = match base[host_end..path_end].rfind('/') {
        Some(i) => host_end + i + 1,
        None => return format!("{}/{uri}", &base[..host_end]),
    };
    format!("{}{uri}", &base[..dir_end])
}

/// The attributes of a tag: `KEY=value,KEY="quoted, with commas"`.
fn attributes(list: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = list;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (&quoted[..end], &quoted[end + 1..]),
                None => (quoted, ""),
            }
        } else {
            match after.find(',') {
                Some(end) => (&after[..end], &after[end..]),
                None => (after, ""),
            }
        };
        out.push((key, value));
        rest = next.trim_start_matches(',');
    }
    out
}

fn attribute<'a>(attrs: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// The lines that say something: tags and addresses, not comments.
fn lines(text: &str) -> Result<impl Iterator<Item = &str>, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next() != Some("#EXTM3U") {
        return Err("This isn't a playlist.".into());
    }
    Ok(lines.filter(|l| !l.starts_with('#') || l.starts_with("#EXT")))
}

/// Read a multivariant playlist fetched from `base`.
pub fn master(text: &str, base: &str) -> Result<Master, String> {
    let mut master = Master::default();
    let mut pending: Option<Variant> = None;
    for line in lines(text)? {
        if let Some(list) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attrs = attributes(list);
            let (width, height) = attribute(&attrs, "RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X']))
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .unwrap_or((0, 0));
            pending = Some(Variant {
                url: String::new(),
                bandwidth: attribute(&attrs, "BANDWIDTH")
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(0),
                width,
                height,
                codec: Codec::of(attribute(&attrs, "CODECS").unwrap_or("")),
                audio: attribute(&attrs, "AUDIO").map(str::to_owned),
            });
        } else if let Some(list) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = attributes(list);
            let (Some("AUDIO"), Some(uri)) = (attribute(&attrs, "TYPE"), attribute(&attrs, "URI"))
            else {
                continue;
            };
            master.sounds.push(Sound {
                url: resolve(base, uri),
                group: attribute(&attrs, "GROUP-ID").unwrap_or("").to_owned(),
                name: attribute(&attrs, "NAME").unwrap_or("").to_owned(),
                language: attribute(&attrs, "LANGUAGE").map(str::to_owned),
                default: attribute(&attrs, "DEFAULT") == Some("YES"),
            });
        } else if !line.starts_with('#')
            && let Some(mut variant) = pending.take()
        {
            variant.url = resolve(base, line);
            master.variants.push(variant);
        }
    }
    if master.variants.is_empty() {
        return Err("This playlist names no video.".into());
    }
    Ok(master)
}

/// Read one rendition's playlist fetched from `base`.
pub fn playlist(text: &str, base: &str) -> Result<Playlist, String> {
    let mut init = None;
    let mut segments = Vec::new();
    let mut length = None;
    let mut start = Duration::ZERO;
    let mut ended = false;
    for line in lines(text)? {
        if let Some(list) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = attributes(list);
            if attribute(&attrs, "BYTERANGE").is_some() {
                return Err("This video is served as byte ranges, which isn't played yet.".into());
            }
            let uri =
                attribute(&attrs, "URI").ok_or("The playlist's init segment has no address.")?;
            let url = resolve(base, uri);
            if init.as_ref().is_some_and(|i| *i != url) {
                return Err("This video changes format part-way, which isn't played yet.".into());
            }
            init = Some(url);
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            let seconds = value.split(',').next().unwrap_or("").trim();
            length = Some(
                seconds
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .map(Duration::from_secs_f64)
                    .ok_or("The playlist gives a segment no length.")?,
            );
        } else if let Some(list) = line.strip_prefix("#EXT-X-KEY:") {
            if attribute(&attributes(list), "METHOD") != Some("NONE") {
                return Err("This video is encrypted, which isn't played.".into());
            }
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            return Err("This video is served as byte ranges, which isn't played yet.".into());
        } else if line.starts_with("#EXT-X-DISCONTINUITY")
            && line != "#EXT-X-DISCONTINUITY-SEQUENCE:0"
        {
            return Err("This video changes format part-way, which isn't played yet.".into());
        } else if line == "#EXT-X-ENDLIST" {
            ended = true;
        } else if !line.starts_with('#') {
            let length = length
                .take()
                .ok_or("The playlist gives a segment no length.")?;
            segments.push(Segment {
                url: resolve(base, line),
                start,
                length,
            });
            start += length;
        }
    }
    if !ended {
        return Err("This is a live stream, which isn't played yet.".into());
    }
    let init = init.ok_or("This video is served in a format that isn't played (MPEG-TS).")?;
    if segments.is_empty() {
        return Err("This playlist names no segments.".into());
    }
    Ok(Playlist { init, segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://static.example/~hls/abc/master.m3u8?x=1/2";

    const MASTER: &str = r#"#EXTM3U
## Generated with https://github.com/shaka-project/shaka-packager version 8465f5f020-release
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MEDIA:TYPE=AUDIO,URI="0.m3u8",GROUP-ID="default-audio-group",NAME="stream_7",DEFAULT=NO,AUTOSELECT=YES,CHANNELS="2"
#EXT-X-STREAM-INF:BANDWIDTH=1047437,AVERAGE-BANDWIDTH=912182,CODECS="avc1.4d401f,mp4a.40.2",RESOLUTION=853x480,FRAME-RATE=30.000,VIDEO-RANGE=SDR,AUDIO="default-audio-group",CLOSED-CAPTIONS=NONE
1.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=3566768,AVERAGE-BANDWIDTH=3151782,CODECS="hvc1.1.6.L120.90,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=30.000,VIDEO-RANGE=SDR,AUDIO="default-audio-group",CLOSED-CAPTIONS=NONE
4.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5337933,AVERAGE-BANDWIDTH=4632768,CODECS="av01.0.08H.08.0.110.01.01.01.0,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=30.000,AUDIO="default-audio-group",CLOSED-CAPTIONS=NONE
/other/7.m3u8
#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=117876,AVERAGE-BANDWIDTH=89527,CODECS="avc1.4d401f",RESOLUTION=853x480,VIDEO-RANGE=SDR,CLOSED-CAPTIONS=NONE,URI="8.m3u8"
"#;

    const PLAYLIST: &str = r#"#EXTM3U
#EXT-X-VERSION:6
## Generated with https://github.com/shaka-project/shaka-packager version 8465f5f020-release
#EXT-X-TARGETDURATION:9
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-MAP:URI="171.mp4"
#EXTINF:8.333
172.m4s
#EXTINF:8.333,
173.m4s
#EXTINF:3.333
https://elsewhere.example/174.m4s
#EXT-X-ENDLIST
"#;

    #[test]
    fn a_multivariant_playlist_names_the_renditions_and_the_sound() {
        let master = master(MASTER, BASE).unwrap();
        assert_eq!(
            master.variants.len(),
            3,
            "the I-frame playlists aren't renditions"
        );
        let v = &master.variants[0];
        assert_eq!(v.url, "https://static.example/~hls/abc/1.m3u8");
        assert_eq!((v.width, v.height, v.bandwidth), (853, 480, 1_047_437));
        assert_eq!(v.codec, Codec::H264);
        assert_eq!(master.variants[1].codec, Codec::Hevc);
        assert_eq!(master.variants[2].codec, Codec::Av1);
        assert_eq!(
            master.variants[2].url,
            "https://static.example/other/7.m3u8"
        );
        let sound = master.sound_for(v).unwrap();
        assert_eq!(sound.url, "https://static.example/~hls/abc/0.m3u8");
        assert_eq!(sound.name, "stream_7");
    }

    #[test]
    fn a_renditions_playlist_places_its_segments() {
        let list = playlist(PLAYLIST, BASE).unwrap();
        assert_eq!(list.init, "https://static.example/~hls/abc/171.mp4");
        assert_eq!(list.segments.len(), 3);
        assert_eq!(
            list.segments[1].url,
            "https://static.example/~hls/abc/173.m4s"
        );
        assert_eq!(list.segments[1].start, Duration::from_millis(8333));
        assert_eq!(list.segments[2].url, "https://elsewhere.example/174.m4s");
        assert_eq!(list.length(), Duration::from_millis(19_999));

        assert_eq!(list.index_at(Duration::ZERO), Some(0));
        assert_eq!(list.index_at(Duration::from_millis(8332)), Some(0));
        assert_eq!(list.index_at(Duration::from_millis(8333)), Some(1));
        assert_eq!(list.index_at(Duration::from_millis(19_000)), Some(2));
        assert_eq!(list.index_at(Duration::from_millis(19_999)), None);
    }

    #[test]
    fn what_isnt_played_is_refused_with_its_reason() {
        let live = PLAYLIST.replace("#EXT-X-ENDLIST\n", "");
        assert!(playlist(&live, BASE).unwrap_err().contains("live"));
        let ts = PLAYLIST.replace("#EXT-X-MAP:URI=\"171.mp4\"\n", "");
        assert!(playlist(&ts, BASE).unwrap_err().contains("MPEG-TS"));
        let keyed = PLAYLIST.replace(
            "#EXT-X-MAP",
            "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://k\"\n#EXT-X-MAP",
        );
        assert!(playlist(&keyed, BASE).unwrap_err().contains("encrypted"));
        assert!(playlist("<html>", BASE).is_err());
        assert!(master("#EXTM3U\n", BASE).is_err());
    }

    #[test]
    fn addresses_resolve_against_the_playlists() {
        assert_eq!(
            resolve("https://a.example/x/y.m3u8", "z.m4s"),
            "https://a.example/x/z.m4s"
        );
        assert_eq!(
            resolve("https://a.example/x/y.m3u8", "/z.m4s"),
            "https://a.example/z.m4s"
        );
        assert_eq!(
            resolve("https://a.example", "z.m4s"),
            "https://a.example/z.m4s"
        );
        assert_eq!(
            resolve("https://a.example/x/y.m3u8", "http://b.example/z"),
            "http://b.example/z"
        );
    }

    #[test]
    fn the_sound_follows_the_languages_listened_in() {
        let text = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Japanese\",LANGUAGE=\"jpn\",DEFAULT=YES,URI=\"ja.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",LANGUAGE=\"en\",URI=\"en.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"b\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"de.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv.m3u8\n";
        let master = master(text, BASE).unwrap();
        let variant = &master.variants[0];
        let name = |languages: &[&str]| {
            let languages: Vec<String> = languages.iter().map(|l| l.to_string()).collect();
            master.sound_in(variant, &languages).unwrap().name.clone()
        };
        assert_eq!(name(&["en-US", "ja-JP"]), "English");
        assert_eq!(name(&["fr-FR", "ja-JP", "en-US"]), "Japanese");
        // Another group's sound isn't this rendition's; with none of
        // theirs, and with none to go by, the stream's default.
        assert_eq!(name(&["de-DE"]), "Japanese");
        assert_eq!(name(&[]), "Japanese");
    }
}
