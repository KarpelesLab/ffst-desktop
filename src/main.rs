//! FF.ST for the desktop: browse, search and follow what's on ff.st.

mod api;
mod app;
mod auth;
mod format;
mod hls;
mod images;
mod player;
mod route;
mod timeline;
mod titles;
mod view;

use stipple::platform::AppInfo;
use stipple::prelude::*;

use app::State;
use images::Images;

/// The window's icon, drawn from the same picture the packages take
/// theirs from.
fn icon() -> Pixmap {
    stipple::render::Svg::parse(include_bytes!("../assets/icon.svg"))
        .expect("the icon is an SVG")
        .rasterize(PhysicalSize::new(256, 256), ImageFit::Contain)
}

/// The app around `state`, not yet running.
fn build(state: State) -> App<State> {
    App::new(state, view::view)
        .title("FF.ST")
        .icon(icon())
        // Also what the OS files the kept sign-in under.
        .app_info(
            AppInfo::new("st.ff.desktop")
                .name("FF.ST")
                .version(env!("CARGO_PKG_VERSION")),
        )
        .theme(Theme::dark())
        .menu(menu)
        .on_window_change(|s: &mut State, _, window| s.fullscreen = window.fullscreen)
        // The system's media controls, the keyboard's media keys, a headset.
        .on_media_command(State::media_command)
        .logical_size(Size::new(1280.0, 800.0))
        .min_size(Size::new(640.0, 420.0))
}

/// The menu bar: where the app's keyboard shortcuts live.
fn menu(state: &State) -> MenuBar<State> {
    let go = Menu::new("&Go")
        .item(
            MenuItem::new("&Back", State::back)
                .shortcut(Shortcut::key(KeyCode::ArrowLeft).alt())
                .enabled(state.can_go_back()),
        )
        .item(MenuItem::new("&Home", State::home).shortcut(Shortcut::key(KeyCode::Home).alt()))
        .item(MenuItem::for_window("&Search", State::focus_search).shortcut(Shortcut::cmd('f')))
        .item(MenuItem::new("&Reload", State::reload).shortcut(Shortcut::key(KeyCode::F5)))
        .separator()
        .item(MenuItem::new("&Quit", State::quit).shortcut(Shortcut::cmd('q')));
    let account = match state.signed_in() {
        true => Menu::new("&Account")
            .item(MenuItem::new("&Following", State::open_following))
            .item(MenuItem::new("My &channels", State::open_mine))
            .item(MenuItem::new("&Preferences", State::open_preferences))
            .item(MenuItem::new("&Upload", State::open_upload))
            .separator()
            .item(MenuItem::new("Sign &out", State::sign_out)),
        false => Menu::new("&Account").item(MenuItem::new("Sign &in", State::sign_in)),
    };
    let screen = if state.fullscreen {
        "Leave &Full Screen"
    } else {
        "&Full Screen"
    };
    let view = Menu::new("&View").item(
        MenuItem::new(screen, State::toggle_fullscreen).shortcut(Shortcut::key(KeyCode::F11)),
    );
    MenuBar::new().menu(go).menu(view).menu(account)
}

fn main() {
    // An address on the site to open on: `ffst-desktop https://ff.st/@channel/media`.
    let address = std::env::args().nth(1);
    if let Some(address) = &address
        && route::route(address).is_none()
    {
        eprintln!("usage: ffst-desktop [https://ff.st/@channel[/media]]");
        std::process::exit(2);
    }
    let app = build(State::new(Images::new(6))).remember_window("main");
    let handle = app.handle();
    let started = handle.clone();
    handle.update(move |s: &mut State| {
        s.start(started);
        if let Some(address) = address {
            s.open_address(&address);
        }
    });
    app.run();
}
