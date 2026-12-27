//! A title for a video out of what it is called where it comes from: a
//! release's file name, a link's last part, a magnet link's display name.
//!
//! The same clean-up the site does (`useUrlUpload.ts`), so that a video
//! added from the app is named as it would be from there.

/// What a file name ends in that isn't part of a title.
const EXTENSIONS: [&str; 19] = [
    "mkv", "mp4", "avi", "webm", "mov", "m4v", "ts", "m2ts", "mpg", "mpeg", "wmv", "flv", "ogv",
    "3gp", "iso", "zip", "rar", "7z", "torrent",
];

/// White space as the site's JavaScript has it (`\s`).
fn is_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `name` without the extension of a video, an archive or a torrent.
fn without_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, extension))
            if EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known)) =>
        {
            stem
        }
        _ => name,
    }
}

/// `text` with what stands between brackets taken out, brackets included:
/// `[group]`, `(1080p)`, and their full-width kin.
fn without_brackets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c {
            '[' => Some(']'),
            '(' => Some(')'),
            '【' => Some('】'),
            '（' => Some('）'),
            _ => None,
        };
        // An opening one that is never closed is a character like another.
        match close.and_then(|close| after.find(close).map(|at| at + close.len_utf8())) {
            Some(end) => {
                out.push(' ');
                rest = &after[end..];
            }
            None => {
                out.push(c);
                rest = after;
            }
        }
    }
    out
}

/// Whether `word` is one of the tags a release's name goes on with after
/// the title: a resolution, a codec, where it was ripped from.
fn is_release_tag(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    // 720p, 1080i
    if let Some(lines) = word.strip_suffix(['p', 'i'])
        && matches!(lines.len(), 3 | 4)
        && digits(lines)
    {
        return true;
    }
    // x264, h.265
    if let Some(codec) = word.strip_prefix(['x', 'h']) {
        let codec = codec.strip_prefix('.').unwrap_or(codec);
        if matches!(codec, "264" | "265") {
            return true;
        }
    }
    // Each of these is also written with a dash: web-dl, blu-ray.
    const DASHED: [(&str, &str); 9] = [
        ("web", "dl"),
        ("web", "rip"),
        ("blu", "ray"),
        ("bd", "rip"),
        ("br", "rip"),
        ("dvd", "rip"),
        ("hd", "tv"),
        ("hd", "rip"),
        ("10", "bit"),
    ];
    if DASHED.iter().any(|(a, b)| {
        word.strip_prefix(a)
            .is_some_and(|rest| rest.strip_prefix('-').unwrap_or(rest) == *b)
    }) {
        return true;
    }
    matches!(
        word.as_str(),
        "4k" | "8k" | "uhd" | "hevc" | "avc" | "av1" | "xvid" | "divx" | "remux" | "hdr" | "hdr10"
    )
}

/// A release's file name as a title one can read:
/// `[Group] Some Show - 03 (1080p) [ABCD1234].mkv` gives `Some Show - 03`.
pub fn clean_title(raw: &str) -> String {
    let base = without_extension(trim(raw));
    let text = without_brackets(base);
    let mut text = trim(&text).to_owned();
    // Dots and underscores only stand in for spaces where there are no
    // real ones.
    if !text.contains(is_space) {
        let mut spaced = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '.' | '_' if spaced.ends_with(' ') => {}
                '.' | '_' => spaced.push(' '),
                c => spaced.push(c),
            }
        }
        text = spaced;
    }
    // Cut at the first tag that has a title in front of it.
    let mut words = text.char_indices().filter(|(_, c)| is_space(*c));
    let cut = words.find(|&(at, space)| {
        let after = &text[at + space.len_utf8()..];
        let word = after.split(is_space).next().unwrap_or_default();
        is_release_tag(word)
    });
    if let Some((at, _)) = cut {
        text.truncate(at);
    }
    let text = text.split(is_space).filter(|w| !w.is_empty());
    let text = text.collect::<Vec<_>>().join(" ");
    let text = text.trim_matches(|c| is_space(c) || matches!(c, '-' | '_' | '.'));
    // Nothing left (the whole name was tags): better the name as it came
    // than no title.
    if text.is_empty() {
        base.to_owned()
    } else {
        text.to_owned()
    }
}

/// `text` after at least one and at most `most` ASCII digits it starts
/// with.
fn after_digits(text: &str, most: usize) -> Option<&str> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    (1..=most).contains(&digits).then(|| &text[digits..])
}

/// `text` after `prefix`, whatever the case of either.
fn after_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Whether `word` numbers an episode: `S01E02`, `S2`, `E03`, `EP3`, `12`,
/// `#12`, `03v2`, `第3話`.
fn is_episode(word: &str) -> bool {
    if let Some(rest) = after_ignoring_case(word, "s").and_then(|r| after_digits(r, 2)) {
        let episode = after_ignoring_case(rest, "e").and_then(|r| after_digits(r, 3));
        if rest.is_empty() || episode == Some("") {
            return true;
        }
    }
    for prefix in ["ep", "e"] {
        let rest = after_ignoring_case(word, prefix).and_then(|r| after_digits(r, 3));
        if rest == Some("") {
            return true;
        }
    }
    let plain = word.strip_prefix('#').unwrap_or(word);
    if let Some(rest) = after_digits(plain, 3) {
        let version = after_ignoring_case(rest, "v").and_then(|r| after_digits(r, 1));
        if rest.is_empty() || version == Some("") {
            return true;
        }
    }
    let counted = word.strip_prefix('第').and_then(|r| r.strip_suffix('話'));
    counted.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The series a video's title says it is an episode of, to start a new
/// playlist's name from: `[Group] Some.Show.S01E02.1080p.mkv` gives
/// `Some Show`. As the site guesses it (`AddUrlPage.vue`).
pub fn series_name(title: &str) -> String {
    let title = clean_title(title);
    let words: Vec<&str> = title.split(is_space).filter(|w| !w.is_empty()).collect();
    // The series ends where the first episode number starts, a dash
    // before it included.
    let cut = (0..words.len()).find(|&at| {
        let dashed = words[at].strip_prefix('-');
        let (word, next) = match dashed {
            Some("") => (words.get(at + 1).copied().unwrap_or(""), at + 2),
            Some(word) => (word, at + 1),
            None => (words[at], at + 1),
        };
        // `EP 3`: the number may stand apart.
        let apart = ["e", "ep"].iter().any(|p| word.eq_ignore_ascii_case(p))
            && words
                .get(next)
                .is_some_and(|n| after_digits(n, 3) == Some(""));
        is_episode(word) || apart
    });
    words[..cut.unwrap_or(words.len())].join(" ")
}

/// `text` with its `%xx` escapes read as UTF-8. `None` where one is cut
/// short or they don't spell text, unless `lenient`, which leaves the
/// former as they are and patches the latter.
fn percent_decode(text: &str, lenient: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None if bytes[i] == b'%' && !lenient => return None,
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    match String::from_utf8(out) {
        Ok(text) => Some(text),
        Err(e) if lenient => Some(String::from_utf8_lossy(e.as_bytes()).into_owned()),
        Err(_) => None,
    }
}

/// A parameter of a query string, as a form reads it.
fn query_param(query: &str, name: &str) -> Option<String> {
    let decode = |part: &str| percent_decode(&part.replace('+', " "), true).unwrap_or_default();
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .find(|(key, _)| decode(key) == name)
        .map(|(_, value)| decode(value))
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// A title for what an address leads to, as well as one can tell: the
/// display name (`dn`) of a magnet link, or the last part of a link's
/// path, cleaned of what releases tag their names with. Empty when there
/// is nothing to go by.
pub fn name_from_url(url: &str) -> String {
    let value = trim(url);
    if starts_with_ignoring_case(value, "magnet:") {
        let query = value.split_once('?').map_or("", |(_, query)| query);
        return clean_title(&query_param(query, "dn").unwrap_or_default());
    }
    if ["http://", "https://", "ftp://"]
        .iter()
        .any(|scheme| starts_with_ignoring_case(value, scheme))
    {
        let path = value.split(['?', '#']).next().unwrap_or_default();
        // `scheme://host` alone has no path to take a name from.
        let mut parts = path.split('/');
        return match (parts.next_back(), parts.count()) {
            (Some(last), 3..) if !last.is_empty() => percent_decode(last, false)
                .map(|name| clean_title(&name))
                .unwrap_or_default(),
            _ => String::new(),
        };
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    // What the site's own `cleanTitle` and `nameFromUrl` answer for these
    // (they were run on each): the two must name a video alike.

    #[test]
    fn a_release_name_becomes_a_title() {
        for (raw, title) in [
            (
                "[Group] Some Show - 03 (1080p) [ABCD1234].mkv",
                "Some Show - 03",
            ),
            // Dots stay where there are real spaces.
            (
                "[Group] Some.Show - 03 (1080p) [ABCD1234].mkv",
                "Some.Show - 03",
            ),
            (
                "Some.Show.S01E02.1080p.WEB-DL.x264-GRP.mkv",
                "Some Show S01E02",
            ),
            ("Some_Show_-_03_[720p].mp4", "Some Show - 03"),
            (
                "Movie.Title.2019.2160p.UHD.BluRay.x265.10bit.HDR.mkv",
                "Movie Title 2019",
            ),
            ("Movie Title 2019 4K HDR10 HEVC", "Movie Title 2019"),
            ("Show h.264 extras.avi", "Show"),
            ("A Film BDRip XviD", "A Film"),
            ("A Film DVD-Rip", "A Film"),
            ("A Film hd-tv br-rip", "A Film"),
            ("A Film WEBRip AV1 Remux", "A Film"),
            ("【字幕组】番組名 第01話（1080p）.mkv", "番組名 第01話"),
            ("  spaced   out   name.webm  ", "spaced out name"),
            ("holiday.MOV", "holiday"),
            ("archive.tar.gz", "archive tar gz"),
            ("notes.txt", "notes txt"),
            ("- title -", "title"),
            ("__title__.mkv", "title"),
            // A tag is only one where a title stands in front of it.
            ("1080p Show", "1080p Show"),
            ("1080p.mkv", "1080p"),
            ("720p 1080p", "720p"),
            // Not tags: too many digits, glued to something else.
            ("Show 10800p", "Show 10800p"),
            ("Show x2645", "Show x2645"),
            ("Show hdr-10", "Show hdr-10"),
            ("Show HDR10+", "Show HDR10+"),
            ("Show 10-bit", "Show"),
            ("Show (unclosed 1080p", "Show (unclosed"),
            ("Show [a] (b) [c", "Show [c"),
            ("", ""),
            ("   ", ""),
        ] {
            assert_eq!(clean_title(raw), title, "{raw:?}");
        }
    }

    #[test]
    fn a_name_that_is_all_tags_stays_as_it_came() {
        assert_eq!(clean_title("[Group] (1080p).mkv"), "[Group] (1080p)");
        assert_eq!(clean_title("[x]"), "[x]");
        assert_eq!(clean_title("...mkv"), "..");
        assert_eq!(clean_title("-_-"), "-_-");
    }

    #[test]
    fn a_link_names_what_it_leads_to() {
        for (url, name) in [
            ("https://example.com/video.mp4", "video"),
            (
                "https://example.com/files/Some.Show.S01E02.720p.mkv?token=1#t",
                "Some Show S01E02",
            ),
            ("HTTP://example.com/a%20b%5Bx%5D.mkv", "a b"),
            ("ftp://example.com/pub/%E7%95%AA%E7%B5%84.mkv", "番組"),
            ("  https://example.com/x  ", "x"),
            // Nothing to go by.
            ("https://example.com/", ""),
            ("https://example.com", ""),
            ("https://example.com/dir/", ""),
            ("https://example.com/?file=video.mp4", ""),
            ("https://example.com/bad%zzname.mkv", ""),
            ("https://example.com/cut%E7.mkv", ""),
            ("example.com/video.mp4", ""),
            ("file:///home/me/video.mp4", ""),
            ("", ""),
        ] {
            assert_eq!(name_from_url(url), name, "{url:?}");
        }
    }

    #[test]
    fn a_magnet_link_is_named_by_its_display_name() {
        for (url, name) in [
            (
                "magnet:?xt=urn:btih:abcdef&dn=%5BGroup%5D+Some+Show+-+03+%281080p%29.mkv&tr=udp%3A%2F%2Ft",
                "Some Show - 03",
            ),
            (
                "MAGNET:?dn=Some.Show.S01E02.1080p.WEB.mkv",
                "Some Show S01E02",
            ),
            ("magnet:?dn=first&dn=second", "first"),
            ("magnet:?xt=urn:btih:abcdef", ""),
            ("magnet:?dn=", ""),
            ("magnet:", ""),
            // A form forgives what a path doesn't.
            ("magnet:?dn=100%25+%zz+fun", "100% %zz fun"),
        ] {
            assert_eq!(name_from_url(url), name, "{url:?}");
        }
    }

    /// As the site's `guessSeriesName` answers for these.
    #[test]
    fn a_series_is_what_stands_before_the_episode() {
        for (title, series) in [
            ("[Group] Some.Show.S01E02.1080p.mkv", "Some Show"),
            ("[Group] Some Show - 03 (1080p) [ABCD1234].mkv", "Some Show"),
            ("Some Show -03v2", "Some Show"),
            ("Some Show EP 3 The Return", "Some Show"),
            ("Some Show ep12", "Some Show"),
            ("Some Show #7", "Some Show"),
            ("Some Show s2", "Some Show"),
            ("ある番組 第3話", "ある番組"),
            // No episode: the whole title.
            ("A Film", "A Film"),
            ("2001 A Space Odyssey", "2001 A Space Odyssey"),
            ("Blade Runner 2049", "Blade Runner 2049"),
            // Nothing before the number: nothing to call the series.
            ("03", ""),
            ("", ""),
        ] {
            assert_eq!(series_name(title), series, "{title:?}");
        }
    }
}
