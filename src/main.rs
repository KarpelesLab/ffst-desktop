//! FF.ST for the desktop: browse, search and follow what's on ff.st.

mod api;
mod app;
mod auth;
mod format;
mod images;
mod view;

use stipple::platform::AppInfo;
use stipple::prelude::*;

use app::State;
use images::Images;

/// The app around `state`, not yet running.
fn build(state: State) -> App<State> {
    App::new(state, view::view)
        .title("FF.ST")
        // Also what the OS files the kept sign-in under.
        .app_info(
            AppInfo::new("st.ff.desktop")
                .name("FF.ST")
                .version(env!("CARGO_PKG_VERSION")),
        )
        .theme(Theme::dark())
        .logical_size(Size::new(1280.0, 800.0))
        .min_size(Size::new(640.0, 420.0))
}

fn main() {
    let app = build(State::new(Images::new(4))).remember_window("main");
    let handle = app.handle();
    let started = handle.clone();
    handle.update(move |s: &mut State| s.start(started));
    app.run();
}
