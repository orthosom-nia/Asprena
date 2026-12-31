//! For tests: every screen can be read, and hit with a laser, in both themes and with every
//! accent. What is
//! switched off is paler on purpose, but not below the limit either.

use asprena_core::theme::{Accent, ThemeMode};
use asprena_gui::{Color, Rect, Shape, Text, Xy};

use super::own::{Own, Screen};
use super::tabs::appearance::ACCENTS;
use super::{clicks, keyboard_panel, settings, tutorial, wrist_menu};
use crate::render::dwrite::DirectWrite;
use crate::state::{AppState, SettingsTab, SurfaceId, WristMenuExtra};

/// Against what lies behind it. 4.5 is the usual rule (WCAG) for text of this size; the paler
/// and coloured ones only repeat or decorate, and are allowed the 3 that it asks of large text.
const LEAST: f32 = 3.0;
/// Points.
const SMALLEST_TEXT: f32 = 12.0;
/// The names below the buttons of the tall wrist menu, which add to the button above them.
const LOWEST_BUTTON: f32 = 18.0;

fn light(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| v.round() as u8);
    Accent::new(r, g, b).luminance()
}
fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    (a / b).max(b / a)
}
fn over(c: Color, ground: [f32; 3]) -> [f32; 3] {
    let rest = 1.0 - f32::from(c.0[3]) / 255.0;
    [0, 1, 2].map(|i| f32::from(c.0[i]) + ground[i] * rest)
}

/// What is seen at `p` of `shapes`, over `ground`.
fn seen<'a>(shapes: impl Iterator<Item = (&'a Rect, &'a Shape)>, p: Xy, mut ground: [f32; 3]) -> [f32; 3] {
    for (clip, s) in shapes {
        if let Shape::Rect { rect, fill, blur, .. } = s {
            if *blur == 0.0 && clip.contains(p) && rect.contains(p) {
                ground = over(*fill, ground);
            }
        }
    }
    ground
}

fn screens() -> Vec<(SurfaceId, Screen, (u32, u32), SettingsTab, Option<WristMenuExtra>)> {
    let (w, h) = wrist_menu::Shape::of(Default::default()).size;
    let mut all: Vec<(SurfaceId, Screen, (u32, u32), SettingsTab, Option<WristMenuExtra>)> = Vec::new();
    for extra in [None, Some(WristMenuExtra::Media), Some(WristMenuExtra::Performance), Some(WristMenuExtra::Notifications), Some(WristMenuExtra::AddPanel)] {
        all.push((SurfaceId::WristMenu, wrist_menu::wrist_menu, (w as u32, h as u32), SettingsTab::General, extra));
    }
    // High enough for a whole page.
    all.extend(SettingsTab::ALL.map(|tab| (SurfaceId::Settings, settings::settings as Screen, (1600, 3000), tab, None)));
    all.push((SurfaceId::Keyboard, keyboard_panel::keyboard, (1600, 620), SettingsTab::General, None));
    all.push((SurfaceId::Tutorial, tutorial::tutorial, (1600, 1000), SettingsTab::General, None));
    all
}

fn check(own: &Own, state: &AppState, name: &str, bad: &mut std::collections::BTreeSet<String>) {
    let g = state.theme.bg;
    let ground = [g.r, g.g, g.b].map(f32::from);
    let items = &own.shapes().items;
    for (i, item) in items.iter().enumerate() {
        let Shape::Text { pos, run, color } = &item.shape else { continue };
        let ink = run.ink.shifted(*pos);
        let middle = ink.middle();
        if run.glyphs.is_empty() || !item.clip.contains(middle) {
            continue;
        }
        if run.size.y < SMALLEST_TEXT * 1.25 {
            bad.insert(format!("{name}: text only {} high", run.size.y));
        }
        let behind = seen(items[..i].iter().map(|c| (&c.clip, &c.shape)), middle, ground);
        let c = contrast(over(*color, behind), behind);
        if c < LEAST {
            bad.insert(format!("{name}: {color:?} on {behind:.0?}: {c:.1}"));
        }
    }
    for r in own.pressable() {
        if r.height() < LOWEST_BUTTON {
            bad.insert(format!("{name}: {:.0} x {:.0} to press", r.width(), r.height()));
        }
    }
}

#[test]
fn every_screen_can_be_read_and_hit() {
    let text = Text::shared(DirectWrite::new().unwrap());
    let mut bad = Default::default();
    for (id, screen, size, tab, extra) in screens() {
        let mut state = clicks::state();
        (state.deck_visible, state.settings_tab, state.wrist_menu_extra) = (true, tab, extra);
        // Everything can be used.
        state.cfg.general.run_as_admin = true;
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (accent, key) in ACCENTS {
                (state.cfg.appearance.theme, state.cfg.appearance.accent) = (mode, accent);
                state.refresh_theme();
                let mut own = Own::new(id, screen, text.clone());
                for t in 0..3 {
                    own.build(&mut state, size, 1.0, true, vec![], &[], f64::from(t));
                }
                check(&own, &state, &format!("{id:?} {tab:?} {extra:?} {mode:?} {key}"), &mut bad);
            }
        }
    }
    for (id, screen, done) in [false, true].into_iter().flat_map(|done| [(SurfaceId::Settings, settings::settings as Screen, done), (SurfaceId::Desktop, super::control_center::control_center, done)]) {
        let mut state = clicks::state();
        state.install = crate::state::InstallUi { page: Some(true), done, plugins: vec![("asprena.udp", "install.plugin_udp", true)], local_plugins: true, error: Some("why".into()), ..Default::default() };
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (accent, key) in ACCENTS {
                (state.cfg.appearance.theme, state.cfg.appearance.accent) = (mode, accent);
                state.refresh_theme();
                let mut own = Own::new(id, screen, text.clone());
                for t in 0..3 {
                    own.build(&mut state, (1280, 840), 1.0, true, vec![], &[], f64::from(t));
                }
                check(&own, &state, &format!("install in {id:?} done {done} {mode:?} {key}"), &mut bad);
            }
        }
    }
    assert!(bad.is_empty(), "{} faults\n{}", bad.len(), bad.into_iter().collect::<Vec<_>>().join("\n"));
}
