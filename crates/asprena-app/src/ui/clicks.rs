//! For tests: presses everything on a screen.
use std::path::PathBuf;

use asprena_core::config::{AppPaths, Config};
use asprena_gui::{xy, Button, Event, Hand, Xy, Text};

use super::own::{Own, Screen};
use crate::render::dwrite::DirectWrite;
use crate::state::{AppState, SurfaceId};

pub fn state() -> AppState {
    let dir = PathBuf::new;
    let paths = AppPaths { config_dir: dir(), data_dir: dir(), log_dir: dir(), plugin_dir: dir(), assets_dir: dir(), portable: false, exe_dir: dir() };
    AppState::new(Config::default(), paths, None)
}

/// Scrolls and clicks at each of the `places`. `done` takes what that did out of the state
/// and tells whether it did anything. Returns how many clicks did.
pub fn count(
    (id, screen): (SurfaceId, Screen),
    size: (u32, u32),
    ppp: f32,
    mut state: AppState,
    places: impl IntoIterator<Item = Xy>,
    done: impl Fn(&mut AppState) -> bool,
) -> usize {
    let mut own = Own::new(id, screen, Text::shared(DirectWrite::new().unwrap()));
    let (mut time, mut clicks) = (0.0, 0);
    for at in places {
        let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: Button::Primary, pressed };
        // The bar of a list gets wider under the pointer, and the stick moves the list smoothly:
        // both end before the click.
        for events in [vec![Event::PointerMoved(Hand::MOUSE, at)], vec![Event::Scroll(Hand::MOUSE, xy(0.0, -30.0))], vec![], vec![], vec![], vec![button(true)], vec![button(false)]] {
            // Too slow for double clicks.
            time += 0.4;
            own.build(&mut state, size, ppp, true, events, &[], time);
        }
        clicks += usize::from(done(&mut state));
    }
    clicks
}
