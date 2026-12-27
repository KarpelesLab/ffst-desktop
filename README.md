# ffst-desktop

[FF.ST](https://ff.st) for the desktop: a native app to browse, search,
watch and follow what's on the site. Written in Rust on
[Stipple](https://github.com/KarpelesLab/stipple) (the window and everything
in it, the video player included, which decodes with
[OxideAV](https://github.com/OxideAV) where the GPU doesn't),
[klbfw](https://github.com/KarpelesLab/klbfw-rs) (the platform's REST API)
and [rsurl](https://github.com/KarpelesLab/rsurl) (HTTP).

## What it does

- The home feed, by date, likes or views, loading more as you scroll.
- Search. An address of the site typed there (`@channel`, `@channel/video`,
  `@channel/~playlist`, or a link pasted) opens that page instead, unlisted
  playlists included.
- A video's page: the video playing, what it is, its channel, its comments.
- A channel's page: its banner, its videos and its playlists, more of them loading as
  you scroll, with a field that finds those whose names start with what
  you type.
- A playlist's page: its videos in their order, and what it is about on
  other sites. A video opened from it plays the playlist through: the list
  shows beside the video (under it in a narrow window), open on the one
  playing, with the one before and the next a button away, and the next
  starts when one ends. `@channel/~playlist/3` (or a link to it) opens the
  third that way.
- Signed in: like videos, follow channels, comment, and the list of channels
  you follow; add a playlist to your watchlist on the site, or take it out.
  Your content preferences on the site apply to the feeds.
- Signed in, your own channels ("My channels" in the Account menu): make
  one, and from each, upload to it. On a channel of yours, all of its
  videos, the private, unlisted and not yet ready ones included, each
  saying which, with what to do to it beside it (manage it, add it to a
  playlist, delete it); and its settings: its name, its icon and its
  banner. A channel is yours where the platform says you may change it,
  whether or not it lists it among yours, as on the site.
- Your preferences (Account > Preferences): what is listed, the playback
  settings the site keeps, and the languages you watch in, in your order,
  each with its subtitles or its sound only.
- Your own videos, signed in: "Manage" on the page of a video of one of
  your channels opens what the site's owner tabs do. Its details (the title
  and the description in each language, visibility, audience, projection),
  with a button to delete it; its thumbnails, made from the picture the
  video stands on or from a file; its chapters; the variants the platform
  made of its file, and their streams' titles.
- A video the platform is still encoding says so, and plays once it is
  ready.
- Signed in: add videos to your channels (Account, Upload, or "Upload" on
  a channel of yours): files chosen or dropped on the page, sent three at
  a time, and links (a file's address, a magnet link) that ff.st fetches
  by itself. Either can go straight into one of the channel's playlists
  ("Upload to this playlist" on a playlist's page chooses it): for a link,
  the one its title names unless you pick another, or a new one made
  there. What is added shows in the channel's list of all its videos, and
  in the playlist, as it arrives.

On your own channels, signed in: all of a channel's playlists (the unlisted
and the private ones too), a new one, and on a playlist's page its name in
each language it has one in, who sees it, its videos (add some of the
channel's, take some out, move them with Up and Down, to a place you type,
or by dragging one onto the place it should take), a find and replace over
its videos' titles, and its links to IMDb, TMDB, TheTVDB, MyAnimeList,
AniList and Kitsu. A video of yours has "Add to playlist" on its page.

The find and replace takes a regular expression unless you turn that off,
and its replacement is read as the site reads it: `$1`, `$2`… for what the
groups caught, `$<name>` for a named one, `$&` for all that was found.
`^(.*) - (\d+)$` with `$2. $1` turns "Show - 07" into "07. Show". The
expressions are the [regex](https://docs.rs/regex) crate's, not
JavaScript's as on the site: no look-ahead or look-behind, no
back-references (`\1`) in what to find, and `\d`, `\w` and `\b` know every
script's digits and letters.

A channel or a video renamed or deleted is so on every page open: the
cards of the lists follow, and the pages of what is gone close.

Signing in happens in your browser: the app opens the site's sign-in page
and carries on once you approved it there. The token is kept in the OS's
secure store (the keyring on Linux, Credential Manager on Windows, the
keychain on macOS); with none, you stay signed in until you quit.

### Playing

A video starts when its page opens, where you left it if you are signed in,
and the platform hears how far you got, as it does from the site.

The streams are HLS: a ladder of renditions (H.264 from 160p to 720p, HEVC
and AV1 at 1080p) in fragmented MP4 segments, with AAC sound apart. The app
reads the playlists and fetches the segments (`src/hls.rs`,
`src/player.rs`); Stipple's `Video` decodes and shows what it is fed, on
the GPU where there is a decoder for the codec (VA-API on Linux), else in
software.

- **Quality** is "Auto" unless you pick one: the smallest rendition that
  fills the picture's box, within what the connection carried for the last
  segments. A choice applies from the next segment on.
- **Keys**, with the picture focused (click it): Space or K plays and
  pauses, Left and Right move 5 seconds, Up and Down change the volume, M
  silences, C turns the subtitles off and on, F and Escape are for the
  whole screen.
- **Stats for nerds**, from a right click on the picture: the rendition,
  which decoder takes it (the GPU's or software), the sound, what is
  fetched ahead and the connection's measured speed, with a button to copy
  them.
- **Subtitles** show where a video has them, unless you turned them off:
  ASS ones as they are typeset, in the fonts that come with the video,
  and SRT ones. Picture subtitles (PGS, VobSub) aren't shown.
- **Languages**, signed in with some in your preferences: the sound is
  the first of them the video has, and the subtitles the first of those
  you read that it has; none over sound in a language you set to sound
  only, and none when it has yours in no language. Without (or signed
  out), the stream's own sound and the first subtitles.

Not played: live streams, MPEG-TS segments, byte-range playlists and
encrypted streams (the page says which, and "Open on ff.st" is beside it).
Choosing another audio language while it plays, chapters and the seek
bar's preview pictures aren't there yet.

### Known

- The playlists are read by the app until OxideAV does
  ([oxideav-workspace#11](https://github.com/OxideAV/oxideav-workspace/issues/11)).

## Build and run

Rust 1.95 or later.

```sh
cargo run --release
cargo run --release -- https://ff.st/@channel/media   # open on a page of the site
```

Build it in release to watch on a machine without a hardware decoder: the
software decoders are several times slower in a debug build.

To package it for Linux (the binary, a `.desktop` file and the icons, under
`/usr`, and a tarball of them), with Stipple's packaging tool
(`cargo install stipple`):

```sh
cargo stipple linux
```

| | |
|---|---|
| Alt+Left | back |
| Alt+Home | the home feed |
| Ctrl+F (⌘F) | search |
| F5 | reload the page showing |
| F11 | the whole screen, and back |
| Ctrl+Q (⌘Q) | quit |

## Tests

```sh
cargo test                      # no network: the logic, and the window driven off-screen
cargo test live -- --ignored    # against ff.st, as nobody: reads, and one video played
```

The live tests play the first video of the home feed for a few seconds,
silenced, which the platform counts as a view. `FFST_STREAM=<address of a
stream>` makes the player's own test play that one instead, without asking
the platform; `STIPPLE_AUDIO=null` keeps them off the sound card.

`FFST_SHOTS=dir cargo test` also saves the frames the off-screen tests
render, as PNGs.

## Layout

| | |
|---|---|
| `src/api.rs` | the REST calls and the objects they return (`src/api/playlists.rs`: playlists) |
| `src/auth.rs` | signing in, and keeping the token |
| `src/images.rs` | pictures from the network: fetched and decoded on worker threads, cached |
| `src/hls.rs` | reading HLS playlists |
| `src/player.rs` | a stream playing: choosing the rendition, fetching and feeding segments |
| `src/app.rs` | the state: the pages open, what each has loaded, who is signed in (`src/app/playlists.rs`: playlists) |
| `src/route.rs` | addresses on the site, and the pages they lead to |
| `src/titles.rs` | a video's title out of a file's or a link's name |
| `src/view/` | the window |

## License

MIT, see [LICENSE](LICENSE).
