//! Addresses on the site, and the pages of the app they lead to.

use crate::api::HOST;

/// Where an address leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    /// `ff.st/@channel`
    Channel(String),
    /// `ff.st/@channel/media`
    Media(String, String),
    /// `ff.st/@channel/~playlist`
    Playlist(String, String),
    /// `ff.st/@channel/~playlist/position`: a video played in a playlist,
    /// named by its place there (from 1) or by its key.
    PlaylistItem(String, String, String),
}

/// The page for `address`: a link to the site (`https://ff.st/@a/b`,
/// `ff.st/@a`), or its path alone (`@a/b`). `None` for anything else,
/// another site's addresses included.
pub fn route(address: &str) -> Option<Route> {
    let address = address.trim();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| address.strip_prefix(scheme))
        .unwrap_or(address);
    let path = match rest.strip_prefix(HOST) {
        // `ff.st.example.com` is not the site.
        Some(path) if path.is_empty() || path.starts_with(['/', '?', '#']) => path,
        Some(_) => return None,
        None if rest.starts_with('@') || rest.starts_with("/@") => rest,
        None => return None,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
    // The site's pages also live under a language: `/l/en-US/@channel`.
    if parts.peek() == Some(&"l") {
        parts.next();
        parts.next();
    }
    let Some(first) = parts.next() else {
        return Some(Route::Home);
    };
    let channel = first.strip_prefix('@').filter(|c| !c.is_empty())?;
    Some(match parts.next() {
        None => Route::Channel(channel.into()),
        Some(part) if part.starts_with('~') => match &part[1..] {
            "" => return None,
            playlist => match parts.next() {
                None => Route::Playlist(channel.into(), playlist.into()),
                Some(position) => {
                    Route::PlaylistItem(channel.into(), playlist.into(), position.into())
                }
            },
        },
        Some(media) => Route::Media(channel.into(), media.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_site_lead_to_pages() {
        let media = Some(Route::Media("VP-NET".into(), "Cy1R0b".into()));
        assert_eq!(route("https://ff.st/@VP-NET/Cy1R0b"), media);
        assert_eq!(route("ff.st/@VP-NET/Cy1R0b?t=12#comments"), media);
        assert_eq!(route("@VP-NET/Cy1R0b"), media);
        assert_eq!(route(" /@VP-NET/Cy1R0b/ "), media);
        assert_eq!(route("https://ff.st/l/en-US/@VP-NET/Cy1R0b"), media);

        let channel = Some(Route::Channel("VP-NET".into()));
        assert_eq!(route("https://ff.st/@VP-NET"), channel);
        assert_eq!(route("@VP-NET"), channel);

        let playlist = Some(Route::Playlist("fyx".into(), "ECzpiB".into()));
        assert_eq!(route("https://ff.st/@fyx/~ECzpiB"), playlist);
        assert_eq!(route("@fyx/~ECzpiB/"), playlist);

        let third = Route::PlaylistItem("fyx".into(), "ECzpiB".into(), "3".into());
        assert_eq!(route("https://ff.st/@fyx/~ECzpiB/3"), Some(third.clone()));
        assert_eq!(route("ff.st/l/ja-JP/@fyx/~ECzpiB/3?t=10#x"), Some(third));
        let by_key = Route::PlaylistItem("fyx".into(), "ECzpiB".into(), "Kh8Rk6".into());
        assert_eq!(route("@fyx/~ECzpiB/Kh8Rk6"), Some(by_key));

        assert_eq!(route("https://ff.st"), Some(Route::Home));
        assert_eq!(route("https://ff.st/?x=1"), Some(Route::Home));
    }

    #[test]
    fn other_addresses_lead_nowhere() {
        assert_eq!(route("https://example.com/@VP-NET/Cy1R0b"), None);
        assert_eq!(route("https://ff.st.example.com/@VP-NET"), None);
        assert_eq!(route("https://ff.st/following"), None);
        assert_eq!(route("https://ff.st/@"), None);
        assert_eq!(route("@fyx/~"), None);
        assert_eq!(route("--help"), None);
        assert_eq!(route(""), None);
    }
}
