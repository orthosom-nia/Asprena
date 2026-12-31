//! Draws the pictures in docs/ (settings, keyboard, wrist menu), in Japanese as the documents are.

use asprena_app::state::{AppState, SurfaceId, WristMenuExtra};
use asprena_core::config::{Config, Language};
use asprena_core::notifications::Notification;

#[path = "sample/docs.rs"]
mod docs;

/// Japanese from the start, as a saved setting (set_language would mark it unsaved).
fn start() -> AppState {
    let mut cfg = Config::default();
    cfg.general.language = Language::Ja;
    AppState::new(cfg, docs::paths(), None)
}

fn main() -> anyhow::Result<()> {
    let mut s = start();
    s.settings_open = true;
    docs::save("settings", SurfaceId::Settings, (1120, 1000), 1.0, s)?;

    let mut s = start();
    s.keyboard_open = true;
    s.keyboard.jis_hardware = true;
    docs::save("keyboard", SurfaceId::Keyboard, (1600, 620), 1.0, s)?;

    let mut s = start();
    s.wrist_menu_open = true;
    s.wrist_menu_extra = Some(WristMenuExtra::Notifications);
    s.deck_visible = true;
    s.journal.push(Notification::new("Discord", "ミア", "21:30 に集合でいい？"));
    // A fixed clock, so the picture is the same every time it is made.
    let now = asprena_core::time::LocalTime::fixed(2026, 12, 17, 21, 30, 0);
    s.now = now;
    for n in s.journal.history_mut() {
        n.timestamp = now;
    }
    docs::save("watch", SurfaceId::WristMenu, (400, 344), 1.0, s)
}
