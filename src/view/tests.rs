//! The window, driven off-screen as a user would: built around sample data
//! (nothing is fetched: the app has no handle to run requests with, and the
//! picture cache no workers), clicked and typed into, and checked through
//! its accessibility tree and the state.
//!
//! With `FFST_SHOTS=dir` each step's frame is saved there as a PNG.

use stipple::prelude::*;

use crate::api::{Channel, Comment, Media, Page as ApiPage, Playlist, User};
use crate::app::{Account, ChannelTab, Loadable, Opened, PageKind, Playback, State};
use crate::auth::Kept;
use crate::images::Images;

/// A picture: a diagonal blend between two colors.
fn picture(width: u32, height: u32, seed: u32) -> Pixmap {
    let a = [
        40 + seed * 53 % 180,
        60 + seed * 97 % 150,
        90 + seed * 31 % 140,
    ];
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = (x + y) * 255 / (width + height);
            for c in a {
                data.push(((c * (255 - t) + (255 - c) * t / 3) / 255) as u8);
            }
            data.push(255);
        }
    }
    Pixmap::from_rgba8(PhysicalSize::new(width, height), data)
}

fn channel() -> Channel {
    Channel {
        id: "chan-1".into(),
        key: "sample".into(),
        name: "Sample Channel".into(),
        description: "Short films, long takes, and the occasional test pattern.".into(),
        icon: Some("https://sample/icon".into()),
        followers: 1_250,
        ..Channel::default()
    }
}

fn media(n: u32) -> Media {
    let titles = [
        "A walk through the old harbour before sunrise",
        "Why bridges sing in the wind",
        "Tuning a piano by ear",
        "The quiet season",
        "Ten minutes of rain on a tin roof, uninterrupted, for sleeping",
    ];
    Media {
        id: format!("chmed-{n}"),
        channel_id: "chan-1".into(),
        key: format!("key{n}"),
        name: format!("{} #{n}", titles[n as usize % titles.len()]),
        description: "Filmed over three mornings in early spring.\nNo narration.".into(),
        duration: 47.0 + f64::from(n) * 211.0,
        views: u64::from(n) * 1_337,
        published: crate::format::now() - i64::from(n) * 190_000 - 600,
        thumbnail: Some(format!("https://sample/thumb/{n}")),
        likes: u64::from(n) * 3,
        comments: 2,
        comments_key: format!("chmed-{n}.key"),
        channel: Some(channel()),
        ..Media::default()
    }
}

fn videos(range: std::ops::Range<u32>, pages: u32) -> crate::api::Result<ApiPage<Media>> {
    Ok(ApiPage {
        items: range.map(media).collect(),
        pages,
        total: 61,
    })
}

/// The app on its home feed, the first page of it loaded.
fn app() -> App<State> {
    stipple::anim::set_reduced_motion(Some(true));
    let images = Images::new(0);
    for n in 0..40 {
        images.insert(&format!("https://sample/thumb/{n}"), picture(358, 180, n));
    }
    images.insert("https://sample/icon", picture(96, 96, 7));
    let mut state = State::new(images);
    let home = state.pages[0].id;
    state.videos_loaded(home, 0, videos(1..25, 3));
    let mut app = crate::build(state);
    // A list is built for the height the frame before gave it.
    app.render_once();
    app
}

/// Click the card of the video named `name` in the grid showing.
fn click_card(app: &mut App<State>, name: &str) -> bool {
    app.render_once();
    app.click(Role::Button, name)
}

/// Click the `nth` text field of the window (they are named by what they
/// hold, which is nothing).
fn click_field(app: &mut App<State>, nth: usize) -> bool {
    app.render_once();
    let tree = app.accessibility_tree().expect("a tree");
    let fields: Vec<_> = tree
        .descendants()
        .into_iter()
        .filter(|n| n.role == Role::TextField)
        .map(|n| n.bounds.center())
        .collect();
    app.click_at(fields[nth])
}

fn shot(app: &mut App<State>, name: &str) {
    let frame = app.render_once();
    if let Some(dir) = std::env::var_os("FFST_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        frame.save_png(dir.join(format!("{name}.png"))).unwrap();
    }
}

fn top(app: &App<State>) -> &PageKind {
    &app.state().top().kind
}

#[test]
fn the_home_feed_lists_videos_and_a_card_opens_its_page() {
    let mut app = app();
    shot(&mut app, "home");
    let name = media(2).name;
    assert!(app.find_text("Videos").is_some());
    assert!(app.find_text("61 videos").is_some());
    assert!(app.find(Role::Button, "Sign in").is_some());
    // Nowhere to go back to from home.
    assert!(!app.state().can_go_back());

    assert!(click_card(&mut app, &name));
    let PageKind::Media(page) = top(&app) else {
        panic!("the card didn't open its page: {:?}", top(&app));
    };
    assert_eq!(page.key, "key2");
    shot(&mut app, "media");
    assert!(app.find_text(&name).is_some());
    // Nothing plays without the platform: the stage offers to.
    assert!(app.find(Role::Button, "Play").is_some());
    assert!(app.find(Role::Button, "Open on ff.st").is_some());
    assert!(app.find(Role::Button, "Follow").is_some());

    assert!(app.click(Role::Button, "Back"));
    assert!(matches!(top(&app), PageKind::Feed(_)));
}

#[test]
fn liking_signed_out_offers_to_sign_in() {
    let mut app = app();
    app.state_mut().open_media(media(1));
    shot(&mut app, "media-signed-out");
    assert!(app.click(Role::Button, "Like"));
    shot(&mut app, "media-like-toast");
    assert!(app.find(Role::Button, "Sign in").is_some());
    let PageKind::Media(page) = top(&app) else {
        unreachable!()
    };
    assert!(!page.media.ready().unwrap().liked);
}

#[test]
fn a_media_page_shows_comments_and_what_the_user_did() {
    let mut app = app();
    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.state_mut().open_media(media(3));
    let id = app.state().top().id;
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.comments = Loadable::Ready(vec![
            Comment {
                author: "Grace".into(),
                message: "The light at 2:10 is something else.".into(),
                date: crate::format::now() - 7_200,
                likes: 4,
            },
            Comment {
                author: String::new(),
                message: "More of these, please.".into(),
                date: 0,
                likes: 0,
            },
        ]);
    }
    shot(&mut app, "media-signed-in");
    assert!(
        app.find_text("The light at 2:10 is something else.")
            .is_some()
    );
    assert!(app.find_text("Someone").is_some());
    assert!(app.find_text("Ada").is_some());
    assert!(app.find(Role::Button, "Sign out").is_some());

    // Signed in, a like shows at once (the platform is told off-screen).
    assert!(app.click(Role::Button, "Like"));
    let PageKind::Media(page) = top(&app) else {
        unreachable!()
    };
    let liked = page.media.ready().unwrap();
    assert!(liked.liked);
    assert_eq!(liked.likes, 10);
    assert!(app.find(Role::Button, "Liked").is_some());

    assert!(app.click(Role::Button, "Follow"));
    assert!(app.find(Role::Button, "Following").is_some());
    shot(&mut app, "media-liked-followed");

    // The channel's name opens the channel.
    assert!(app.click(Role::Button, "Channel Sample Channel"));
    assert!(matches!(top(&app), PageKind::Channel(_)));
    let _ = id;
}

#[test]
fn searching_from_the_bar_opens_the_results() {
    let mut app = app();
    assert!(click_field(&mut app, 0));
    assert!(app.type_text("harbour"));
    assert!(app.press_key(KeyInput::Enter));
    let PageKind::Feed(page) = top(&app) else {
        panic!("not the results: {:?}", top(&app));
    };
    assert_eq!(page.feed.search, "harbour");
    assert_eq!(app.state().pages.len(), 2);
    let id = app.state().top().id;
    app.state_mut().videos_loaded(id, 0, videos(4..7, 1));
    shot(&mut app, "search");
    assert!(app.find_text("Results for “harbour”").is_some());
    assert!(click_card(&mut app, &media(5).name));
    let PageKind::Media(page) = top(&app) else {
        panic!("the result didn't open: {:?}", top(&app));
    };
    assert_eq!(page.key, "key5");

    // The brand goes home, from however deep, and empties the field.
    assert_eq!(app.state().pages.len(), 3);
    assert!(app.click(Role::Button, "Home"));
    assert_eq!(app.state().pages.len(), 1);
    assert!(app.state().search.is_empty());
}

#[test]
fn a_channel_page_has_its_videos_and_its_playlists() {
    let mut app = app();
    app.state_mut().open_channel("sample");
    shot(&mut app, "channel-loading");
    let id = app.state().top().id;
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel());
    }
    app.state_mut().videos_loaded(id, 0, videos(1..9, 1));
    shot(&mut app, "channel");
    assert!(app.find_text("Sample Channel").is_some());
    assert!(app.find_text("@sample · 1.2K followers").is_some());
    assert!(click_card(&mut app, &media(4).name));
    let PageKind::Media(page) = top(&app) else {
        panic!("the channel's video didn't open: {:?}", top(&app));
    };
    assert_eq!(page.key, "key4");
    app.state_mut().back();

    app.state_mut().set_channel_tab(id, ChannelTab::Playlists);
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.playlists = Some(Loadable::Ready(vec![Playlist {
            id: "chpls-1".into(),
            channel_id: "chan-1".into(),
            key: "pl".into(),
            name: "Mornings".into(),
            items: 5,
            ..Playlist::default()
        }]));
    }
    shot(&mut app, "channel-playlists");
    assert!(app.click(Role::Button, "Mornings"));
    let PageKind::Playlist(page) = top(&app) else {
        panic!("the playlist didn't open: {:?}", top(&app));
    };
    assert_eq!(page.channel_name, "Sample Channel");
    let id = app.state().top().id;
    app.state_mut()
        .playlist_items_loaded(id, 1, Ok(items(1..6)));
    shot(&mut app, "playlist");
    assert!(
        app.find_text("Playlist · Sample Channel · 5 videos")
            .is_some()
    );
}

#[test]
fn a_failed_page_offers_to_try_again() {
    let mut app = app();
    app.state_mut().search.set_text("anything");
    app.state_mut().submit_search();
    let id = app.state().top().id;
    app.state_mut()
        .videos_loaded(id, 0, Err(crate::api::Error::new("Couldn't reach ff.st.")));
    shot(&mut app, "failure");
    assert!(app.find_text("Couldn't reach ff.st.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    let PageKind::Feed(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.videos.loading && page.videos.error.is_none());
}

#[test]
fn signing_in_shows_what_to_do_and_can_be_cancelled() {
    let mut app = app();
    assert!(app.click(Role::Button, "Sign in"));
    assert!(matches!(app.state().account, Account::SigningIn(_)));
    shot(&mut app, "sign-in");
    assert!(app.find_text("Sign in to FF.ST").is_some());
    assert!(app.find_text("Contacting ff.st…").is_some());
    assert!(app.click(Role::Button, "Cancel"));
    assert!(matches!(app.state().account, Account::SignedOut));
    app.render_once();
    assert!(app.find_text("Sign in to FF.ST").is_none());
}

#[test]
fn a_narrow_window_takes_fewer_columns() {
    let mut app = crate::build({
        let mut state = State::new(Images::new(0));
        let home = state.pages[0].id;
        state.videos_loaded(home, 0, videos(1..7, 1));
        state
    })
    .logical_size(Size::new(640.0, 700.0));
    app.render_once();
    shot(&mut app, "narrow");
    assert!(click_card(&mut app, &media(3).name));
    let PageKind::Media(page) = top(&app) else {
        panic!("the card didn't open: {:?}", top(&app));
    };
    assert_eq!(page.key, "key3");
}

#[test]
fn addresses_on_the_site_open_their_pages() {
    let mut app = app();
    assert!(app.state_mut().open_address("https://ff.st/@sample/key7"));
    let PageKind::Media(page) = top(&app) else {
        panic!("not the media: {:?}", top(&app));
    };
    assert_eq!(
        (page.channel.as_str(), page.key.as_str()),
        ("sample", "key7")
    );
    // Nothing is known of it yet.
    shot(&mut app, "media-loading");
    assert_eq!(app.state().title(), "FF.ST");
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.media = Loadable::Ready(media(7));
    }
    assert_eq!(app.state().title(), format!("{} - FF.ST", media(7).name));

    assert!(app.state_mut().open_address("ff.st/@sample/~pl"));
    let PageKind::Playlist(page) = top(&app) else {
        panic!("not the playlist: {:?}", top(&app));
    };
    assert_eq!(page.playlist.key, "pl");
    app.render_once();
    assert!(app.find_text("Playlist · sample").is_some());
    assert!(!app.state_mut().open_address("https://example.com/@sample"));
    assert_eq!(app.state().pages.len(), 3);
}

#[test]
fn the_menu_bar_carries_the_shortcuts() {
    let mut app = app();
    app.state_mut().open_media(media(1));
    shot(&mut app, "menu-bar");
    assert!(app.find_text("Go").is_some() || app.find(Role::Button, "Go").is_some());
    // Alt+Left goes back.
    assert!(app.press_key_code(KeyCode::ArrowLeft, Modifiers::ALT));
    assert!(matches!(top(&app), PageKind::Feed(_)));
    // And does nothing with nowhere to go back to.
    app.render_once();
    app.press_key_code(KeyCode::ArrowLeft, Modifiers::ALT);
    assert_eq!(app.state().pages.len(), 1);

    // F11 is the View menu's: the whole screen (asked of the window,
    // which there isn't one of here).
    assert!(app.press_key_code(KeyCode::F11, Modifiers::default()));

    // F5 starts the page showing over.
    assert!(app.press_key_code(KeyCode::F5, Modifiers::default()));
    let PageKind::Feed(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.videos.items.is_empty() && page.videos.loading);
}

#[test]
fn the_stage_says_why_a_video_doesnt_play_and_offers_the_way_out() {
    fn set(app: &mut App<State>, playback: Playback) {
        if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
            page.playback = playback;
        }
    }
    let mut app = app();
    app.state_mut().open_media(media(1));

    // Waiting for the stream: nothing to press.
    set(&mut app, Playback::Starting);
    shot(&mut app, "stage-starting");
    assert!(app.find(Role::Button, "Play").is_none());
    assert!(app.find(Role::Button, "Try again").is_none());

    set(
        &mut app,
        Playback::Failed {
            message: "Couldn't reach ff.st: timed out".into(),
            adults_only: false,
        },
    );
    shot(&mut app, "stage-failed");
    assert!(app.find_text("Couldn't reach ff.st: timed out").is_some());
    assert!(app.find(Role::Button, "Try again").is_some());

    // The platform wants to hear the viewer is an adult first.
    set(
        &mut app,
        Playback::Failed {
            message: "This video is for adults.".into(),
            adults_only: true,
        },
    );
    shot(&mut app, "stage-adults");
    assert!(app.find_text("This video is for adults.").is_some());
    assert!(app.find(Role::Button, "I'm 18 or older: play").is_some());
    assert!(app.find(Role::Button, "Try again").is_none());
}

/// The app against the real platform, off-screen: the home feed and its
/// pictures arrive through the worker threads, a card opens its page, the
/// page's own requests come back, and its video plays (silenced; the
/// platform counts a view). `cargo test live -- --ignored`.
#[test]
#[ignore = "talks to ff.st"]
fn live_the_home_feed_and_a_media_page_load() {
    use std::time::{Duration, Instant};

    /// Run what the workers send back until `done` or a minute passed.
    fn wait_for(app: &mut App<State>, what: &str, done: impl Fn(&App<State>) -> bool) {
        let until = Instant::now() + Duration::from_secs(60);
        while !done(app) {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            app.run_pending();
            app.render_once();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    stipple::anim::set_reduced_motion(Some(true));
    let mut app = crate::build(State::new(Images::new(4)));
    let handle = app.handle();
    app.state_mut().attach(handle);
    app.render_once();
    wait_for(&mut app, "the home feed", |app| match top(app) {
        PageKind::Feed(page) => !page.videos.items.is_empty(),
        _ => false,
    });
    let PageKind::Feed(page) = top(&app) else {
        unreachable!()
    };
    let first = page.videos.items[0].clone();
    let thumbnail = first.thumbnail.clone().expect("a thumbnail");
    let images = app.state().images.clone();
    wait_for(&mut app, "the first thumbnail", |_| {
        images.get(&thumbnail).is_some()
    });
    shot(&mut app, "live-home");

    app.state_mut().muted = true;
    assert!(click_card(&mut app, &first.name));
    wait_for(&mut app, "the media and its comments", |app| {
        match top(app) {
            PageKind::Media(page) => {
                page.media.ready().is_some_and(|m| m.poster.is_some())
                    && page.comments.ready().is_some()
            }
            _ => false,
        }
    });
    let PageKind::Media(page) = top(&app) else {
        unreachable!()
    };
    let media = page.media.ready().unwrap().clone();
    assert_eq!(media.key, first.key);
    let poster = media.poster.clone().unwrap();
    wait_for(&mut app, "the poster", |_| images.get(&poster).is_some());

    // Its video plays, and the controls are its.
    let video = |app: &App<State>| match top(app) {
        PageKind::Media(page) => page.player().map(|p| p.video.clone()),
        _ => None,
    };
    wait_for(&mut app, "the video to play", |app| {
        video(app).is_some_and(|v| v.position() >= Duration::from_secs(1))
    });
    shot(&mut app, "live-media");
    let playing = video(&app).unwrap();
    assert!(playing.is_muted());
    assert!(app.click(Role::Button, "Pause"));
    assert!(!playing.is_playing());
    app.render_once();
    assert!(app.find(Role::Button, "Play").is_some());
    assert!(app.find(Role::Slider, "Position").is_some());

    // Its details, asked for from the picture's menu, and copied.
    let id = app.state().top().id;
    app.state_mut().toggle_stats(id);
    app.render_once();
    shot(&mut app, "live-stats");
    let stats = app.state().stats(id);
    let value = |name: &str| stats.iter().find(|(n, _)| *n == name).unwrap().1.clone();
    assert!(!value("Decoder").is_empty());
    assert!(
        value("Rendition").contains("kb/s"),
        "{}",
        value("Rendition")
    );
    assert!(value("Position").ends_with(" s"));
    app.state_mut().copy_stats(id);
    assert!(stipple::core::clipboard_text().contains(&format!("Decoder: {}\n", value("Decoder"))));
    app.state_mut().toggle_stats(id);
    drop(playing);

    // Its channel, from the page.
    let channel = media.channel.clone().expect("its channel");
    assert!(app.click(Role::Button, &format!("Channel {}", channel.name)));
    wait_for(&mut app, "the channel's videos", |app| match top(app) {
        PageKind::Channel(page) => !page.videos.items.is_empty(),
        _ => false,
    });
    shot(&mut app, "live-channel");
}

#[test]
fn the_icon_draws() {
    let icon = crate::icon();
    assert_eq!(icon.size(), PhysicalSize::new(256, 256));
    // The site's purple in the middle of an edge, a white arrow in the
    // middle, and nothing in the rounded-off corner.
    assert_eq!(icon.pixel(128, 6), Some([0x67, 0x67, 0xd6, 0xff]));
    assert_eq!(icon.pixel(150, 128), Some([0xf9, 0xf9, 0xf9, 0xff]));
    assert_eq!(icon.pixel(1, 1).map(|p| p[3]), Some(0));
    if let Some(dir) = std::env::var_os("FFST_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        icon.save_png(dir.join("icon.png")).unwrap();
    }
}

/// Signed in as the owner of the sample channel and of another.
fn owner_app() -> App<State> {
    let mut app = app();
    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.state_mut().mine = Loadable::Ready(vec![
        Channel {
            created: crate::format::now() - 86_400 * 800,
            ..channel()
        },
        Channel {
            id: "chan-2".into(),
            key: "second".into(),
            name: "Second Channel".into(),
            ..Channel::default()
        },
    ]);
    app
}

/// Click the last text field of the window: a dialog's, over the page.
fn click_last_field(app: &mut App<State>) -> bool {
    app.render_once();
    let tree = app.accessibility_tree().expect("a tree");
    let fields = tree
        .descendants()
        .into_iter()
        .filter(|n| n.role == Role::TextField)
        .count();
    click_field(app, fields - 1)
}

#[test]
fn my_channels_lists_them_and_makes_and_deletes_one() {
    let mut app = owner_app();
    app.state_mut().open_mine();
    let id = app.state().top().id;
    shot(&mut app, "my-channels");
    assert!(app.find_text("My channels").is_some());
    assert!(app.find_text("Sample Channel").is_some());
    assert!(app.find_text("@sample · created 2 years ago").is_some());
    assert!(app.find_text("Second Channel").is_some());

    // A channel opens as anyone sees it, or where it is managed.
    assert!(app.click(Role::Button, "View Second Channel"));
    let PageKind::Channel(page) = top(&app) else {
        panic!("not the channel: {:?}", top(&app));
    };
    assert_eq!(
        (page.key.as_str(), page.tab),
        ("second", ChannelTab::Videos)
    );
    app.state_mut().back();
    assert!(app.click(Role::Button, "Manage Sample Channel"));
    let PageKind::Channel(page) = top(&app) else {
        panic!("not the channel: {:?}", top(&app));
    };
    assert_eq!((page.key.as_str(), page.tab), ("sample", ChannelTab::All));
    app.state_mut().back();

    // A new one, by its name.
    assert!(app.click(Role::Button, "New channel"));
    shot(&mut app, "my-channels-new");
    assert!(click_last_field(&mut app));
    assert!(app.type_text("Third Channel"));
    assert!(app.click(Role::Button, "Create"));
    let PageKind::Mine(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.busy && page.name.text() == "Third Channel");
    app.state_mut().channel_created(
        id,
        Ok(Channel {
            id: "chan-3".into(),
            key: "third".into(),
            name: "Third Channel".into(),
            ..Channel::default()
        }),
    );
    shot(&mut app, "my-channels-made");
    assert!(app.find(Role::Button, "Manage Third Channel").is_some());
    assert!(app.find(Role::Button, "Create").is_none());

    // Deleting asks for the channel's name first. (Its button is off, as
    // the site's is: without it, the question is asked as it would.)
    if super::my_channels::DELETE_CHANNEL {
        assert!(app.click(Role::Button, "Delete Second Channel"));
    } else {
        assert!(app.find(Role::Button, "Delete Second Channel").is_none());
        let second = app.state().mine.ready().unwrap()[1].clone();
        app.state_mut().ask_delete(id, second);
    }
    shot(&mut app, "my-channels-delete");
    assert!(app.find_text("Delete channel").is_some());
    app.click(Role::Button, "Delete channel");
    let PageKind::Mine(page) = top(&app) else {
        unreachable!()
    };
    assert!(!page.busy);
    assert!(click_last_field(&mut app));
    assert!(app.type_text("Second Channel"));
    assert!(app.click(Role::Button, "Delete channel"));
    let PageKind::Mine(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.busy);
    app.state_mut().channel_deleted(id, "chan-2", Ok(()));
    app.render_once();
    assert!(app.find(Role::Button, "Manage Second Channel").is_none());
    assert!(app.find(Role::Button, "Manage Sample Channel").is_some());
    assert!(!app.state().owns("chan-2"));
}

#[test]
fn my_channels_says_when_there_is_none_or_no_answer() {
    let mut app = owner_app();
    app.state_mut().mine = Loadable::Ready(Vec::new());
    app.state_mut().open_mine();
    shot(&mut app, "my-channels-none");
    assert!(app.find_text("You have no channel yet.").is_some());
    assert!(app.find(Role::Button, "New channel").is_some());

    app.state_mut().mine = Loadable::Failed("Couldn't reach ff.st.".into());
    app.render_once();
    assert!(app.find_text("Couldn't reach ff.st.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    assert_eq!(app.state().mine, Loadable::Loading);
}

#[test]
fn a_channels_owner_sees_all_of_its_media_and_its_settings() {
    let mut app = owner_app();
    app.state_mut().open_channel("sample");
    let id = app.state().top().id;
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel());
    }
    app.state_mut().videos_loaded(id, 0, videos(1..4, 1));
    app.render_once();
    assert!(app.find_text("Public videos").is_some());
    assert!(app.click(Role::Button, "All videos"));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.tab == ChannelTab::All && page.owner.all.loading);

    let listed = |n: u32, visibility: &str, status: &str| Media {
        visibility: visibility.into(),
        status: status.into(),
        ..media(n)
    };
    app.state_mut().all_loaded(
        id,
        0,
        Ok(ApiPage {
            items: vec![
                listed(1, "public", "valid"),
                listed(2, "private", "valid"),
                listed(3, "unlisted", "processing"),
            ],
            pages: 1,
            total: 3,
        }),
    );
    shot(&mut app, "channel-all-videos");
    assert!(app.find_text("3 videos").is_some());
    // Each row says who can see its media, and whether it is ready.
    let row = |n: u32, standing: &str| format!("{}, {standing}", media(n).name);
    assert!(app.find(Role::Button, &row(1, "Public")).is_some());
    assert!(app.find(Role::Button, &row(2, "Private")).is_some());
    let unready = row(3, "Unlisted, This video is not ready yet");
    assert!(app.find(Role::Button, &unready).is_some());

    // Only those no playlist holds: the list starts over.
    assert!(app.click(Role::Button, "Not in a playlist"));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.owner.all.items.is_empty() && page.owner.all.loading);
    app.state_mut().all_loaded(
        id,
        1,
        Ok(ApiPage {
            items: vec![listed(2, "private", "valid")],
            pages: 1,
            total: 1,
        }),
    );
    assert!(click_card(&mut app, &row(2, "Private")));
    let PageKind::Media(page) = top(&app) else {
        panic!("the row didn't open its media: {:?}", top(&app));
    };
    assert_eq!(page.key, "key2");
    app.state_mut().back();

    // A failure there is tried again there.
    app.state_mut()
        .set_playlist_filter(id, crate::api::InPlaylist::Yes);
    app.state_mut()
        .all_loaded(id, 2, Err(crate::api::Error::new("Couldn't reach ff.st.")));
    app.render_once();
    assert!(app.find_text("Couldn't reach ff.st.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.owner.all.loading && page.owner.all.error.is_none());

    // Its settings: the name can be changed.
    assert!(app.click(Role::Button, "Settings"));
    shot(&mut app, "channel-settings");
    assert!(app.find_text("https://ff.st/@sample").is_some());
    assert!(app.find(Role::Button, "Upload icon…").is_some());
    assert!(app.find(Role::Button, "Upload banner…").is_some());
    assert!(app.click(Role::Button, "Rename"));
    shot(&mut app, "channel-renaming");
    assert!(click_last_field(&mut app));
    assert!(app.type_text(" II"));
    assert!(app.click(Role::Button, "Save"));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.owner.saving);
    assert_eq!(page.owner.name.text(), "Sample Channel II");
    app.state_mut()
        .channel_renamed(id, "chan-1", "Sample Channel II".into(), Ok(()));
    app.render_once();
    assert!(app.find(Role::Button, "Rename").is_some());
    assert_eq!(app.state().title(), "Sample Channel II - FF.ST");
    assert_eq!(
        app.state().mine.ready().unwrap()[0].name,
        "Sample Channel II"
    );
}

#[test]
fn a_channel_of_someone_else_has_no_owners_tabs() {
    let mut app = owner_app();
    app.state_mut().mine = Loadable::Ready(Vec::new());
    app.state_mut().open_channel("sample");
    let id = app.state().top().id;
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel());
        // Left on the owner's tab by who was its owner.
        page.tab = ChannelTab::All;
    }
    app.state_mut().videos_loaded(id, 0, videos(1..4, 1));
    app.render_once();
    assert!(app.find_text("Videos").is_some());
    assert!(app.find_text("All videos").is_none());
    assert!(app.find_text("Settings").is_none());
    // The public videos show instead.
    assert!(click_card(&mut app, &media(2).name));
}

/// The preferences as the platform would have answered: watching in
/// Japanese (its sound only) then English.
fn preferences() -> crate::app::Preferences {
    use crate::api::{Language, Profile, ProfileLanguage, Settings};
    let language = |id: &str, name: &str| Language {
        id: id.into(),
        name: name.into(),
    };
    let mine = |n: i64, language: &str, subtitles: bool| ProfileLanguage {
        id: format!("mpl-{n}"),
        language: language.into(),
        priority: n * 1000,
        subtitles,
    };
    crate::app::Preferences {
        profile: Profile {
            id: "mprf-1".into(),
            settings: Settings::default(),
        },
        languages: vec![mine(1, "ja-JP", false), mine(2, "en-US", true)],
        all: vec![
            language("de-DE", "Deutsche"),
            language("en-US", "English"),
            language("fr-FR", "Français"),
            language("ja-JP", "日本語"),
        ],
    }
}

#[test]
fn the_preferences_page_shows_the_settings_and_the_languages() {
    let mut app = app();
    // Nobody has preferences: the page doesn't open.
    app.state_mut().open_preferences();
    assert!(matches!(top(&app), PageKind::Feed(_)));

    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.state_mut().open_preferences();
    shot(&mut app, "preferences-loading");
    assert_eq!(app.state().title(), "Preferences - FF.ST");
    let id = app.state().top().id;
    app.state_mut().preferences_loaded(id, Ok(preferences()));
    shot(&mut app, "preferences");
    for text in [
        "Preferences",
        "Content Rating",
        "Autoplay Next",
        "Skip Intro/Outro",
        "Playback Quality",
        "Language Preferences",
        "日本語",
        "(ja-JP)",
        "English",
        "Audio only",
    ] {
        assert!(app.find_text(text).is_some(), "no {text:?}");
    }
    let page = |app: &App<State>| match top(app) {
        PageKind::Preferences(page) => page.preferences.ready().unwrap().clone(),
        other => panic!("not the preferences: {other:?}"),
    };
    let flags = |app: &App<State>| match top(app) {
        PageKind::Preferences(page) => (page.saving, page.busy),
        other => panic!("not the preferences: {other:?}"),
    };

    // Nothing to save until a menu says something else.
    assert!(!app.click(Role::Button, "Save"));
    assert!(app.click(Role::ComboBox, "Content Rating"));
    shot(&mut app, "preferences-menu");
    assert!(app.click(Role::ListItem, "Kids"));
    let PageKind::Preferences(shown) = top(&app) else {
        unreachable!()
    };
    assert_eq!(shown.chosen().unwrap().contents, "kids");
    assert!(app.click(Role::Button, "Save"));
    assert_eq!(flags(&app), (true, false));
    shot(&mut app, "preferences-saving");
    assert!(app.find(Role::Button, "Saving…").is_some());
    let mut saved = page(&app).profile;
    saved.settings.contents = "kids".into();
    app.state_mut().preferences_saved(id, Ok(saved));
    assert_eq!(page(&app).profile.settings.contents, "kids");
    app.render_once();
    assert!(app.find_text("Your preferences are saved.").is_some());

    // The first can't go further up; the second can, and the platform's
    // list then shows.
    assert!(!app.click(Role::Button, "Move 日本語 up"));
    assert!(app.click(Role::Button, "Move English up"));
    assert_eq!(flags(&app), (false, true));
    // Nothing else is sent meanwhile.
    shot(&mut app, "preferences-busy");
    assert!(!app.click(Role::Button, "Remove English"));
    let mut languages = page(&app).languages;
    languages.swap(0, 1);
    app.state_mut().languages_changed(id, Ok(languages));
    assert_eq!(flags(&app), (false, false));
    assert_eq!(page(&app).languages[0].language, "en-US");

    // A language's subtitles, and removing it.
    assert!(app.click(Role::Switch, "Subtitles in 日本語"));
    assert_eq!(flags(&app), (false, true));
    app.state_mut()
        .languages_changed(id, Err(crate::api::Error::new("No network")));
    app.render_once();
    assert!(app.find_text("No network").is_some());
    assert!(app.click(Role::Button, "Remove English"));
    assert_eq!(flags(&app), (false, true));
    let mut languages = page(&app).languages;
    languages.remove(0);
    app.state_mut().languages_changed(id, Ok(languages));

    // The menu offers the languages not listed, and adds the one chosen.
    assert!(!app.click(Role::Button, "Add"));
    assert!(app.click(Role::ComboBox, "Language to add"));
    shot(&mut app, "preferences-add");
    assert!(app.find(Role::ListItem, "日本語 (ja-JP)").is_none());
    assert!(app.click(Role::ListItem, "English (en-US)"));
    assert!(app.click(Role::Button, "Add"));
    assert_eq!(flags(&app), (false, true));
    app.state_mut().languages_changed(id, Ok(Vec::new()));
    shot(&mut app, "preferences-empty");
    assert!(app.find_text("No language preferences set.").is_some());

    // Signing out closes the page.
    app.state_mut().sign_out();
    assert!(matches!(top(&app), PageKind::Feed(_)));
}

#[test]
fn preferences_that_dont_load_offer_to_try_again() {
    let mut app = app();
    app.state_mut().account = Account::SignedIn {
        user: None,
        kept: Kept::SessionOnly,
    };
    app.state_mut().open_preferences();
    let id = app.state().top().id;
    app.state_mut()
        .preferences_loaded(id, Err(crate::api::Error::new("Couldn't reach ff.st.")));
    assert!(app.find_text("Couldn't reach ff.st.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    let PageKind::Preferences(page) = top(&app) else {
        unreachable!()
    };
    assert_eq!(page.preferences, Loadable::Loading);
}

/// Click the tab named `name`, found by its words.
fn click_tab(app: &mut App<State>, name: &str) -> bool {
    app.render_once();
    match app.find_text(name) {
        Some(tab) => app.click_at(tab.bounds.center()),
        None => false,
    }
}

/// The app signed in as the owner of the sample channel, on the page of
/// one of its videos.
fn managing_app(status: &str) -> App<State> {
    let mut app = app();
    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.state_mut().mine = Loadable::Ready(vec![channel()]);
    app.state_mut().open_media(Media {
        status: status.into(),
        width: 1920,
        height: 1080,
        ..media(3)
    });
    app
}

#[test]
fn only_the_owner_of_a_video_is_offered_to_manage_it() {
    let mut app = app();
    app.state_mut().open_media(media(3));
    app.render_once();
    assert!(app.find(Role::Button, "Manage").is_none());

    let mut app = managing_app("valid");
    app.render_once();
    assert!(app.click(Role::Button, "Manage"));
    assert!(matches!(top(&app), PageKind::Manage(_)));
    assert_eq!(app.state().title(), format!("{} - FF.ST", media(3).name));
    // Until the platform described it, there is nothing to edit.
    shot(&mut app, "manage-loading");
    assert!(app.find(Role::Button, "Save changes").is_none());
    let id = app.state().top().id;
    app.state_mut()
        .details_loaded(id, Err(crate::api::Error::new("Couldn't reach ff.st.")));
    app.render_once();
    assert!(app.find_text("Couldn't reach ff.st.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    let PageKind::Manage(page) = top(&app) else {
        unreachable!()
    };
    assert_eq!(page.details, Loadable::Loading);
    assert!(app.click(Role::Button, "Back"));
    assert!(matches!(top(&app), PageKind::Media(_)));
}

#[test]
fn the_owner_edits_and_deletes_their_video() {
    use crate::api::manage::{Chapter, Details, Language, Preview, Source, Stream, Variant};
    use crate::app::manage::{Confirm, ManagePage, ManageTab};

    fn page(app: &App<State>) -> &ManagePage {
        match top(app) {
            PageKind::Manage(page) => page,
            other => panic!("not the manage page: {other:?}"),
        }
    }
    let mut app = managing_app("valid");
    let media_page = app.state().top().id;
    app.state_mut().open_manage(media_page);
    let id = app.state().top().id;
    let texts = |text: &str| [("en-US".to_owned(), text.to_owned())].into();
    app.state_mut().details_loaded(
        id,
        Ok(Details {
            id: "chmed-3".into(),
            channel_id: "chan-1".into(),
            key: "key3".into(),
            status: "valid".into(),
            visibility: "unlisted".into(),
            audience: "all".into(),
            projection: "flat".into(),
            stereo: "mono".into(),
            name: texts("Tuning a piano by ear"),
            description: texts("Filmed over three mornings."),
            languages: vec![Language {
                code: "en-US".into(),
                name: "English".into(),
            }],
            width: 1920,
            height: 1080,
            duration: 680.0,
            views: 4_011,
            created: crate::format::now() - 86_400 * 3,
            license: "private".into(),
            region: "*".into(),
            default_preview: Some("chmpr-1".into()),
            access: "O".into(),
            ..Details::default()
        }),
    );
    shot(&mut app, "manage-details");
    assert!(app.find_text("Managing this video of yours").is_some());
    assert_eq!(page(&app).form.name.text(), "Tuning a piano by ear");
    assert!(app.find(Role::ComboBox, "Visibility").is_some());
    assert_eq!(page(&app).form.visibility.value(), "unlisted");
    assert!(app.find(Role::Button, "Save changes").is_some());

    // The title, typed over, is what saving sends.
    assert!(click_field(&mut app, 1));
    assert!(app.type_text(", again"));
    assert_eq!(page(&app).form.name.text(), "Tuning a piano by ear, again");
    assert!(app.click(Role::Button, "Save changes"));
    assert!(page(&app).busy);
    app.render_once();
    assert!(app.find(Role::Button, "Saving…").is_some());
    app.state_mut()
        .details_saved(id, Default::default(), Ok(()));
    shot(&mut app, "manage-saved");
    assert!(app.find_text("Saved.").is_some());

    // Thumbnails: the one the video shows is marked, and one is deleted
    // only once that was confirmed.
    assert!(click_tab(&mut app, "Thumbnails"));
    assert_eq!(page(&app).tab, ManageTab::Thumbnails);
    let preview = |n: u32| Preview {
        id: format!("chmpr-{n}"),
        picture: Some(format!("https://sample/thumb/{n}")),
        size: "1920x1080".into(),
        created: 0,
    };
    app.state_mut()
        .previews_loaded(id, Ok(vec![preview(1), preview(2)]));
    shot(&mut app, "manage-thumbnails");
    assert!(app.find_text("Shown · 1920x1080").is_some());
    // No video loaded here: no picture to make a thumbnail of.
    assert!(app.find(Role::Button, "Load the video").is_some());
    assert!(!app.click(Role::Button, "Use the current picture") || !page(&app).busy);
    assert!(app.click(Role::Button, "Delete the thumbnail"));
    assert!(matches!(page(&app).confirm, Some(Confirm::Preview(_))));
    shot(&mut app, "manage-thumbnail-delete");
    assert!(app.click(Role::Button, "No"));
    assert_eq!(page(&app).confirm, None);

    // Chapters: listed in order, added at a time written, changed in place.
    assert!(click_tab(&mut app, "Chapters"));
    let chapter = |id: &str, kind: &str, position: f64, name: &str| Chapter {
        id: id.into(),
        kind: kind.into(),
        position,
        name: name.into(),
    };
    app.state_mut().chapters_loaded(
        id,
        Ok(vec![
            chapter("a", "opening", 0.0, ""),
            chapter("b", "content", 90.0, "The first string"),
        ]),
    );
    shot(&mut app, "manage-chapters");
    assert!(app.find_text("The first string").is_some());
    assert!(app.find_text("Opening").is_some());
    assert!(app.click(Role::Button, "Add chapter"));
    // (Nowhere to add it: no time written, no video loaded.)
    assert!(!page(&app).busy);
    assert!(app.click(Role::Button, "Edit the chapter at 1:30"));
    shot(&mut app, "manage-chapter-edit");
    let (edited, draft) = page(&app)
        .edited_chapter
        .as_ref()
        .expect("a chapter edited");
    assert_eq!((edited.as_str(), draft.time.text()), ("b", "1:30"));
    assert!(app.click(Role::Button, "Save"));
    assert!(page(&app).busy);
    app.state_mut().chapters_changed(
        id,
        Some("b".into()),
        Ok(vec![chapter("b", "content", 90.0, "The second string")]),
    );
    app.render_once();
    assert!(app.find_text("The second string").is_some());
    assert!(app.click(Role::Button, "Delete the chapter at 0:00"));
    assert!(app.click(Role::Button, "Yes, delete the chapter at 0:00"));
    assert!(page(&app).busy);
    app.state_mut()
        .chapters_changed(id, Some("a".into()), Ok(Vec::new()));
    app.render_once();
    assert!(app.find_text("Opening").is_none());

    // Variants: the file, its streams, and a title for one.
    assert!(click_tab(&mut app, "Variants"));
    app.state_mut().variants_loaded(
        id,
        Ok(vec![Variant {
            id: "chmva-1".into(),
            created: crate::format::now() - 86_400 * 3,
            sources: vec![Source {
                filename: "piano-final.mp4".into(),
                blocked: false,
            }],
            streams: vec![
                Stream {
                    id: "s0".into(),
                    kind: "video".into(),
                    param: "h264".into(),
                    key: "0".into(),
                    enabled: true,
                    ..Stream::default()
                },
                Stream {
                    id: "s1".into(),
                    kind: "audio".into(),
                    param: "aac".into(),
                    key: "1".into(),
                    language: "en-US".into(),
                    enabled: false,
                    ..Stream::default()
                },
            ],
        }]),
    );
    shot(&mut app, "manage-variants");
    assert!(app.find_text("piano-final.mp4").is_some());
    assert!(app.find_text("Disabled").is_some());
    assert!(app.click(Role::Button, "Rename the audio stream 1 (en-US)"));
    assert_eq!(
        page(&app).edited_stream,
        Some(("chmva-1".into(), "s1".into()))
    );
    shot(&mut app, "manage-stream-rename");
    assert!(app.click(Role::Button, "Cancel"));
    assert_eq!(page(&app).edited_stream, None);

    assert!(click_tab(&mut app, "Info"));
    shot(&mut app, "manage-info");
    assert!(app.find_text("Ready").is_some());
    assert!(app.find_text("1920x1080").is_some());
    assert!(app.find_text("Everywhere").is_some());

    // Deleting asks first, and leaves for where the video was opened from.
    assert!(click_tab(&mut app, "Details"));
    assert!(app.click(Role::Button, "Delete video…"));
    shot(&mut app, "manage-delete");
    assert!(
        app.find_text("Are you sure you want to delete this video? This can't be undone.")
            .is_some()
    );
    assert!(app.click(Role::Button, "Cancel"));
    assert_eq!(page(&app).confirm, None);
    assert!(app.click(Role::Button, "Delete video…"));
    assert!(app.click(Role::Button, "Delete video"));
    assert!(page(&app).busy);
    app.state_mut().media_deleted(id, Ok(()));
    app.render_once();
    assert!(matches!(top(&app), PageKind::Feed(_)));
    assert!(app.find_text("The video was deleted.").is_some());
}

#[test]
fn a_video_being_prepared_says_so_instead_of_playing() {
    let mut app = managing_app("preparing");
    shot(&mut app, "media-preparing");
    assert!(app.find_text("This video is being prepared").is_some());
    assert!(app.find(Role::Button, "Play").is_none());
    // Its owner still gets to it.
    assert!(app.find(Role::Button, "Manage").is_some());

    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind)
        && let Some(media) = page.media.ready_mut()
    {
        media.status = "deleted".into();
    }
    app.render_once();
    assert!(app.find_text("This video has been deleted").is_some());

    // Ready: the stage is back.
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind)
        && let Some(media) = page.media.ready_mut()
    {
        media.status = "valid".into();
    }
    app.render_once();
    assert!(app.find(Role::Button, "Play").is_some());
}

// ---- Uploading -----------------------------------------------------------

mod upload {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::api::{self, Api, Uploaded};
    use crate::app::upload::{Uploader, Uploads};
    use crate::app::{FileState, UrlStage};

    fn own(n: u32) -> Channel {
        Channel {
            id: format!("chan-{n}"),
            key: format!("mine{n}"),
            name: format!("My channel {n}"),
            ..Channel::default()
        }
    }

    /// The app, signed in as someone with two channels, on the Upload page.
    fn app_uploading(uploads: Uploads) -> App<State> {
        let mut app = app();
        let state = app.state_mut();
        state.account = Account::SignedIn {
            user: Some(User { name: "Ada".into() }),
            kept: Kept::Stored,
        };
        state.mine = Loadable::Ready(vec![own(1), own(2)]);
        state.uploads = uploads;
        state.open_upload();
        app.render_once();
        app
    }

    /// Empty files to queue, in a folder of their own that goes with this.
    struct Files(PathBuf);

    impl Files {
        fn new(test: &str, names: &[&str]) -> Self {
            let dir = std::env::temp_dir().join(format!("ffst-{test}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for name in names {
                std::fs::write(dir.join(name), [0; 2000]).unwrap();
            }
            Files(dir)
        }

        fn paths(&self, names: &[&str]) -> Vec<PathBuf> {
            names.iter().map(|name| self.0.join(name)).collect()
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn state_of(app: &App<State>, name: &str) -> FileState {
        let items = &app.state().uploads.items;
        let item = items.iter().find(|i| i.name == name);
        item.unwrap_or_else(|| panic!("no {name}")).state.clone()
    }

    /// In place of the platform: half of each file arrives at once, the
    /// rest when `open` says, unless it is cancelled first. A file whose
    /// name starts with `bad` never makes it.
    #[derive(Default)]
    struct Fake {
        open: AtomicBool,
        /// How many are being sent, and the most that ever were.
        active: AtomicUsize,
        most: AtomicUsize,
    }

    impl Uploader for Fake {
        fn upload(
            &self,
            _: &Api,
            channel_id: &str,
            _: Option<&str>,
            path: &Path,
            cancel: &AtomicBool,
            sent: Box<dyn Fn(u64) + Send + Sync>,
        ) -> api::Result<Uploaded> {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(active, Ordering::SeqCst);
            sent(1000);
            let cancelled = loop {
                if cancel.load(Ordering::SeqCst) {
                    break true;
                }
                if self.open.load(Ordering::SeqCst) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            self.active.fetch_sub(1, Ordering::SeqCst);
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            if cancelled {
                return Err(api::Error::new("Cancelled"));
            }
            if name.starts_with("bad") {
                return Err(api::Error::new("The platform refused it."));
            }
            sent(2000);
            Ok(Uploaded {
                id: format!("chmed-{name}"),
                key: format!("{name}-in-{channel_id}"),
            })
        }
    }

    /// Run what the workers send back until `done`.
    fn wait_for(app: &mut App<State>, what: &str, done: impl Fn(&App<State>) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            app.run_pending();
            std::thread::sleep(Duration::from_millis(2));
        }
        app.render_once();
    }

    #[test]
    fn uploading_needs_an_account_and_a_channel() {
        let mut app = app();
        // Signed out, the menu's entry isn't there; asked for anyway, it
        // offers to sign in.
        app.state_mut().open_upload();
        assert!(matches!(top(&app), PageKind::Feed(_)));
        app.render_once();
        assert_eq!(
            app.state().toasts.items()[0].action_label(),
            Some("Sign in")
        );

        let mut app = app_uploading(Uploads::default());
        assert_eq!(app.state().title(), "Upload - FF.ST");
        app.state_mut().mine = Loadable::Ready(Vec::new());
        shot(&mut app, "upload-no-channel");
        assert!(app.find(Role::Button, "Open ff.st").is_some());
        assert!(app.find(Role::Button, "Choose a file…").is_none());

        app.state_mut().mine = Loadable::Loading;
        app.render_once();
        assert!(app.find(Role::Button, "Open ff.st").is_none());
        app.state_mut().mine = Loadable::Failed("ff.st couldn't be reached.".into());
        app.render_once();
        assert!(app.find_text("ff.st couldn't be reached.").is_some());
        assert!(app.find(Role::Button, "Try again").is_some());

        // The page is nobody's once signed out.
        app.state_mut().account = Account::SignedOut;
        shot(&mut app, "upload-signed-out");
        assert!(
            app.find_text("Sign in to upload videos to your channels.")
                .is_some()
        );
    }

    #[test]
    fn the_account_menu_opens_the_upload_page() {
        let mut app = app();
        app.state_mut().account = Account::SignedIn {
            user: Some(User { name: "Ada".into() }),
            kept: Kept::Stored,
        };
        app.state_mut().mine = Loadable::Ready(vec![own(1)]);
        app.render_once();
        let account = app.find_text("Account").expect("the Account menu");
        assert!(app.click_at(account.bounds.center()));
        app.render_once();
        shot(&mut app, "upload-menu");
        let entry = app.find_text("Upload").expect("its Upload entry");
        assert!(app.click_at(entry.bounds.center()));
        app.render_once();
        assert!(matches!(top(&app), PageKind::Upload));
        assert!(app.find(Role::Button, "Choose a file…").is_some());
        assert!(app.find_text("Drop video files here").is_some());
    }

    #[test]
    fn dropped_files_queue_and_upload_three_at_a_time() {
        let names = ["a.mp4", "bad.mkv", "c.mp4", "d.webm", "e.mov"];
        let files = Files::new("drop", &names);
        let fake = Arc::new(Fake::default());
        let mut app = app_uploading(Uploads::with_uploader(fake.clone()));
        // The workers report through the app; nothing else is asked of
        // the network here.
        let handle = app.handle();
        app.state_mut().handle = Some(handle);

        // Onto the second channel.
        app.state_mut().uploads.channel.set_selected(Some(1));
        app.render_once();
        let middle = Point::new(500.0, 400.0);
        assert!(app.drag_enter(middle, DragOffer::FILES));
        assert!(app.state().uploads.hover);
        assert!(app.drop_data(middle, &DropData::Files(files.paths(&names))));
        assert!(!app.state().uploads.hover);
        shot(&mut app, "upload-queued");
        for name in names {
            assert!(app.find_text(name).is_some(), "{name} isn't listed");
            assert_eq!(state_of(&app, name), FileState::Queued);
        }
        assert!(app.find_text("2.0 KB · to My channel 2").is_some());
        // Nothing leaves before it is told to.
        assert_eq!(fake.most.load(Ordering::SeqCst), 0);

        assert!(app.click(Role::Button, "Upload 5 files"));
        wait_for(&mut app, "three files half sent", |app| {
            let items = &app.state().uploads.items;
            items.iter().filter(|i| i.sent == 1000).count() == 3
        });
        shot(&mut app, "upload-uploading");
        assert_eq!(state_of(&app, "c.mp4"), FileState::Uploading);
        assert_eq!(state_of(&app, "d.webm"), FileState::Queued);
        assert!(app.find_text("Uploading… 50%").is_some());
        assert!(app.find(Role::ProgressBar, "Progress of a.mp4").is_some());
        assert!(app.find(Role::Button, "Uploading…").is_some());
        // One on its way can't be removed, only cancelled.
        assert!(app.find(Role::Button, "Remove a.mp4").is_none());
        assert!(app.find(Role::Button, "Remove d.webm").is_some());

        // Cancelling one makes room for the next.
        assert!(app.click(Role::Button, "Cancel c.mp4"));
        wait_for(&mut app, "c.mp4 to stop", |app| {
            state_of(app, "c.mp4") == FileState::Cancelled
                && state_of(app, "d.webm") == FileState::Uploading
        });
        assert_eq!(state_of(&app, "e.mov"), FileState::Queued);

        fake.open.store(true, Ordering::SeqCst);
        wait_for(&mut app, "the queue to empty", |app| {
            !app.state().uploads.uploading()
        });
        shot(&mut app, "upload-finished");
        assert_eq!(fake.most.load(Ordering::SeqCst), 3);
        assert_eq!(fake.active.load(Ordering::SeqCst), 0);
        for name in ["a.mp4", "d.webm", "e.mov"] {
            assert_eq!(state_of(&app, name), FileState::Done);
        }
        assert_eq!(
            state_of(&app, "bad.mkv"),
            FileState::Failed("The platform refused it.".into())
        );
        assert!(app.find_text("Failed: The platform refused it.").is_some());
        assert!(app.find_text("Cancelled").is_some());
        assert!(app.find(Role::Button, "Retry failed (2)").is_some());

        // The cancelled one, again, on its own.
        assert!(app.click(Role::Button, "Retry c.mp4"));
        wait_for(&mut app, "c.mp4 to arrive", |app| {
            state_of(app, "c.mp4") == FileState::Done
        });
        assert!(matches!(state_of(&app, "bad.mkv"), FileState::Failed(_)));

        assert!(app.click(Role::Button, "Remove bad.mkv"));
        app.render_once();
        assert!(app.find_text("bad.mkv").is_none());
        // All there: nothing left to send.
        assert!(app.find(Role::Button, "Upload").is_some());

        // A file that arrived opens as the video it became.
        app.state_mut().handle = None;
        assert!(app.click(Role::Button, "Open a.mp4"));
        let PageKind::Media(page) = top(&app) else {
            panic!("not its page: {:?}", top(&app));
        };
        assert_eq!(
            (page.channel.as_str(), page.key.as_str()),
            ("mine2", "a-in-chan-2")
        );
        assert!(app.click(Role::Button, "Back"));
        assert!(app.click(Role::Button, "Clear uploaded"));
        assert!(app.state().uploads.items.is_empty());
    }

    #[test]
    fn an_address_is_added_and_followed() {
        let mut app = app_uploading(Uploads::default());
        assert!(app.find(Role::Button, "Add").is_some());
        assert!(!app.state().can_add_from_url());

        // A link dropped on the page is the address, and names the video.
        let link = "https://example.com/files/Some.Show.S01E02.1080p.WEB-DL.mkv";
        let middle = Point::new(500.0, 400.0);
        assert!(app.drop_data(middle, &DropData::Text(format!(" {link}\n"))));
        assert_eq!(app.state().uploads.link.text(), link);
        assert_eq!(app.state().uploads.name.text(), "Some Show S01E02");
        // Typed, it does the same.
        app.state_mut().uploads.link.clear();
        app.state_mut().uploads.name.clear();
        app.render_once();
        // (The first field is the bar's search.)
        assert!(click_field(&mut app, 1));
        assert!(app.type_text("magnet:?xt=urn:btih:abc&dn=Other.Film.720p.mkv"));
        assert_eq!(app.state().uploads.name.text(), "Other Film");
        shot(&mut app, "upload-address");

        assert!(app.click(Role::Button, "Add"));
        assert_eq!(
            app.state().uploads.job.as_ref().map(|job| &job.stage),
            Some(&UrlStage::Starting)
        );
        app.render_once();
        assert!(app.find_text("The download is starting…").is_some());
        assert!(app.find(Role::Button, "Adding…").is_some());

        // What the platform would answer, as the thread following the job
        // hands it over.
        app.state_mut().url_started(1, Ok("job-1".into()));
        app.state_mut().url_polled(1, Ok(api::Job::Running), None);
        shot(&mut app, "upload-address-fetching");
        assert!(app.find_text("The download is under way…").is_some());
        app.state_mut().url_polled(1, Ok(api::Job::Failed), None);
        app.render_once();
        assert!(app.find_text("The download failed.").is_some());

        assert!(app.click(Role::Button, "Try again"));
        app.state_mut().url_started(2, Ok("job-2".into()));
        let done = api::Job::Done(vec!["chmed-9".into()]);
        app.state_mut()
            .url_polled(2, Ok(done), Some("other-film".into()));
        shot(&mut app, "upload-address-done");
        assert!(app.find_text("Added to My channel 1.").is_some());
        assert!(app.state().uploads.link.is_empty());
        assert!(app.click(Role::Button, "Open it"));
        let PageKind::Media(page) = top(&app) else {
            panic!("not its page: {:?}", top(&app));
        };
        assert_eq!(
            (page.channel.as_str(), page.key.as_str()),
            ("mine1", "other-film")
        );
    }
}

// ---- Playlists -------------------------------------------------------------

use crate::api::{ExternalLink, PlaylistItem, Visibility};
use crate::app::PlaylistDialog;

fn items(range: std::ops::Range<u32>) -> Vec<PlaylistItem> {
    range
        .enumerate()
        .map(|(i, n)| PlaylistItem {
            id: format!("chpli-{n}"),
            index: i as u64 + 1,
            media: media(n),
        })
        .collect()
}

fn playlist() -> Playlist {
    Playlist {
        id: "chpls-1".into(),
        channel_id: "chan-1".into(),
        key: "pl".into(),
        name: "Mornings".into(),
        items: 5,
        visibility: Some(Visibility::Private),
        name_text: "text-1".into(),
        links: vec![ExternalLink {
            id: "chpex-1".into(),
            provider: "IMDb".into(),
            title: "Mornings, the film".into(),
            url: "https://www.imdb.com/title/tt0111161".into(),
        }],
        ..Playlist::default()
    }
}

/// Sign in as the owner of the sample channel.
fn own(app: &mut App<State>) {
    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.state_mut().mine = Loadable::Ready(vec![channel()]);
}

/// The sample playlist's page, its five videos loaded.
fn open_playlist(app: &mut App<State>) -> u64 {
    app.state_mut()
        .open_playlist(playlist(), "Sample Channel".into());
    let id = app.state().top().id;
    app.state_mut()
        .playlist_items_loaded(id, 1, Ok(items(1..6)));
    app.render_once();
    app.render_once();
    id
}

/// The app in a window high enough to show a playlist under its video.
fn tall_app() -> App<State> {
    stipple::anim::set_reduced_motion(Some(true));
    let images = Images::new(0);
    for n in 0..10 {
        images.insert(&format!("https://sample/thumb/{n}"), picture(358, 180, n));
    }
    let mut app = crate::build(State::new(images)).logical_size(Size::new(1280.0, 1100.0));
    app.render_once();
    app
}

/// The keys of the videos of the playlist page showing, in their order.
fn order(app: &App<State>) -> Vec<String> {
    let PageKind::Playlist(page) = top(app) else {
        panic!("not a playlist: {:?}", top(app));
    };
    let items = page.items.ready().expect("its videos");
    items.iter().map(|i| i.media.key.clone()).collect()
}

/// The key of the video playing, and its place in the playlist it plays in.
fn playing(app: &App<State>) -> (String, Option<usize>) {
    let PageKind::Media(page) = top(app) else {
        panic!("not a video: {:?}", top(app));
    };
    (page.key.clone(), page.queue.as_ref().and_then(|q| q.at))
}

#[test]
fn the_following_page_lists_the_watchlist_and_the_channels() {
    use crate::api::playlists::Followed;
    let mut app = app();
    own(&mut app);
    app.state_mut().open_following();
    let id = app.state().top().id;
    let other = Followed {
        playlist: Playlist {
            id: "chpls-2".into(),
            channel_id: "chan-2".into(),
            name: "Evenings".into(),
            items: 1,
            followed: true,
            ..Playlist::default()
        },
        channel_name: "Elsewhere".into(),
    };
    app.state_mut().watchlist_loaded(id, Ok(vec![other]));
    shot(&mut app, "following-watchlist");
    assert!(app.find(Role::Button, "Playlist Evenings").is_some());
    assert!(app.find(Role::Button, "Playlist Mornings").is_none());

    // A playlist added to the watchlist from its own page is there too.
    open_playlist(&mut app);
    assert!(app.click(Role::Button, "Add to watchlist"));
    assert!(app.click(Role::Button, "Back"));
    app.render_once();
    assert!(app.find(Role::Button, "Playlist Mornings").is_some());
    shot(&mut app, "following-watchlist-added");

    // Taken out here, it says so, and can be put back.
    assert!(app.click(Role::Button, "Remove Mornings from watchlist"));
    app.render_once();
    assert!(
        app.find(Role::Button, "Add Mornings to watchlist")
            .is_some()
    );
    assert!(
        app.find(Role::Button, "Remove Evenings from watchlist")
            .is_some()
    );

    // Each opens its playlist.
    assert!(app.click(Role::Button, "Playlist Evenings"));
    let PageKind::Playlist(page) = top(&app) else {
        panic!("not the playlist: {:?}", top(&app));
    };
    assert_eq!(page.playlist.id, "chpls-2");
    assert_eq!(page.channel_name, "Elsewhere");
    assert!(app.click(Role::Button, "Back"));

    // The channels are a tab away.
    assert!(app.click(Role::Button, "Channels"));
    app.render_once();
    let followed = Channel {
        followed: true,
        ..channel()
    };
    if let Some(PageKind::Following(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channels = Loadable::Ready(vec![followed]);
    }
    shot(&mut app, "following-channels");
    assert!(app.find(Role::Button, "Channel Sample Channel").is_some());
    assert!(app.find(Role::Button, "Following").is_some());
}

#[test]
fn a_video_opened_from_a_playlist_plays_on_through_it() {
    let mut app = tall_app();
    let id = open_playlist(&mut app);
    shot(&mut app, "playlist-viewer");
    assert!(app.find(Role::Button, "IMDb: Mornings, the film").is_some());
    // Nothing of the owner's for somebody else.
    assert!(app.find(Role::Button, "Rename").is_none());
    assert!(
        app.find(Role::Button, &format!("Remove {}", media(1).name))
            .is_none()
    );

    assert!(app.click(Role::Button, &media(2).name));
    assert_eq!(playing(&app), ("key2".into(), Some(1)));
    shot(&mut app, "playlist-playing");
    assert!(app.find_text("2 of 5").is_some());
    let now = format!("Now playing: 2. {}", media(2).name);
    assert!(app.find_text(&now).is_some());
    assert!(app.find_text(&media(2).name).is_some());

    assert!(app.click(Role::Button, "Next"));
    assert_eq!(playing(&app), ("key3".into(), Some(2)));
    assert!(app.click(Role::Button, "Previous"));
    assert!(app.click(Role::Button, "Previous"));
    assert_eq!(playing(&app), ("key1".into(), Some(0)));
    // Still one page for the playlist's videos, over the playlist's.
    assert_eq!(app.state().pages.len(), 3);
    app.render_once();
    // Nothing before the first.
    app.click(Role::Button, "Previous");
    assert_eq!(playing(&app), ("key1".into(), Some(0)));

    // Another of its videos, from the list under the one playing.
    assert!(app.click(Role::Button, &format!("4. {}", media(4).name)));
    assert_eq!(playing(&app), ("key4".into(), Some(3)));
    // At its end, the next plays.
    let playing_page = app.state().top().id;
    app.state_mut().queue_step(playing_page, true);
    assert_eq!(playing(&app), ("key5".into(), Some(4)));
    app.render_once();
    assert!(app.find_text("5 of 5").is_some());

    assert!(app.click(Role::Button, "Playlist Mornings"));
    assert!(matches!(top(&app), PageKind::Playlist(_)));
    app.state_mut().back();
    app.state_mut().back();
    assert_eq!(app.state().top().id, id);
    app.render_once();
    assert!(app.click(Role::Button, "Play all"));
    assert_eq!(playing(&app), ("key1".into(), Some(0)));
}

#[test]
fn an_address_in_a_playlist_opens_the_video_there() {
    let mut app = app();
    assert!(app.state_mut().open_address("ff.st/@sample/~pl/2"));
    let id = app.state().top().id;
    shot(&mut app, "playlist-address-loading");
    app.state_mut()
        .queue_loaded(id, Ok(playlist()), Ok(items(1..6)));
    assert_eq!(playing(&app), ("key2".into(), Some(1)));
    shot(&mut app, "playlist-address");
    assert!(app.find_text("2 of 5").is_some());
    assert_eq!(app.state().title(), format!("{} - FF.ST", media(2).name));

    // One the playlist doesn't have says so, and can be asked for again.
    assert!(app.state_mut().open_address("ff.st/@sample/~pl/40"));
    let id = app.state().top().id;
    app.state_mut()
        .queue_loaded(id, Ok(playlist()), Ok(items(1..6)));
    app.render_once();
    assert!(app.find_text("This playlist has no video there.").is_some());
    assert!(app.click(Role::Button, "Try again"));
    let PageKind::Media(page) = top(&app) else {
        unreachable!()
    };
    assert_eq!(page.media, Loadable::Loading);
}

#[test]
fn the_owner_of_a_playlist_orders_and_empties_it() {
    let mut app = app();
    own(&mut app);
    open_playlist(&mut app);
    shot(&mut app, "playlist-owner");
    assert!(app.find(Role::Button, "Add videos").is_some());
    assert_eq!(order(&app), ["key1", "key2", "key3", "key4", "key5"]);

    assert!(app.click(Role::Button, &format!("Move down {}", media(1).name)));
    assert_eq!(order(&app), ["key2", "key1", "key3", "key4", "key5"]);
    app.render_once();
    assert!(app.click(Role::Button, &format!("Move up {}", media(3).name)));
    assert_eq!(order(&app), ["key2", "key3", "key1", "key4", "key5"]);
    app.render_once();

    // Dragged onto another, a video takes its place.
    let center = |app: &mut App<State>, n: u32| {
        let node = app.find(Role::Button, &media(n).name).expect("its row");
        node.bounds.center()
    };
    let (from, to) = (center(&mut app, 4), center(&mut app, 2));
    app.pointer_press(from);
    app.pointer_drag_to(Point::new(from.x, from.y - 20.0));
    app.pointer_drag_to(to);
    app.render_once();
    app.pointer_release(to);
    assert_eq!(order(&app), ["key4", "key2", "key3", "key1", "key5"]);
    app.render_once();

    // Taking one out asks first.
    assert!(app.click(Role::Button, &format!("Remove {}", media(3).name)));
    shot(&mut app, "playlist-remove");
    assert!(app.find_text("Remove this video?").is_some());
    assert_eq!(order(&app).len(), 5);
    assert!(app.click(Role::Button, "Remove from playlist"));
    assert_eq!(order(&app), ["key4", "key2", "key1", "key5"]);
    app.render_once();
    assert!(app.find_text("Remove this video?").is_none());
    assert!(
        app.find_text("Playlist · Sample Channel · 4 videos")
            .is_some()
    );
}

#[test]
fn the_owner_of_a_playlist_names_it_and_its_videos_and_links_it() {
    let mut app = app();
    own(&mut app);
    let id = open_playlist(&mut app);

    assert!(app.click(Role::Button, "Rename"));
    shot(&mut app, "playlist-rename");
    assert!(app.find_text("Rename the playlist").is_some());
    assert_eq!(app.state().playlist_ui.name.text(), "Mornings");
    // Its names, in the languages it has one in, come from the platform.
    app.click(Role::Button, "Save");
    assert!(!app.state().playlist_ui.busy);
    let opened = app.state().playlist_dialog_opened();
    let names = serde_json::json!({"en-US": "Mornings", "fr-FR": "Matins"});
    app.state_mut()
        .playlist_names_loaded(opened, Ok(names.as_object().unwrap().clone()));
    shot(&mut app, "playlist-rename-languages");
    assert!(app.find_text("Its name in").is_some());
    // The dialog's field is the second: the search field is the first.
    assert!(click_field(&mut app, 1));
    assert!(app.type_text("!"));
    assert!(app.state().playlist_ui.name.text().contains('!'));
    app.state_mut().playlist_ui.name.set_text("Evenings");
    app.render_once();
    assert!(app.click(Role::Button, "Save"));
    assert!(app.state().playlist_ui.busy);
    app.render_once();
    assert!(app.find(Role::Button, "Saving…").is_some());
    app.state_mut()
        .playlist_renamed(id, "Evenings".into(), Ok(()));
    app.render_once();
    assert!(app.find_text("Rename the playlist").is_none());
    assert!(app.find_text("Evenings").is_some());

    assert!(app.click(Role::Button, "Bulk rename videos"));
    app.state_mut().playlist_ui.find.set_text("#");
    app.state_mut().playlist_ui.replace.set_text("no. ");
    shot(&mut app, "playlist-bulk-rename");
    assert!(app.find_text("5 of 5 titles will change").is_some());
    let renamed = media(2).name.replace('#', "no. ");
    assert!(app.find_text(&renamed).is_some());
    assert!(app.click(Role::Button, "Rename 5 videos"));
    assert!(app.state().playlist_ui.busy);
    app.state_mut().bulk_renamed(id, 5, Vec::new());
    app.render_once();
    // The titles show as they were asked to be.
    assert!(app.find(Role::Button, &renamed).is_some());

    assert!(app.click(Role::Button, "External links"));
    shot(&mut app, "playlist-links");
    assert!(
        app.find_text("Enter the IMDb ID (e.g. tt0111161), or paste a link to the page.")
            .is_some()
    );
    assert!(app.click(Role::Button, "Remove Mornings, the film"));
    assert!(!app.state().playlist_ui.busy);
    app.render_once();
    assert!(app.click(Role::Button, "Remove it: Mornings, the film"));
    assert!(app.state().playlist_ui.busy);
    app.state_mut()
        .link_changed(id, "External link removed.", Ok(()));
    app.render_once();
    assert!(app.click(Role::Button, "Done"));
    assert_eq!(app.state().playlist_ui.dialog, None);
}

#[test]
fn the_owner_of_a_channel_sees_all_its_playlists_and_makes_one() {
    let mut app = app();
    app.state_mut().open_channel("sample");
    let id = app.state().top().id;
    let show = |app: &mut App<State>| {
        app.state_mut().set_channel_tab(id, ChannelTab::Playlists);
        if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind)
        {
            page.channel = Loadable::Ready(channel());
            page.playlists = Some(Loadable::Ready(vec![playlist()]));
        }
        app.render_once();
    };
    show(&mut app);
    // Somebody else's: its playlists, and no more.
    assert!(app.find(Role::Button, "Mornings").is_some());
    assert!(app.find(Role::Button, "New playlist").is_none());

    own(&mut app);
    show(&mut app);
    shot(&mut app, "channel-playlists-owner");
    assert!(app.find_text("1 playlist").is_some());
    assert!(app.click(Role::Button, "New playlist"));
    shot(&mut app, "playlist-new");
    assert!(app.find_text("On Sample Channel").is_some());
    // Nothing to make without a name.
    app.click(Role::Button, "Create");
    assert!(!app.state().playlist_ui.busy);
    // (After the bar's search field and the playlists' own.)
    assert!(click_last_field(&mut app));
    assert!(app.type_text("Evenings"));
    assert!(app.click(Role::Button, "Create"));
    assert!(app.state().playlist_ui.busy);
    assert_eq!(app.state().playlist_ui.name.text(), "Evenings");

    let made = Playlist {
        id: "chpls-2".into(),
        key: "ev".into(),
        name: "Evenings".into(),
        items: 0,
        links: Vec::new(),
        ..playlist()
    };
    app.state_mut()
        .playlist_created("Sample Channel".into(), Ok(made));
    let PageKind::Playlist(page) = top(&app) else {
        panic!("the new playlist didn't open: {:?}", top(&app));
    };
    assert_eq!(page.playlist.id, "chpls-2");
    let id = app.state().top().id;
    app.state_mut().playlist_items_loaded(id, 1, Ok(Vec::new()));
    shot(&mut app, "playlist-empty");
    assert!(app.find_text("No videos.").is_some());
    assert!(app.find_text("New playlist").is_none());
}

#[test]
fn an_owned_video_is_added_to_a_playlist() {
    let mut app = app();
    // Somebody else's video has no such button.
    app.state_mut().open_media(media(7));
    app.render_once();
    assert!(app.find(Role::Button, "Add to playlist").is_none());

    own(&mut app);
    app.render_once();
    assert!(app.click(Role::Button, "Add to playlist"));
    shot(&mut app, "playlist-add-to-loading");
    let opened = app.state().playlist_dialog_opened();
    app.state_mut()
        .playlist_choices_loaded(opened, Ok(vec![playlist()]));
    shot(&mut app, "playlist-add-to");
    assert!(app.click(Role::Button, "Add to Mornings"));
    assert_eq!(app.state().playlist_ui.dialog, None);
    assert_eq!(app.state().playlist_ui.added, ["chmed-7"]);
    app.state_mut()
        .added_to_playlist("chpls-1".into(), "Mornings".into(), Ok(()));
    app.render_once();
    assert!(app.find_text("Added to “Mornings”.").is_some());

    // From the playlist's page, among the channel's videos.
    let id = open_playlist(&mut app);
    assert!(app.click(Role::Button, "Add videos"));
    assert_eq!(
        app.state().playlist_ui.dialog,
        Some(PlaylistDialog::AddVideos { page_id: id })
    );
    let opened = app.state().playlist_dialog_opened();
    app.state_mut().addable_loaded(opened, videos(4..9, 2));
    shot(&mut app, "playlist-add-videos");
    let held = format!(
        "{} · in this playlist",
        crate::format::duration(media(4).duration)
    );
    assert!(app.find_text(&held).is_some());
    assert!(app.find(Role::Button, "Load more").is_some());
    assert!(app.click(Role::Button, &format!("Add {}", media(8).name)));
    assert_eq!(app.state().playlist_ui.added, ["chmed-8"]);
    app.render_once();
    assert!(
        app.find(Role::Button, &format!("Added {}", media(8).name))
            .is_some()
    );
    assert!(app.click(Role::Button, "Done"));
    assert_eq!(app.state().playlist_ui.dialog, None);
}

// ---- What an owner's pages have to do with each other ----------------------

/// The sample channel as the platform answers it to who may change it,
/// with a banner.
fn managed_channel() -> Channel {
    Channel {
        banner: Some("https://sample/banner".into()),
        manage: true,
        ..channel()
    }
}

/// Open the sample channel's page as the platform answered `channel` for
/// it; the page's id.
fn open_channel_as(app: &mut App<State>, channel: Channel) -> u64 {
    app.state_mut().open_channel("sample");
    let id = app.state().top().id;
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel);
    }
    app.state_mut().channel_seen(id);
    app.state_mut().videos_loaded(id, 0, videos(1..4, 1));
    app.render_once();
    id
}

#[test]
fn a_channel_the_platform_lets_one_change_is_ones_own() {
    let mut app = owner_app();
    app.state()
        .images
        .insert("https://sample/banner", picture(750, 250, 3));
    // Listed among nobody's: only the platform's word makes it theirs.
    app.state_mut().mine = Loadable::Ready(Vec::new());
    let id = open_channel_as(&mut app, managed_channel());
    shot(&mut app, "channel-banner");
    assert!(app.find_text("Public videos").is_some());
    assert!(app.find_text("All videos").is_some());
    assert!(app.find_text("Settings").is_some());
    let banner = app.find_text("The channel's banner").expect("the banner");
    // Across the window, in its own shape at most.
    assert_eq!(banner.bounds.size.width, 1280.0);
    assert_eq!(banner.bounds.size.height, 180.0);

    // Its videos go up from here: the Upload page opens on it.
    assert!(app.click(Role::Button, "Upload"));
    assert!(matches!(top(&app), PageKind::Upload));
    shot(&mut app, "channel-upload");
    assert_eq!(
        app.state().upload_channel().map(|c| c.id.as_str()),
        Some("chan-1")
    );
    assert!(app.find(Role::Button, "Choose a file…").is_some());
    app.state_mut().back();

    // The platform says otherwise the next time: the owner's tabs go.
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel());
    }
    app.state_mut().channel_seen(id);
    app.render_once();
    assert!(app.find_text("All videos").is_none());
    assert!(app.find(Role::Button, "Upload").is_none());
    // And a channel without a banner shows none.
    assert!(app.find_text("The channel's banner").is_none());
}

#[test]
fn the_owners_list_manages_adds_and_deletes_its_videos() {
    let mut app = owner_app();
    let id = open_channel_as(&mut app, channel());
    assert!(app.click(Role::Button, "All videos"));
    let listed = |n: u32, status: &str| Media {
        visibility: "private".into(),
        status: status.into(),
        ..media(n)
    };
    let all = vec![
        listed(1, "valid"),
        listed(2, "preparing"),
        listed(3, "valid"),
    ];
    let page = ApiPage {
        items: all,
        pages: 1,
        total: 3,
    };
    app.state_mut().all_loaded(id, 0, Ok(page));
    shot(&mut app, "channel-all-videos-actions");
    // One being encoded says so as its page does.
    let preparing = format!("{}, Private, This video is being prepared", media(2).name);
    assert!(app.find(Role::Button, &preparing).is_some());

    // Into a playlist, without leaving the list.
    let name = media(1).name;
    assert!(app.click(Role::Button, &format!("Add {name} to a playlist")));
    let adding = match &app.state().playlist_ui.dialog {
        Some(PlaylistDialog::AddTo { media }) => media.id.clone(),
        other => panic!("not asked which playlist: {other:?}"),
    };
    assert_eq!(adding, "chmed-1");
    app.state_mut().close_playlist_dialog();

    // Managed over its own page, as on the site.
    assert!(app.click(Role::Button, &format!("Manage {name}")));
    let PageKind::Manage(page) = top(&app) else {
        panic!("not managed: {:?}", top(&app));
    };
    assert_eq!(page.media_id, "chmed-1");
    assert!(app.click(Role::Button, "Back"));
    assert!(matches!(top(&app), PageKind::Media(_)));
    assert!(app.click(Role::Button, "Back"));

    // Deleted once that is confirmed.
    let name = media(3).name;
    assert!(app.click(Role::Button, &format!("Delete {name}")));
    shot(&mut app, "channel-all-videos-delete");
    assert!(
        app.find_text("Are you sure you want to delete this video? This can't be undone.")
            .is_some()
    );
    assert!(app.click(Role::Button, "Cancel"));
    let owner = |app: &App<State>| match top(app) {
        PageKind::Channel(page) => (page.owner.deleting.is_some(), page.owner.removing),
        other => panic!("not the channel: {other:?}"),
    };
    assert_eq!(owner(&app), (false, false));
    assert!(app.click(Role::Button, &format!("Delete {name}")));
    assert!(app.click(Role::Button, "Delete video"));
    assert_eq!(owner(&app), (true, true));
    app.render_once();
    assert!(app.find(Role::Button, "Deleting…").is_some());
    app.state_mut().listed_deleted(id, "chmed-3", Ok(()));
    app.render_once();
    assert_eq!(owner(&app), (false, false));
    assert!(app.find(Role::Button, &format!("Delete {name}")).is_none());
    assert!(app.find_text("2 videos").is_some());
    assert!(app.find_text("The video was deleted.").is_some());
    // Gone from the public list under it too.
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.videos.items.iter().all(|m| m.id != "chmed-3"));
}

#[test]
fn my_channels_uploads_to_each_and_deletes_none() {
    let mut app = owner_app();
    app.state_mut().open_mine();
    app.render_once();
    assert!(app.find(Role::Button, "Delete Sample Channel").is_none());
    assert!(app.click(Role::Button, "Upload to Second Channel"));
    assert!(matches!(top(&app), PageKind::Upload));
    assert_eq!(
        app.state().upload_channel().map(|c| c.id.as_str()),
        Some("chan-2")
    );
}

#[test]
fn what_is_uploaded_goes_into_the_playlist_chosen() {
    use crate::app::FileState;
    let mut app = owner_app();
    open_playlist(&mut app);
    if let Some(PageKind::Playlist(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.described = true;
    }
    app.render_once();
    assert!(app.click(Role::Button, "Upload to this playlist"));
    assert!(matches!(top(&app), PageKind::Upload));
    assert_eq!(
        app.state().upload_channel().map(|c| c.id.as_str()),
        Some("chan-1")
    );
    // The channel's playlists arrive: the one it was opened for is chosen,
    // for files and for an address.
    let other = Playlist {
        id: "chpls-2".into(),
        key: "show".into(),
        name: "Some Show".into(),
        ..playlist()
    };
    app.state_mut()
        .upload_playlists_loaded("chan-1", Ok(vec![other, playlist()]));
    shot(&mut app, "upload-to-playlist");
    let chosen = |app: &App<State>| {
        let uploads = &app.state().uploads;
        let id = |p: Option<&Playlist>| p.map(|p| p.id.clone());
        (id(uploads.file_playlist()), id(uploads.link_playlist()))
    };
    let mornings = Some("chpls-1".to_owned());
    assert_eq!(chosen(&app), (mornings.clone(), mornings.clone()));
    assert!(app.find_text("Add to playlist (optional)").is_some());

    app.state_mut()
        .queue_uploads(vec![("/videos/clip.mp4".into(), 2000)]);
    app.render_once();
    assert!(
        app.find_text("2.0 KB · to Sample Channel · in “Mornings”")
            .is_some()
    );
    assert!(app.click(Role::Button, "Upload 1 file"));
    let item = &app.state().uploads.items[0];
    assert_eq!(item.state, FileState::Uploading);
    assert_eq!(
        item.playlist.as_ref().map(|p| p.id.as_str()),
        Some("chpls-1")
    );

    // An address whose title names another playlist stays in the one the
    // page was opened for.
    assert!(click_field(&mut app, 1));
    assert!(app.type_text("https://example.com/Some.Show.S01E02.1080p.mkv"));
    assert_eq!(app.state().uploads.name.text(), "Some Show S01E02");
    assert_eq!(chosen(&app).1, mornings);
    assert!(app.find_text("Matched from the title.").is_none());
    assert!(app.click(Role::Button, "Add"));
    let job = app.state().uploads.job.as_ref().expect("a job");
    assert_eq!(
        job.playlist.as_ref().map(|p| p.id.as_str()),
        Some("chpls-1")
    );
    app.state_mut().url_started(1, Ok("job-1".into()));
    let done = crate::api::Job::Done(vec!["chmed-9".into()]);
    app.state_mut().url_polled(1, Ok(done), Some("ep2".into()));
    app.render_once();
    assert!(
        app.find_text("Added to Sample Channel, in “Mornings”.")
            .is_some()
    );
    // It opens as the playlist's: which video it is the playlist says.
    assert!(app.click(Role::Button, "Open it"));
    let PageKind::Media(page) = top(&app) else {
        panic!("not its page: {:?}", top(&app));
    };
    let queue = page.queue.as_ref().expect("the playlist it plays in");
    assert_eq!(
        (queue.channel.as_str(), queue.playlist.key.as_str()),
        ("sample", "pl")
    );
    let mut listed = items(1..3);
    listed[1].media.key = "ep2".into();
    let page = app.state().top().id;
    app.state_mut()
        .queue_loaded(page, Ok(playlist()), Ok(listed));
    assert_eq!(playing(&app), ("ep2".into(), Some(1)));
}

#[test]
fn an_address_goes_into_the_playlist_its_title_names_or_a_new_one() {
    let mut app = owner_app();
    app.state_mut().open_upload();
    let show = Playlist {
        id: "chpls-2".into(),
        name: "Some Show".into(),
        ..playlist()
    };
    app.state_mut()
        .upload_playlists_loaded("chan-1", Ok(vec![playlist(), show]));
    app.render_once();
    assert!(click_field(&mut app, 1));
    assert!(app.type_text("https://example.com/Some.Show.S01E02.1080p.mkv"));
    shot(&mut app, "upload-address-playlist");
    let link = |app: &App<State>| {
        let chosen = app.state().uploads.link_playlist();
        chosen.map(|p| p.name.clone())
    };
    assert_eq!(link(&app).as_deref(), Some("Some Show"));
    assert!(app.find_text("Matched from the title.").is_some());
    // The files' playlist is the user's own business.
    assert!(app.state().uploads.file_playlist().is_none());

    // A new one, named after the series, takes its place.
    assert!(app.click(Role::Button, "New playlist"));
    shot(&mut app, "upload-address-new-playlist");
    assert_eq!(app.state().uploads.new_playlist_name.text(), "Some Show");
    assert!(app.click(Role::Button, "Create the playlist"));
    assert!(app.state().uploads.creating_playlist);
    let made = Playlist {
        id: "chpls-3".into(),
        ..Playlist::default()
    };
    app.state_mut()
        .upload_playlist_created("chan-1", "Some Show".into(), Ok(made));
    app.render_once();
    let uploads = &app.state().uploads;
    assert!(!uploads.new_playlist && !uploads.link_playlist_guessed);
    assert_eq!(
        uploads.link_playlist().map(|p| p.id.as_str()),
        Some("chpls-3")
    );
    assert!(app.find_text("Matched from the title.").is_none());
    // Picked, it stays whatever the title becomes.
    app.state_mut().uploads.name.set_text("Mornings 4");
    app.state_mut().guess_link_playlist();
    assert_eq!(
        app.state().uploads.link_playlist().map(|p| p.id.as_str()),
        Some("chpls-3")
    );
}

// ---- Playlists: beside the video, a channel's list, moving, expressions ----

/// The sample playlist's page, `count` videos in it.
fn open_long_playlist(app: &mut App<State>, count: u32) -> u64 {
    let playlist = Playlist {
        items: u64::from(count),
        ..playlist()
    };
    app.state_mut()
        .open_playlist(playlist, "Sample Channel".into());
    let id = app.state().top().id;
    app.state_mut()
        .playlist_items_loaded(id, 1, Ok(items(1..count + 1)));
    app.render_once();
    app.render_once();
    id
}

/// Where the element with `role` named `name` is drawn.
fn bounds(app: &mut App<State>, role: Role, name: &str) -> Rect {
    app.render_once();
    let node = app.find(role, name);
    node.unwrap_or_else(|| panic!("no {role:?} named {name:?}"))
        .bounds
}

#[test]
fn a_playlist_shows_beside_its_video_in_a_short_window() {
    // The window the app opens in: 1280 by 800.
    let mut app = app();
    open_long_playlist(&mut app, 30);
    let id = app.state().top().id;
    app.state_mut().open_playlist_item(id, 19);
    shot(&mut app, "playlist-beside");
    assert_eq!(playing(&app), ("key20".into(), Some(19)));
    assert!(app.find_text("20 of 30").is_some());

    // Beside the video (the page's column ends with its Like button), all
    // of it within the window: nothing to scroll to.
    let column = bounds(&mut app, Role::Button, "Like").max_x();
    let title = bounds(&mut app, Role::Button, "Playlist Mornings");
    assert!(title.origin.x > column, "{title:?} {column}");
    for name in ["Previous", "Next"] {
        let button = bounds(&mut app, Role::Button, name);
        assert!(button.origin.x > column && button.max_y() < 800.0);
    }
    // Its list opens on the video playing, the ones around it in view.
    let now = format!("Now playing: 20. {}", media(20).name);
    let now = app.find_text(&now).expect("the one playing").bounds;
    assert!(
        now.origin.y > title.max_y() && now.max_y() < 760.0,
        "{now:?}"
    );
    assert!(
        app.find(Role::Button, &format!("1. {}", media(1).name))
            .is_none()
    );
    let next = format!("21. {}", media(21).name);
    assert!(bounds(&mut app, Role::Button, &next).max_y() < 800.0);
    // The page's heading still shows under the video.
    let heading = app.find_text(&media(20).name).expect("the title");
    assert!(heading.bounds.max_y() < 800.0);

    // Another from the list plays in its place, and the list follows.
    assert!(app.click(Role::Button, &next));
    assert_eq!(playing(&app), ("key21".into(), Some(20)));
    assert!(app.click(Role::Button, "Next"));
    assert_eq!(playing(&app), ("key22".into(), Some(21)));
    shot(&mut app, "playlist-beside-next");
    let now = format!("Now playing: 22. {}", media(22).name);
    let now = app.find_text(&now).expect("the one playing").bounds;
    assert!(
        now.origin.y > title.max_y() && now.max_y() < 760.0,
        "{now:?}"
    );
}

#[test]
fn a_playlist_goes_under_its_video_where_there_is_no_room_beside() {
    stipple::anim::set_reduced_motion(Some(true));
    let mut app = crate::build(State::new(Images::new(0))).logical_size(Size::new(820.0, 800.0));
    app.render_once();
    open_playlist(&mut app);
    let id = app.state().top().id;
    app.state_mut().open_playlist_item(id, 1);
    shot(&mut app, "playlist-under");
    let video = bounds(&mut app, Role::Button, "Play");
    let next = bounds(&mut app, Role::Button, "Next");
    // Under it and no wider than the page's column, its top (where it
    // stands, the ways on) in the window.
    assert!(
        next.origin.y > video.max_y() && next.max_y() < 800.0,
        "{next:?}"
    );
    app.scroll_by(600.0);
    let column = bounds(&mut app, Role::Button, "Like").max_x();
    assert!(bounds(&mut app, Role::Button, "Next").max_x() <= column);
    let now = format!("Now playing: 2. {}", media(2).name);
    assert!(app.find_text(&now).is_some());
    assert!(app.click(Role::Button, "Next"));
    assert_eq!(playing(&app), ("key3".into(), Some(2)));
}

#[test]
fn a_channels_playlists_page_in_as_the_list_is_scrolled_and_are_searched() {
    let mut app = app();
    app.state_mut().open_channel("sample");
    let id = app.state().top().id;
    if let Some(PageKind::Channel(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.channel = Loadable::Ready(channel());
    }
    app.state_mut().set_channel_tab(id, ChannelTab::Playlists);
    let named = |names: std::ops::Range<u32>, pages, total| {
        Ok(ApiPage {
            items: names
                .map(|n| Playlist {
                    id: format!("chpls-{n}"),
                    name: format!("Season {n}"),
                    ..playlist()
                })
                .collect(),
            pages,
            total,
        })
    };
    let epoch = app.state_mut().channel_playlists_epoch(id);
    app.state_mut()
        .channel_playlists_loaded(id, epoch, named(1..13, 2, 15));
    shot(&mut app, "channel-playlists-paged");
    assert!(app.find_text("15 playlists").is_some());
    assert!(app.find(Role::Button, "Season 1").is_some());
    // Somebody else's: nothing says who sees each.
    assert!(app.find(Role::Button, "New playlist").is_none());

    // Scrolled to its end, it asks for the next page.
    let listing = |app: &App<State>| match top(app) {
        PageKind::Channel(page) => (page.listing.loading, page.listing.page),
        other => panic!("not a channel: {other:?}"),
    };
    let list = bounds(&mut app, Role::Button, "Season 3").center();
    app.hover_at(list);
    for _ in 0..12 {
        app.scroll_by(400.0);
        app.render_once();
        app.run_pending();
    }
    assert_eq!(listing(&app), (true, 1));
    shot(&mut app, "channel-playlists-more");
    app.state_mut()
        .channel_playlists_loaded(id, epoch, named(13..16, 2, 15));
    app.render_once();
    app.render_once();
    assert!(app.find(Role::Button, "Season 15").is_some());
    app.run_pending();
    assert_eq!(listing(&app), (false, 2));

    // Searched from its field: the second, after the bar's.
    assert!(click_field(&mut app, 1));
    assert!(app.type_text("Season 1"));
    assert!(app.press_key(KeyInput::Enter));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert_eq!(page.listing.asked, "Season 1");
    let searched = app.state_mut().channel_playlists_epoch(id);
    assert_ne!(searched, epoch);
    app.state_mut()
        .channel_playlists_loaded(id, searched, named(10..13, 1, 3));
    shot(&mut app, "channel-playlists-searched");
    assert!(app.find_text("3 playlists").is_some());
    assert!(app.find(Role::Button, "Season 2").is_none());
    // The field is still the one typed in.
    assert!(app.type_text("1"));
    assert!(app.press_key(KeyInput::Enter));
    let found = app.state_mut().channel_playlists_epoch(id);
    app.state_mut()
        .channel_playlists_loaded(id, found, named(0..0, 0, 0));
    app.render_once();
    assert!(
        app.find_text("No playlist's name starts with “Season 11”.")
            .is_some()
    );
    assert!(app.click(Role::Button, "Clear"));
    let PageKind::Channel(page) = top(&app) else {
        unreachable!()
    };
    assert!(page.listing.asked.is_empty() && page.listing.loading);
}

#[test]
fn the_owner_moves_a_video_to_a_place_typed() {
    let mut app = app();
    own(&mut app);
    open_playlist(&mut app);
    let choose = format!("Choose a place for {}", media(4).name);
    assert!(app.click(Role::Button, &choose));
    shot(&mut app, "playlist-move");
    assert!(app.find_text("Move to position").is_some());
    assert!(app.find_text("Current position: 4").is_some());
    // Where it is already is nowhere to move it.
    app.click(Role::Button, "Move");
    assert!(app.state().playlist_ui.dialog.is_some());
    app.state_mut().playlist_ui.position.set_text("9");
    app.render_once();
    assert!(app.find_text("Enter a position from 1 to 5.").is_some());
    app.click(Role::Button, "Move");
    assert!(app.state().playlist_ui.dialog.is_some());
    app.state_mut().playlist_ui.position.set_text("");
    assert!(click_last_field(&mut app));
    assert!(app.type_text("1"));
    assert!(app.press_key(KeyInput::Enter));
    assert_eq!(app.state().playlist_ui.dialog, None);
    assert_eq!(order(&app), ["key4", "key1", "key2", "key3", "key5"]);
    app.render_once();
    assert!(app.find_text("Move to position").is_none());
}

#[test]
fn a_bulk_rename_takes_a_regular_expression_and_says_when_it_isnt_one() {
    let mut app = app();
    own(&mut app);
    let id = open_playlist(&mut app);
    assert!(app.click(Role::Button, "Bulk rename videos"));
    assert!(app.state().playlist_ui.regex);
    app.state_mut().playlist_ui.find.set_text(r"^(.*) #(\d+)$");
    app.state_mut().playlist_ui.replace.set_text("$2 - $1");
    shot(&mut app, "playlist-bulk-rename-regex");
    assert!(app.find_text("5 of 5 titles will change").is_some());
    let renamed = format!("2 - {}", media(2).name.trim_end_matches(" #2"));
    assert!(app.find_text(&renamed).is_some());

    app.state_mut().playlist_ui.find.set_text(r"(.*) #(\d+");
    shot(&mut app, "playlist-bulk-rename-unreadable");
    assert!(
        app.find_text("This isn't a regular expression the app reads: unclosed group.")
            .is_some()
    );
    assert!(app.find_text("5 of 5 titles will change").is_none());
    app.click(Role::Button, "Rename 0 videos");
    assert!(!app.state().playlist_ui.busy);
    // Read as it is written, the same finds nothing, and says no more.
    assert!(app.click(Role::Switch, "Regular expression"));
    assert!(!app.state().playlist_ui.regex);
    app.render_once();
    assert!(app.find_text("0 of 5 titles will change").is_some());
    assert!(app.click(Role::Switch, "Regular expression"));
    app.state_mut().playlist_ui.find.set_text(r"^(.*) #(\d+)$");
    app.render_once();
    assert!(app.click(Role::Button, "Rename 5 videos"));
    assert!(app.state().playlist_ui.busy);
    app.state_mut().bulk_renamed(id, 5, Vec::new());
    app.render_once();
    assert!(app.find(Role::Button, &renamed).is_some());
}

#[test]
fn a_playlist_is_added_to_the_watchlist_by_who_is_signed_in() {
    let mut app = app();
    open_playlist(&mut app);
    assert!(app.click(Role::Button, "Add to watchlist"));
    app.render_once();
    assert!(
        app.find_text("Sign in to keep playlists in your watchlist.")
            .is_some()
    );
    app.state_mut().account = Account::SignedIn {
        user: Some(User { name: "Ada".into() }),
        kept: Kept::Stored,
    };
    app.render_once();
    assert!(app.click(Role::Button, "Add to watchlist"));
    shot(&mut app, "playlist-followed");
    assert!(app.find(Role::Button, "Remove from watchlist").is_some());
    // The platform said no: it is not in it after all.
    app.state_mut()
        .playlist_followed("chpls-1", true, Err(crate::api::Error::new("No.")));
    app.render_once();
    assert!(app.find(Role::Button, "Add to watchlist").is_some());
}

/// A media page whose video is open and fed nothing: what stands around
/// the picture, without a stream. Says the page's id.
fn playing_app(seconds: u64) -> (App<State>, u64) {
    let mut app = app();
    app.state_mut().open_media(media(1));
    let id = app.state().top().id;
    let player = crate::player::Player::idle(Duration::from_secs(seconds));
    app.state_mut().playback_ready(id, Ok(Opened::bare(player)));
    // (It starts by itself, as it does for a page that shows.)
    media_page(&app).player().unwrap().video.pause();
    app.render_once();
    (app, id)
}

fn media_page(app: &App<State>) -> &crate::app::MediaPage {
    match top(app) {
        PageKind::Media(page) => page,
        _ => panic!("a media page shows"),
    }
}

#[test]
fn what_stands_over_the_picture_is_reached_by_role() {
    let (mut app, id) = playing_app(600);
    app.state_mut().toggle_stats(id);
    shot(&mut app, "stage-stats");
    assert!(app.find(Role::Button, "Copy the stats").is_some());
    assert!(app.find_text("@sample/key1").is_some());
    let playing = |app: &App<State>| media_page(app).player().unwrap().video.is_playing();
    // A press on the panel isn't one on the picture under it.
    let panel = app.find(Role::Group, "Stats for nerds").expect("the panel");
    app.click_at(Point::new(
        panel.bounds.max_x() - 4.0,
        panel.bounds.min_y() + 4.0,
    ));
    assert!(!playing(&app));
    // Its buttons are pressed, not the panel nor the picture.
    assert!(app.click(Role::Button, "Close the stats"));
    assert!(!media_page(&app).stats && !playing(&app));
    app.render_once();
    assert!(app.find(Role::Button, "Copy the stats").is_none());
    // And the picture is still there to press, under what waits over it.
    let picture = app.find(Role::Button, "Video").expect("the picture");
    app.click_at(picture.bounds.center());
    assert!(playing(&app));
}

fn chapter(kind: &str, position: f64, name: &str) -> crate::api::manage::Chapter {
    crate::api::manage::Chapter {
        id: format!("chmch-{position}"),
        kind: kind.into(),
        position,
        name: name.into(),
    }
}

/// A media page playing (see [`playing_app`]) a video of 25 minutes marked
/// as an episode is: an opening, its content, an ending.
fn episode_app() -> (App<State>, u64) {
    let (mut app, id) = playing_app(1500);
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.chapters = vec![
            chapter("content", 0.0, ""),
            chapter("opening", 60.0, ""),
            chapter("content", 150.0, "The heist"),
            chapter("ending", 1300.0, ""),
        ];
    }
    (app, id)
}

/// Where the video of the media page showing is, in seconds, once it is
/// at `expected` or a moment has passed: a seek is taken by the video's
/// own thread, a moment after it is asked.
fn position(app: &App<State>, expected: f64) -> f64 {
    let video = &media_page(app).player().expect("a player").video;
    for _ in 0..200 {
        if video.position().as_secs_f64() == expected {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    video.position().as_secs_f64()
}

/// The video stays at `seconds`: nothing took it elsewhere a moment ago.
fn stays(app: &App<State>, seconds: f64) -> bool {
    std::thread::sleep(Duration::from_millis(60));
    position(app, seconds) == seconds
}

/// Take the video to `seconds`, and have the app see it there.
fn seek(app: &mut App<State>, seconds: f64) {
    let video = &media_page(app).player().expect("a player").video;
    video.seek(Duration::from_secs_f64(seconds));
    assert_eq!(position(app, seconds), seconds);
    let id = app.state().top().id;
    app.state_mut().playback_tick(id);
    app.render_once();
}

#[test]
fn the_chapter_playing_is_named_and_an_opening_has_its_way_past() {
    let (mut app, _) = episode_app();
    assert!(app.find_text("•  Content").is_some());
    assert!(app.find(Role::Button, "Skip Opening").is_none());

    seek(&mut app, 61.0);
    shot(&mut app, "stage-opening");
    assert!(app.find_text("•  Opening").is_some());
    assert!(app.click(Role::Button, "Skip Opening"));
    assert_eq!(position(&app, 150.0), 150.0);
    app.render_once();
    assert!(app.find_text("•  The heist").is_some());
    assert!(app.find(Role::Button, "Skip Opening").is_none());

    // The ending is all that is left, and no video follows: nothing to
    // skip to.
    seek(&mut app, 1301.0);
    assert!(app.find_text("•  Ending").is_some());
    assert!(app.find(Role::Button, "Skip Ending").is_none());
    assert!(app.find(Role::Button, "Next Episode").is_none());

    // The stats say where it is.
    let id = app.state().top().id;
    let stats = app.state().stats(id);
    let chapter = stats.iter().find(|(name, _)| *name == "Chapter").unwrap();
    assert_eq!(chapter.1, "Ending (ending, 4 of 4)");
}

#[test]
fn openings_are_skipped_without_asking_where_the_profile_says() {
    let settings = |autoskip: &str| crate::api::Settings {
        autoskip: autoskip.into(),
        ..Default::default()
    };
    let (mut app, _) = episode_app();
    media_page(&app).player().unwrap().video.play();

    // As a profile is until its owner changes it (after the first
    // episode), a video played alone shows its opening.
    app.state_mut().keep_settings(Default::default());
    seek(&mut app, 61.0);
    assert!(stays(&app, 61.0));
    app.state_mut().keep_settings(settings("never"));
    seek(&mut app, 62.0);
    assert!(stays(&app, 62.0));

    app.state_mut().keep_settings(settings("always"));
    seek(&mut app, 61.0);
    assert_eq!(position(&app, 150.0), 150.0);
    // Gone back to, it plays: the button is there for it.
    seek(&mut app, 61.0);
    assert!(stays(&app, 61.0));
    assert!(app.find(Role::Button, "Skip Opening").is_some());
}

#[test]
fn the_seek_bar_shows_the_moment_under_the_pointer() {
    use stipple::platform::{ButtonState, Event, PointerButton};
    let (mut app, _) = episode_app();
    // A sheet of ten pictures across and thirty down, one every five
    // seconds: the video's 1500 seconds.
    let sprites = crate::api::Sprites {
        image: "https://sample/sprite".into(),
        width: 16,
        height: 9,
        columns: 10,
        rows: 30,
        interval: 5.0,
    };
    app.state()
        .images
        .insert(&sprites.image, picture(160, 270, 3));
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.sprites = Some(sprites);
    }
    app.render_once();
    assert!(media_page(&app).hover.is_none());

    // A tenth of the way along: 2:30, in the content, the fourth picture
    // of the fourth row.
    let bar = app.find(Role::Slider, "Position").expect("the bar").bounds;
    let at = Point::new(bar.min_x() + bar.width() * 0.1, bar.center().y);
    app.pointer_event(Event::PointerMoved { position: at });
    shot(&mut app, "stage-preview");
    let hover = media_page(&app).hover.expect("the pointer is over the bar");
    assert!((hover.fraction - 0.1).abs() < 0.001);
    assert!(app.find_text("2:30").is_some());
    assert!(app.find_text("The heist").is_some());
    let cut = media_page(&app)
        .preview
        .borrow()
        .as_ref()
        .map(|(from, tile)| (*from, tile.size()));
    assert_eq!(cut, Some(((0, 27), PhysicalSize::new(16, 9))));

    // A press there is still the seek bar's.
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.pointer_event(Event::PointerButton {
            button: PointerButton::Left,
            state,
            position: at,
        });
    }
    assert_eq!(position(&app, 150.0), 150.0);

    // The pointer gone, so is the preview.
    app.pointer_event(Event::PointerLeft);
    app.render_once();
    assert!(media_page(&app).hover.is_none());
    assert!(app.find_text("2:30").is_none());
}

/// The second video of the sample playlist, playing (see [`playing_app`])
/// and marked as an episode: a logo, an opening, its content, an ending
/// and what comes next week.
fn series_app() -> App<State> {
    let mut app = tall_app();
    open_playlist(&mut app);
    assert!(app.click(Role::Button, &media(2).name));
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        let player = crate::player::Player::idle(Duration::from_secs(1500));
        player.video.play();
        page.playback = Playback::Playing(player);
        page.chapters = vec![
            chapter("intro_logo", 0.0, ""),
            chapter("opening", 60.0, ""),
            chapter("content", 150.0, ""),
            chapter("ending", 1300.0, ""),
            chapter("next_ep_summary", 1400.0, ""),
        ];
    }
    app.render_once();
    app
}

#[test]
fn in_a_playlist_the_settings_say_what_plays_by_itself() {
    let settings = |autoplay_next: &str, autoskip: &str| crate::api::Settings {
        autoplay_next: autoplay_next.into(),
        autoskip: autoskip.into(),
        ..Default::default()
    };
    // For nobody, as on the site: the next video starts by itself, and
    // nothing is skipped without asking.
    let mut app = series_app();
    assert!(app.state().autoplays_next());
    seek(&mut app, 61.0);
    assert!(stays(&app, 61.0));
    assert!(app.find(Role::Button, "Skip Opening").is_some());

    // As a profile is until its owner changes it: openings are skipped
    // after a playlist's first video.
    app.state_mut().keep_settings(Default::default());
    seek(&mut app, 62.0);
    assert_eq!(position(&app, 150.0), 150.0);
    // The ending is all that is left of it: on to the next.
    seek(&mut app, 1301.0);
    assert_eq!(playing(&app), ("key3".into(), Some(2)));

    // Asked first: the ending has a button to the next, and plays.
    let mut app = series_app();
    app.state_mut().keep_settings(settings("ask", "never"));
    assert!(!app.state().autoplays_next());
    seek(&mut app, 61.0);
    assert!(stays(&app, 61.0));
    seek(&mut app, 1301.0);
    assert_eq!(playing(&app), ("key2".into(), Some(1)));
    assert!(app.find(Role::Button, "Skip Ending").is_none());
    assert!(app.click(Role::Button, "Next Episode"));
    assert_eq!(playing(&app), ("key3".into(), Some(2)));

    // Skipping without asking doesn't start the next video where that
    // is to be asked for.
    let mut app = series_app();
    app.state_mut().keep_settings(settings("never", "always"));
    seek(&mut app, 1301.0);
    assert!(stays(&app, 1301.0));
    assert_eq!(playing(&app), ("key2".into(), Some(1)));

    // The playlist's first video shows its opening.
    let mut app = series_app();
    app.state_mut().keep_settings(Default::default());
    assert!(app.click(Role::Button, "Previous"));
    assert_eq!(playing(&app), ("key1".into(), Some(0)));
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        let player = crate::player::Player::idle(Duration::from_secs(1500));
        player.video.play();
        page.playback = Playback::Playing(player);
        page.chapters = vec![chapter("opening", 0.0, ""), chapter("content", 90.0, "")];
    }
    seek(&mut app, 10.0);
    assert!(stays(&app, 10.0));
    assert!(app.find(Role::Button, "Skip Opening").is_some());
}

fn subtitles(tracks: &[&str]) -> Vec<crate::api::Subtitle> {
    tracks
        .iter()
        .map(|language| crate::api::Subtitle {
            title: String::new(),
            language: (*language).into(),
            format: crate::api::SubtitleFormat::Srt,
            url: format!("https://sample/subs/{language}"),
        })
        .collect()
}

fn watches(languages: &[(&str, bool)]) -> Vec<crate::api::ProfileLanguage> {
    languages
        .iter()
        .enumerate()
        .map(|(i, (language, subtitles))| crate::api::ProfileLanguage {
            id: format!("mprl-{i}"),
            language: (*language).into(),
            priority: i as i64,
            subtitles: *subtitles,
        })
        .collect()
}

/// A media page playing (see [`playing_app`]) what `opened` adds to a
/// video that came with nothing.
fn opened_app(sounds: &[&str], with: impl FnOnce(&mut Opened)) -> (App<State>, u64) {
    let mut app = app();
    app.state_mut().open_media(media(1));
    let id = app.state().top().id;
    let sounds = sounds
        .iter()
        .map(|language| crate::hls::Sound {
            url: format!("https://sample/audio/{language}.m3u8"),
            group: "audio".into(),
            name: String::new(),
            language: Some((*language).into()),
            default: false,
        })
        .collect();
    let player = crate::player::Player::idle_with(Duration::from_secs(600), sounds);
    let mut opened = Opened::bare(player);
    with(&mut opened);
    app.state_mut().playback_ready(id, Ok(opened));
    app.render_once();
    (app, id)
}

#[test]
fn subtitles_turned_on_again_are_the_viewers_not_the_first() {
    let selected = |app: &App<State>| media_page(app).subtitle.selected();
    let open = || {
        opened_app(&[], |opened| {
            opened.subtitles = subtitles(&["en-US", "fr-FR", "ja-JP"]);
            opened.languages = watches(&[("ja-JP", true)]);
        })
    };
    // The track their languages ask for shows; off and on again (C), it
    // is that one still.
    let (mut app, id) = open();
    assert_eq!(selected(&app), Some(3));
    app.state_mut().toggle_subtitles(id);
    assert_eq!(selected(&app), Some(0));
    assert!(app.state().subtitles_off);
    app.state_mut().toggle_subtitles(id);
    assert_eq!(selected(&app), Some(3));

    // One they chose from the menu comes back instead.
    assert!(app.click(Role::ComboBox, "Subtitles"));
    app.render_once();
    assert!(app.click(Role::ListItem, "fr-FR"));
    assert_eq!(selected(&app), Some(2));
    app.state_mut().toggle_subtitles(id);
    app.state_mut().toggle_subtitles(id);
    assert_eq!(selected(&app), Some(2));

    // A video opened with the subtitles off starts without, and C turns
    // on its viewer's track.
    app.state_mut().toggle_subtitles(id);
    let off = app.state().subtitles_off;
    let (mut app, id) = open();
    app.state_mut().subtitles_off = off;
    let player = crate::player::Player::idle(Duration::from_secs(600));
    let mut again = Opened::bare(player);
    again.subtitles = subtitles(&["en-US", "fr-FR", "ja-JP"]);
    again.languages = watches(&[("ja-JP", true)]);
    app.state_mut().playback_ready(id, Ok(again));
    assert_eq!(selected(&app), Some(0));
    app.state_mut().toggle_subtitles(id);
    assert_eq!(selected(&app), Some(3));
}

#[test]
fn a_stream_with_several_sounds_has_a_menu_of_them() {
    let sound = |app: &App<State>| {
        let player = media_page(app).player().unwrap();
        (player.sound(), player.sound_language().map(str::to_owned))
    };
    // One sound: nothing to choose.
    let (mut app, _) = opened_app(&["ja"], |_| {});
    assert!(app.find(Role::ComboBox, "Audio").is_none());

    // English understood without subtitles, anything else read in French.
    let (mut app, id) = opened_app(&["ja", "en"], |opened| {
        opened.subtitles = subtitles(&["fr-FR"]);
        opened.languages = watches(&[("en-US", false), ("fr-FR", true)]);
    });
    shot(&mut app, "stage-audio");
    assert_eq!(sound(&app), (Some(0), Some("ja".into())));
    assert_eq!(media_page(&app).subtitle.selected(), Some(1));
    assert!(app.click(Role::ComboBox, "Audio"));
    app.render_once();
    shot(&mut app, "stage-audio-menu");
    assert!(app.click(Role::ListItem, "Audio 2 (en)"));
    assert_eq!(sound(&app), (Some(1), Some("en".into())));
    // The subtitles follow the sound.
    assert_eq!(media_page(&app).subtitle.selected(), Some(0));
    let stats = app.state().stats(id);
    let track = stats
        .iter()
        .find(|(name, _)| *name == "Sound track")
        .unwrap();
    assert_eq!(track.1, "Audio 2 (en), 2 of 2");

    // A (as on the site) goes round them.
    app.state_mut().next_audio(id);
    assert_eq!(sound(&app), (Some(0), Some("ja".into())));
    assert_eq!(media_page(&app).audio.selected(), Some(0));
    assert_eq!(media_page(&app).subtitle.selected(), Some(1));
    // Not the subtitles the viewer chose themselves.
    app.state_mut().toggle_subtitles(id);
    app.state_mut().toggle_subtitles(id);
    app.state_mut().next_audio(id);
    assert_eq!(media_page(&app).subtitle.selected(), Some(1));
}

#[test]
fn the_speed_is_chosen_and_kept_for_the_next_video() {
    let rate = |app: &App<State>| media_page(app).player().unwrap().video.playback_rate();
    let (mut app, id) = playing_app(600);
    assert_eq!(rate(&app), 1.0);
    assert!(app.click(Role::ComboBox, "Speed"));
    app.render_once();
    shot(&mut app, "stage-speed");
    // The site's choices.
    for speed in ["0.75x", "1x", "1.25x", "1.5x"] {
        assert!(app.find(Role::ListItem, speed).is_some(), "{speed}");
    }
    assert!(app.click(Role::ListItem, "1.5x"));
    assert_eq!(rate(&app), 1.5);
    let stats = app.state().stats(id);
    assert!(stats.contains(&("Speed", "1.5x".into())));

    // The next video opens at it, and says so.
    let player = crate::player::Player::idle(Duration::from_secs(600));
    app.state_mut().playback_ready(id, Ok(Opened::bare(player)));
    assert_eq!(rate(&app), 1.5);
    assert_eq!(media_page(&app).speed.selected(), Some(3));
}

/// A video with two sounds, subtitles and a chapter, playing on its page
/// in a window of `size`: all four menus on its controls.
fn menus_app(size: Size, media: Media, length: u64) -> (App<State>, u64) {
    stipple::anim::set_reduced_motion(Some(true));
    let state = State::new(Images::new(0));
    let mut app = crate::build(state).logical_size(size);
    app.state_mut().open_media(media);
    let id = app.state().top().id;
    let sounds = [
        ("ja", ""),
        ("en", "English, with the director's commentary"),
    ]
    .map(|(language, name)| crate::hls::Sound {
        url: format!("https://sample/audio/{language}.m3u8"),
        group: "audio".into(),
        name: name.into(),
        language: Some(language.into()),
        default: false,
    });
    let player = crate::player::Player::idle_with(Duration::from_secs(length), sounds.into());
    let mut opened = Opened::bare(player);
    opened.subtitles = subtitles(&["fr-FR"]);
    opened.chapters = vec![chapter("content", 0.0, "A chapter with a rather long name")];
    app.state_mut().playback_ready(id, Ok(opened));
    app.render_once();
    (app, id)
}

/// The controls named are side by side in that order, none over the next,
/// all within the video's own width.
fn assert_side_by_side(app: &mut App<State>, controls: &[(Role, &str)]) {
    let stage = app.find(Role::Button, "Video").expect("the picture").bounds;
    let mut edge = stage.min_x();
    for (role, name) in controls {
        let bounds = match role {
            Role::Text => app.find_text(name),
            role => app.find(*role, name),
        }
        .unwrap_or_else(|| panic!("no {name}"))
        .bounds;
        assert!(bounds.min_x() >= edge, "{name} at {bounds:?}, after {edge}");
        edge = bounds.max_x();
    }
    assert!(edge <= stage.max_x(), "{edge} past {stage:?}");
}

#[test]
fn a_narrow_window_keeps_every_control_of_the_video() {
    // The smallest the window gets: the video is 320 across, and its menus
    // are behind one button.
    let (mut app, _) = menus_app(Size::new(640.0, 420.0), media(1), 600);
    shot(&mut app, "stage-narrowest");
    assert_side_by_side(
        &mut app,
        &[
            (Role::Button, "Pause"),
            (Role::Text, "0:00 / 10:00"),
            (Role::Button, "Mute"),
            (Role::Button, "Playback settings"),
            (Role::Button, "Full screen"),
        ],
    );
    assert!(app.find(Role::ComboBox, "Audio").is_none());
    assert!(app.find(Role::Slider, "Volume, 100%").is_none());

    // The button opens them over the picture, each saying its choice.
    assert!(app.click(Role::Button, "Playback settings"));
    shot(&mut app, "stage-narrowest-menus");
    let stage = app.find(Role::Button, "Video").expect("the picture").bounds;
    for menu in [
        "Audio: Audio 1 (ja)",
        "Subtitles: fr-FR",
        "Speed: 1x",
        "Quality: Auto",
    ] {
        let bounds = app.find(Role::Button, menu).expect(menu).bounds;
        assert!(stage.contains(bounds.center()), "{menu}: {bounds:?}");
        assert!(bounds.min_x() >= stage.min_x() && bounds.max_x() <= stage.max_x());
    }
    // One of them shows its choices, and a choice is the menu's.
    assert!(app.click(Role::Button, "Audio: Audio 1 (ja)"));
    shot(&mut app, "stage-narrowest-audio");
    assert!(app.find(Role::ListItem, "Audio 1 (ja)").is_some());
    assert!(app.click(
        Role::ListItem,
        "English, with the director's commentary (en)"
    ));
    assert_eq!(media_page(&app).audio.selected(), Some(1));
    assert_eq!(media_page(&app).folded, None);
    app.render_once();
    assert!(app.find(Role::Group, "Playback settings").is_none());

    // Back from one to them all; and a press on the picture puts them
    // away, and does no more.
    assert!(app.click(Role::Button, "Playback settings"));
    assert!(app.click(Role::Button, "Speed: 1x"));
    assert!(app.click(Role::Button, "All settings"));
    assert!(app.click(Role::Button, "Subtitles: fr-FR"));
    assert!(app.click(Role::ListItem, "Subtitles off"));
    assert_eq!(media_page(&app).subtitle.selected(), Some(0));
    assert!(app.state().subtitles_off);
    assert!(app.click(Role::Button, "Playback settings"));
    let playing = media_page(&app).player().unwrap().video.is_playing();
    let corner = Point::new(stage.min_x() + 20.0, stage.min_y() + 20.0);
    assert!(app.click_at(corner));
    assert_eq!(media_page(&app).folded, None);
    let video = &media_page(&app).player().unwrap().video;
    assert_eq!(video.is_playing(), playing);

    // An upright video is narrower still, and a long one's time longer:
    // the time says where it is only.
    let upright = Media {
        width: 1080,
        height: 1920,
        ..media(1)
    };
    let (mut app, _) = menus_app(Size::new(640.0, 420.0), upright, 5400);
    shot(&mut app, "stage-narrowest-upright");
    assert_side_by_side(
        &mut app,
        &[
            (Role::Button, "Pause"),
            (Role::Text, "0:00"),
            (Role::Button, "Mute"),
            (Role::Button, "Playback settings"),
            (Role::Button, "Full screen"),
        ],
    );

    // Wider, the one button leaves room for the volume's slider.
    let (mut app, _) = menus_app(Size::new(640.0, 700.0), media(1), 600);
    shot(&mut app, "stage-narrow");
    assert_side_by_side(
        &mut app,
        &[
            (Role::Button, "Pause"),
            (Role::Text, "0:00 / 10:00"),
            (Role::Button, "Mute"),
            (Role::Slider, "Volume, 100%"),
            (Role::Button, "Playback settings"),
            (Role::Button, "Full screen"),
        ],
    );

    // With room for them, the menus stand apart, and one that says more
    // than it has room for stays within its own box.
    let (mut app, _) = menus_app(Size::new(1280.0, 800.0), media(1), 600);
    let id = app.state().top().id;
    app.state_mut().pane_chosen(id, crate::app::Pane::Audio, 1);
    shot(&mut app, "stage-menus-apart");
    assert_side_by_side(
        &mut app,
        &[
            (Role::Button, "Pause"),
            (Role::Text, "0:00 / 10:00"),
            (Role::Button, "Mute"),
            (Role::ComboBox, "Audio"),
            (Role::ComboBox, "Subtitles"),
            (Role::ComboBox, "Speed"),
            (Role::ComboBox, "Quality"),
            (Role::Button, "Full screen"),
        ],
    );
    assert!(app.find(Role::Button, "Playback settings").is_none());
}

#[test]
fn the_systems_media_controls_are_told_what_plays_and_are_obeyed() {
    use stipple::platform::MediaCommand;
    // Nothing plays on the home feed.
    let mut home = app();
    assert_eq!(home.state().now_playing(), None);
    assert!(home.media_command(MediaCommand::Toggle));

    // The second video of a playlist of five.
    let mut app = series_app();
    let now = app.state().now_playing().expect("a video is open");
    assert_eq!(now.title, media(2).name);
    assert_eq!(now.artist, "Sample Channel");
    assert_eq!(now.artwork.as_deref(), Some("https://sample/thumb/2"));
    assert_eq!(now.length, Some(Duration::from_secs(1500)));
    assert!(now.playing && now.rate == 1.0);
    assert!(now.previous && now.next);
    assert!(now.commands().contains(&MediaCommand::Next));

    // Pause, play, and to a place.
    let playing = |app: &App<State>| app.state().now_playing().unwrap().playing;
    assert!(app.media_command(MediaCommand::Pause));
    assert!(!playing(&app));
    app.media_command(MediaCommand::Toggle);
    assert!(playing(&app));
    app.media_command(MediaCommand::Stop);
    assert!(!playing(&app));
    app.media_command(MediaCommand::SeekTo(Duration::from_secs(200)));
    assert_eq!(position(&app, 200.0), 200.0);
    app.media_command(MediaCommand::SeekForward(Duration::from_secs(10)));
    assert_eq!(position(&app, 210.0), 210.0);
    app.media_command(MediaCommand::SeekBackward(Duration::from_secs(10)));
    assert_eq!(position(&app, 200.0), 200.0);
    // Past the end is the end.
    app.media_command(MediaCommand::SeekTo(Duration::from_secs(9000)));
    assert_eq!(position(&app, 1500.0), 1500.0);

    // Through the playlist: the one before, where nothing is before it.
    app.media_command(MediaCommand::Previous);
    assert_eq!(playing_key(&app), "key1");
    app.media_command(MediaCommand::Previous);
    assert_eq!(playing_key(&app), "key1");
    app.media_command(MediaCommand::Next);
    assert_eq!(playing_key(&app), "key2");
    // (Nothing opens a video here: none plays.)
    assert_eq!(app.state().now_playing(), None);
    // One on its way is in the controls already, paused at its start.
    if let Some(PageKind::Media(page)) = app.state_mut().pages.last_mut().map(|p| &mut p.kind) {
        page.playback = Playback::Starting;
    }
    let now = app.state().now_playing().expect("a video is on its way");
    assert_eq!(now.title, media(2).name);
    assert!(!now.playing && now.position.is_zero());
    assert_eq!(now.length, Some(Duration::from_secs(469)));

    // A video played alone has nowhere to go.
    let (app, _) = playing_app(600);
    let now = app.state().now_playing().unwrap();
    assert!(!now.previous && !now.next && !now.playing);
    assert!(!now.commands().contains(&MediaCommand::Next));
    assert!(now.commands().contains(&MediaCommand::Toggle));
}

fn playing_key(app: &App<State>) -> String {
    playing(app).0
}

#[test]
fn the_app_is_in_the_media_controls_while_a_video_shows() {
    let (mut app, _) = playing_app(600);
    // (Without the app's handle the state touches nothing outside it:
    // given one here, after the pages are loaded, it has a session, which
    // reaches no system as no event loop runs.)
    assert!(!app.state().published());
    let handle = app.handle();
    app.state_mut().handle = Some(handle);
    app.render_once();
    assert!(app.state().published());
    // Told again, it is the same one.
    app.state().publish();
    assert!(app.state().published());
    // Back on the home feed, nothing plays: it leaves them.
    app.state_mut().back();
    app.render_once();
    assert!(!app.state().published());
}
