# ffst-desktop

[FF.ST](https://ff.st) for the desktop: a native app to browse, search and
follow what's on the site. Written in Rust on
[Stipple](https://github.com/KarpelesLab/stipple) (the window and everything
in it), [klbfw](https://github.com/KarpelesLab/klbfw-rs) (the platform's REST
API) and [rsurl](https://github.com/KarpelesLab/rsurl) (HTTP).

## What it does

- The home feed, by date, likes or views, loading more as you scroll.
- Search.
- A video's page: what it is, its channel, its comments.
- A channel's page: its videos and its playlists.
- Signed in: like videos, follow channels, comment, and the list of channels
  you follow. Your content preferences on the site apply to the feeds.

Signing in happens in your browser: the app opens the site's sign-in page
and carries on once you approved it there. The token is kept in the OS's
secure store (the keyring on Linux, Credential Manager on Windows, the
keychain on macOS); with none, you stay signed in until you quit.

### Not yet

Playing videos in the app. A video's page has a button that opens it on
ff.st instead. The streams are HLS with fragmented MP4 segments (H.264, HEVC
and AV1 video, AAC audio), and playing them needs these, tracked in
[stipple#120](https://github.com/KarpelesLab/stipple/issues/120):

- [stipple#116](https://github.com/KarpelesLab/stipple/issues/116): play a
  stream, not only a whole file
- [stipple#117](https://github.com/KarpelesLab/stipple/issues/117): software
  decoding of H.264, HEVC and AV1
- [stipple#118](https://github.com/KarpelesLab/stipple/issues/118): AAC sound
- [stipple#115](https://github.com/KarpelesLab/stipple/issues/115): play
  audio the app decodes itself
- [oxideav-workspace#11](https://github.com/OxideAV/oxideav-workspace/issues/11):
  reading an HLS playlist
- [oxideav-mp4#23](https://github.com/OxideAV/oxideav-mp4/issues/23):
  reading movie fragments as they arrive

Smaller ones that show in the window as it is:
[stipple#121](https://github.com/KarpelesLab/stipple/issues/121) (the cards
of a grid are missing from the accessibility tree),
[stipple#122](https://github.com/KarpelesLab/stipple/issues/122) (pictures
can't have rounded corners) and
[stipple#123](https://github.com/KarpelesLab/stipple/issues/123) (the
toolkit's own hover highlight strays after a wheel scroll, so cards and
names dim under the pointer instead).

## Build and run

Rust 1.95 or later.

```sh
cargo run --release
cargo run --release -- https://ff.st/@channel/media   # open on a page of the site
```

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
| Ctrl+Q (⌘Q) | quit |

## Tests

```sh
cargo test                      # no network: the logic, and the window driven off-screen
cargo test live -- --ignored    # read-only calls to ff.st, as nobody
```

`FFST_SHOTS=dir cargo test` also saves the frames the off-screen tests
render, as PNGs.

## Layout

| | |
|---|---|
| `src/api.rs` | the REST calls and the objects they return |
| `src/auth.rs` | signing in, and keeping the token |
| `src/images.rs` | pictures from the network: fetched and decoded on worker threads, cached |
| `src/app.rs` | the state: the pages open, what each has loaded, who is signed in |
| `src/route.rs` | addresses on the site, and the pages they lead to |
| `src/view/` | the window |

## License

MIT, see [LICENSE](LICENSE).
