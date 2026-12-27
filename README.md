# ffst-desktop

[FF.ST](https://ff.st) for the desktop: a native app to browse, search,
watch and follow what's on the site. Written in Rust on
[Stipple](https://github.com/KarpelesLab/stipple) (the window and everything
in it, the video player included, which decodes with
[OxideAV](https://github.com/OxideAV) where the GPU doesn't),
[klbfw](https://github.com/KarpelesLab/klbfw-rs) (the platform's REST API)
and [rsurl](https://github.com/KarpelesLab/rsurl) (HTTP).

## What it does

### Browsing

- The home feed, by date, likes or views, loading more as you scroll.
- Search. An address of the site typed there (`@channel`, `@channel/video`,
  `@channel/~playlist`, `@channel/~playlist/3`, or a link pasted) opens that
  page instead, unlisted playlists included.
- A channel's page: its banner, its videos and its playlists, more of them
  loading as you scroll, with a field that finds the playlists whose names
  start with what you type.
- A playlist's page: its videos in their order, and what it is about on
  other sites (IMDb, TMDB, TheTVDB, MyAnimeList, AniList, Kitsu).
- A video's page: the video playing, what it is, its channel, its comments.
  One the platform is still encoding says so, and plays once it is ready.

A channel or a video renamed or deleted is so on every page open: the cards
of the lists follow, and the pages of what is gone close.

### Watching

A video starts when its page opens, where you left it if you are signed in
(one left in its last ten seconds starts over), and the platform hears how
far you got, as it does from the site. Opened as the app starts, from an
address, it waits for the sign-in you kept to be found, and plays as you.

The streams are HLS: a ladder of renditions (H.264 from 160p to 720p, HEVC
and AV1 at 1080p) in fragmented MP4 segments, with AAC sound apart. The app
reads the playlists and fetches the segments (`src/hls.rs`,
`src/player.rs`); Stipple's `Video` decodes and shows what it is fed, on
the GPU where there is a decoder for the codec (VA-API on Linux), else in
software.

- **Quality** is "Auto" unless you pick one: the smallest rendition that
  fills the picture's box, within what the connection carried for the last
  segments. A choice applies from the next segment on. Signed in, a video
  opens at your preferences' playback quality: low is the tallest
  rendition up to 360p, medium up to 720p, high the tallest there is.
- **Speed**: 0.75x, 1x, 1.25x or 1.5x, kept from one video to the next.
- **Subtitles** show where a video has them, unless you turned them off:
  ASS ones as they are typeset, in the fonts that come with the video,
  and SRT ones. Picture subtitles (PGS, VobSub) aren't shown. Turned on
  again, they are the track you picked, else the one your languages ask
  for.
- **Languages**, signed in with some in your preferences: the sound is
  the first of them the video has, and the subtitles the first of those
  you read that it has; none over sound in a language you set to sound
  only, and none when it has yours in no language. Without (or signed
  out), the stream's own sound and the first subtitles. A stream with
  several sounds has a menu of them: the one chosen plays from the next
  segment on (a few seconds), and the subtitles follow it unless you
  picked a track.
- **The menus** (sound, subtitles, speed, quality) stand along the
  controls where there is room for them, and behind one button where
  there isn't, as in a small window: it opens them over the picture's
  corner.
- **Chapters**, where a video's publisher marked them: coloured and
  marked along the seek bar, the one playing named after the time. An
  opening or an ending has a Skip button in the picture's corner (past
  openings that follow one another, past the next episode's summary, or to
  the next video of a playlist when the ending is all that is left), and a
  video that opens on its publisher's logo starts after it. Signed in,
  your preferences' "Skip Intro/Outro" takes you past them without
  asking: always, never, or in a playlist from its second video on.
- **The seek bar** shows the moment under the pointer: its time, its
  chapter, and its picture where the video has preview pictures.
- **A playlist** plays through when a video is opened from it, or from
  `@channel/~playlist/3` (the third): the list shows beside the video
  (under it in a narrow window), open on the one playing, with the one
  before and the next a button away. The next starts when one ends unless
  your preferences' "Autoplay Next" says to ask (a Next Episode button
  stands over the video that ended) or never.
- **The system's media controls** (the panel's player, the keyboard's
  media keys, a headset) show the video on the page showing, with its
  channel and its picture, and play, pause, seek and, in a playlist, go to
  the next and the one before.
- **Stats for nerds**, from a right click on the picture: the rendition,
  which decoder takes it (the GPU's or software), the sound and which of
  the stream's it is, the speed, the chapter, what is fetched ahead and
  the connection's measured speed, with a button to copy them.

Not played: live streams, MPEG-TS segments, byte-range playlists and
encrypted streams (the page says which, and "Open on ff.st" is beside it).

### Signed in

Signing in happens in your browser: the app opens the site's sign-in page
and carries on once you approved it there. The token is kept in the OS's
secure store (the keyring on Linux, Credential Manager on Windows, the
keychain on macOS); with none, you stay signed in until you quit.

- Like videos, comment, follow channels.
- Add a playlist to your watchlist from its page, or take it out.
- "Following" lists both: your watchlist, each playlist opening its page,
  and the channels you follow.
- Your content preferences on the site apply to the feeds.

### Your own channels, videos and playlists

What follows was built from the requests the site makes, and has not yet
been exercised against the live platform.

- **Channels** ("My channels" in the Account menu): make one, and from
  each, upload to it. On a channel of yours, all of its videos, the
  private, unlisted and not yet ready ones included, each saying which,
  with what to do to it beside it (manage it, add it to a playlist, delete
  it); and its settings: its name, its icon and its banner. A channel is
  yours where the platform says you may change it, whether or not it lists
  it among yours, as on the site.
- **Videos**: "Manage" on the page of a video of one of your channels opens
  what the site's owner tabs do. Its details (the title and the
  description in each language, visibility, audience, projection), with a
  button to delete it; its thumbnails, made from the picture the video
  stands on or from a file; its chapters; the variants the platform made
  of its file, and their streams' titles. A video made unlisted or private
  leaves the feeds and its channel's public videos at once; one whose
  audience changed has those lists read again.
- **Playlists**: all of a channel's (the unlisted and the private ones
  too), a new one, and on a playlist's page its name in each language it
  has one in, who sees it, its videos (add some of the channel's, take
  some out, move them with Up and Down, to a place you type, or by
  dragging one onto the place it should take), a find and replace over its
  videos' titles, and its links to other sites. A video of yours has "Add
  to playlist" on its page.
- **Uploads** (Account, Upload, or "Upload" on a channel of yours): files
  chosen or dropped on the page, sent three at a time, and links (a file's
  address, a magnet link) that ff.st fetches by itself. Either can go
  straight into one of the channel's playlists ("Upload to this playlist"
  on a playlist's page chooses it): for a link, the one its title names
  unless you pick another, or a new one made there. What is added shows in
  the channel's list of all its videos, and in the playlist, as it
  arrives.

The find and replace takes a regular expression unless you turn that off,
and its replacement is read as the site reads it: `$1`, `$2`… for what the
groups caught, `$<name>` for a named one, `$&` for all that was found.
`^(.*) - (\d+)$` with `$2. $1` turns "Show - 07" into "07. Show". The
expressions are the [regex](https://docs.rs/regex) crate's, not
JavaScript's as on the site: no look-ahead or look-behind, no
back-references (`\1`) in what to find, and `\d`, `\w` and `\b` know every
script's digits and letters.

### Preferences

Account > Preferences: what is listed (the content rating), the playback
settings the site keeps (whether the next video starts by itself, whether
intros and outros are skipped, the quality videos open at), and the
languages you watch in, in your order, each with its subtitles or its
sound only.

## Keys

| | |
|---|---|
| Alt+Left | back |
| Alt+Home | the home feed |
| Ctrl+F (⌘F) | search |
| F5 | reload the page showing |
| F11 | the whole screen, and back |
| Ctrl+Q (⌘Q) | quit |

With the picture focused (click it):

| | |
|---|---|
| Space, K | play, pause |
| Left, Right | 5 seconds back, on |
| Up, Down | louder, quieter |
| M | silence, and back |
| C | the subtitles off, and on |
| A | the next of the sounds |
| F | the whole screen, and back |
| Escape | out of the whole screen |

## Known

What is missing upstream, and what the app does meanwhile:

- Nothing in OxideAV reads HLS: the app reads the playlists itself
  ([oxideav-workspace#11](https://github.com/OxideAV/oxideav-workspace/issues/11)).
- A file dialog gives one file, and doesn't filter by type on the
  desktops: several videos at once are dropped on the upload page instead
  ([stipple#132](https://github.com/KarpelesLab/stipple/issues/132)).
- To a screen reader, tabs are buttons, without which is chosen
  ([stipple#133](https://github.com/KarpelesLab/stipple/issues/133)), and a
  text field loses its name while its placeholder shows
  ([stipple#134](https://github.com/KarpelesLab/stipple/issues/134)).
- Nothing says that a text field was left
  ([stipple#135](https://github.com/KarpelesLab/stipple/issues/135)): a
  field acts on Enter or on the button beside it, not when you click away.
- An upload can't be told to stop and says how far it is a part at a time
  ([klbfw-rs#10](https://github.com/KarpelesLab/klbfw-rs/issues/10)): the
  app stops it at the next part it reads. A file sent whole is held in
  memory
  ([klbfw-rs#11](https://github.com/KarpelesLab/klbfw-rs/issues/11)), so
  the app refuses one over 256 MB that the platform doesn't take in parts.
  A part that fails isn't sent again, parts go one after the other, and
  the size of the parts is only read as a number
  ([klbfw-rs#12](https://github.com/KarpelesLab/klbfw-rs/issues/12)): the
  app hands it over as one, and a file that failed is sent again from its
  start.
- The platform may answer a token's renewal in a shape klbfw doesn't read
  ([klbfw-rs#13](https://github.com/KarpelesLab/klbfw-rs/issues/13)): the
  app's own exchange (`src/auth.rs`) reads both.
- In a dialog, a menu's list opens out of place, under the dialog, where
  the pointer can't choose from it (who sees a new playlist, the language
  of a playlist's name, the site of a link): the keyboard can, with the
  menu focused (Down, then Enter).
  ([stipple#138](https://github.com/KarpelesLab/stipple/issues/138))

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
| `src/api.rs` | the REST calls and the objects they return; under `src/api/`, those of channels, of managing a video, of playlists, of preferences and of uploads |
| `src/auth.rs` | signing in, and keeping the token |
| `src/images.rs` | pictures from the network: fetched and decoded on worker threads, cached |
| `src/hls.rs` | reading HLS playlists |
| `src/player.rs` | a stream playing: choosing the rendition and the sound, fetching and feeding segments |
| `src/timeline.rs` | what stands along a video: its chapters, what is skipped, its preview pictures |
| `src/app.rs` | the state: the pages open, what each has loaded, who is signed in |
| `src/app/playback.rs` | playing a page's video: its controls, its subtitles, the system's media controls |
| `src/app/` | the rest of the state, by what it is about: one's channels, managing a video, playlists, preferences, uploads |
| `src/route.rs` | addresses on the site, and the pages they lead to |
| `src/titles.rs` | a video's title out of a file's or a link's name |
| `src/format.rs` | durations, counts and dates as they are shown |
| `src/view/` | the window (`stage.rs`: the video and its controls), and `tests.rs`, which drives it off-screen |

## License

MIT, see [LICENSE](LICENSE).
