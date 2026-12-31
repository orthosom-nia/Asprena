use asprena_core::notifications::{NotificationKind, Toast};
use asprena_gui::{xy, Color, Corners, Gui, Id, Laid, Layer, Part, React, Rect, Shape, Stroke, TextStyle};

use super::icons::{self, Icon};
use super::parts;
use crate::state::{AppState, SurfaceId, UiAction};

/// The newest four, below each other in the middle.
pub fn toasts(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let (screen, scale) = (g.screen, g.pixels_per_point().max(0.5));
    let width = (screen.width() - 32.0 * scale).min(400.0 * scale);
    let shown: Vec<Toast> = state.journal.toasts().iter().rev().take(4).cloned().collect();
    let mut y = 16.0 * scale;
    let p = &mut g.part("toasts", Layer::MAIN, screen);
    for (i, toast) in shown.iter().enumerate() {
        // The body wraps to at most BODY_ROWS rows; the card fits it.
        let body = p.gui.layout_text(&toast.notification.body, &cut(13.0, width - TEXT_X - PAD, BODY_ROWS));
        let height = (BODY_Y + body.size.y + PAD).max(68.0 * scale);
        let rect = Rect::new(xy(screen.middle().x - width / 2.0, y), xy(width, height));
        card(p, state, toast, rect);
        if p.react_as(Id::new(("toast", toast.notification.id, i)), rect, React::Click).clicked {
            state.push_action(UiAction::DismissToast(toast.notification.id));
        }
        y += height + 10.0 * scale;
    }
}

/// Breaks anywhere, for Japanese.
fn cut(size: f32, width: f32, rows: u32) -> TextStyle {
    TextStyle::new(size).clipped(width.max(1.0), rows)
}

fn card(p: &mut Part, state: &AppState, toast: &Toast, rect: Rect) {
    let (theme, n) = (&state.theme, &toast.notification);
    let (icon, color) = match n.kind {
        NotificationKind::Success => (Icon::Check, parts::success(theme, 1.0)),
        NotificationKind::Warning => (Icon::Warning, parts::warning(theme, 1.0)),
        NotificationKind::Error => (Icon::Warning, parts::danger(theme, 1.0)),
        NotificationKind::Plugin => (Icon::Plug, parts::accent(theme, 1.0)),
        NotificationKind::Media => (Icon::Play, parts::MEDIA),
        _ => (Icon::Info, parts::accent(theme, 1.0)),
    };
    let color = n.accent.map_or(color, |[r, g, b]| Color::rgb(r, g, b));
    let at = |x: f32, y: f32| xy(rect.left + x, rect.top + y);
    // The corners go round the badge.
    let round = Corners::all(PAD + BADGE / 2.0);
    p.paint(Shape::rect_filled(rect, round, parts::elevated(theme, 0.97)));
    p.paint(Shape::rect_stroke(rect, round, Stroke::new(1.0, color.times(0.55))));
    // A round badge; the ring around it is the time that is left.
    let middle = at(PAD + BADGE / 2.0, PAD + BADGE / 2.0);
    p.paint(Shape::circle_filled(middle, BADGE / 2.0, color.times(0.34)));
    icons::draw(Rect::centred(middle, xy(18.0, 18.0)), icon, color, 1.8, &mut |s| p.paint(s));
    let ring = BADGE / 2.0 + 3.0;
    p.paint(Shape::circle_stroke(middle, ring, Stroke::new(2.0, parts::border(theme, 0.7))));
    let left = 1.0 - toast.progress().clamp(0.0, 1.0);
    if left > 0.0 {
        let steps = (48.0 * left).ceil().max(2.0) as usize;
        let points: Vec<_> = (0..=steps)
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * left * i as f32 / steps as f32;
                xy(middle.x + ring * a.cos(), middle.y + ring * a.sin())
            })
            .collect();
        p.paint(Shape::line(points, Stroke::new(2.0, color)));
    }
    // Who sent it above, then the title, then the body.
    let line = rect.width() - TEXT_X - PAD;
    let mut text = |pos, text: &str, style, color| {
        let run = p.gui.layout_text(text, &style);
        p.paint(Laid { run, color }.at(pos));
    };
    text(at(TEXT_X, PAD - 2.0), &n.app_name, cut(11.5, line, 1), parts::dim(theme, 0.86));
    text(at(TEXT_X, PAD + 14.0), &n.title, cut(14.5, line, 1), parts::text(theme, 0.98));
    text(at(TEXT_X, BODY_Y), &n.body, cut(13.0, line, BODY_ROWS), parts::text(theme, 0.85));
}

/// Body rows shown on a toast; longer text ends in "…" (the wrist menu's history has it all).
const BODY_ROWS: u32 = 4;
/// Room around the card's content, the badge's width, where the text starts and where the body starts.
const PAD: f32 = 14.0;
const BADGE: f32 = 34.0;
const TEXT_X: f32 = PAD + BADGE + 14.0;
const BODY_Y: f32 = PAD + 38.0;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use asprena_core::config::{AppPaths, Config};
    use asprena_gui::text::FixedWidth;
    use asprena_gui::{Button, Event, Hand, Text};

    use super::*;
    use crate::ui::own::Own;

    #[test]
    fn a_click_dismisses_the_toast_under_it() {
        let dir = PathBuf::new;
        let paths = AppPaths { config_dir: dir(), data_dir: dir(), log_dir: dir(), plugin_dir: dir(), assets_dir: dir(), portable: false, exe_dir: dir() };
        let mut s = AppState::new(Config::default(), paths, None);
        let mut own = Own::new(SurfaceId::Toast, toasts, Text::shared(FixedWidth));
        s.toast("first", "a", NotificationKind::Info);
        s.toast("second", "b", NotificationKind::Error);
        let ids: Vec<_> = s.journal.toasts().iter().map(|t| t.notification.id).collect();
        let mut time = 0.0;
        // The newest is at the top. They are 400 wide in the middle, from 40.
        for (x, y, id) in [(200.0, 60.0, Some(ids[1])), (20.0, 60.0, None), (200.0, 150.0, Some(ids[0])), (200.0, 300.0, None)] {
            s.actions.clear();
            let at = xy(x, y);
            let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: Button::Primary, pressed };
            for events in [vec![Event::PointerMoved(Hand::MOUSE, at)], vec![button(true)], vec![button(false)]] {
                time += 0.1;
                own.build(&mut s, (480, 620), 1.0, true, events, &[], time);
            }
            let dismissed: Vec<_> = s.actions.iter().map(|a| if let UiAction::DismissToast(id) = a { *id } else { panic!() }).collect();
            assert_eq!(dismissed, Vec::from_iter(id), "at {x}, {y}");
        }
    }
}
