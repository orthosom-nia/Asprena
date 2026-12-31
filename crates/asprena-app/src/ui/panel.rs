//! A panel: its bar, what it shows without a capture, and the pointer. The captured window
//! itself is drawn behind all this by the renderer.
use asprena_core::config::PanelConfig;
use asprena_core::theme::Theme;
use asprena_gui::{label, xy, Align, Color, Corners, Gui, Layer, Part, Rect, Shape, Stroke, Style, Xy};

use super::icons::Icon;
use super::parts;
use super::wallpaper;
use crate::state::{AppState, CaptureStatus, SurfaceId, UiAction, PANEL_BAR_PX};

pub fn panel(g: &mut Gui, state: &mut AppState, id: SurfaceId) {
    let SurfaceId::Panel(index) = id else { return };
    let Some(cfg) = state.cfg.panels.get(index).cloned() else { return };
    let status = state.panels.get(index).map_or(CaptureStatus::Waiting, |p| p.status.clone());
    let theme = state.theme;
    let (screen, scale) = (g.screen, g.pixels_per_point().max(0.5));
    let bar = Rect::new(screen.left_top(), xy(screen.width(), if cfg.show_bar { PANEL_BAR_PX * scale } else { 0.0 }));
    let content = Rect::corners(bar.left_bottom(), screen.right_bottom());

    if !cfg.crop.is_identity() {
        // Crop guide lines are subtle; actual crop is applied by the capture layer.
        let (c, size) = (cfg.crop, content.size());
        let r = Rect::corners(content.left_top() + xy(size.x * c.left, size.y * c.top), content.right_bottom() - xy(size.x * c.right, size.y * c.bottom));
        g.part("crop", Layer::MAIN, screen).paint(Shape::rect_stroke(r, Corners::SQUARE, Stroke::new(1.0, parts::accent(&theme, 0.48))));
    }
    if !matches!(status, CaptureStatus::Live { .. }) {
        no_capture(g, state, &theme, content, scale);
    }
    if cfg.show_bar {
        let p = &mut g.part("bar", Layer::MAIN, bar);
        bar_ground(p, bar, &theme);
        p.row_at(bar, |p| bar_row(p, state, &theme, &cfg, &status, scale));
    }

    // Pointer dot: always visible in VR and when the desktop cursor is over the panel.
    if state.pointer.panel == Some(index) && state.pointer.active {
        let uv = state.pointer.uv;
        let at = screen.left_top() + xy(uv.x * screen.width(), uv.y * screen.height());
        if screen.contains(at) {
            let p = &mut g.part("cursor", Layer::TOOLTIP, screen);
            p.paint(Shape::circle_stroke(at, 7.0, Stroke::new(1.5, Color::black(120))));
            p.paint(Shape::circle_filled(at, 4.0, parts::accent(&theme, 1.0)));
            p.paint(Shape::circle_stroke(at, 4.0, Stroke::new(1.0, Color::WHITE)));
        }
    }
}

fn bar_ground(p: &mut Part, bar: Rect, theme: &Theme) {
    let round = Corners { left_top: 14.0, right_top: 14.0, left_bottom: 0.0, right_bottom: 0.0 };
    p.paint(Shape::rect_filled(bar, round, parts::elevated(theme, if theme.dark { 0.82 } else { 0.88 })));
    let y = bar.bottom - 0.5;
    p.paint(Shape::segment(xy(bar.left, y), xy(bar.right, y), Stroke::new(1.0, parts::border(theme, 0.65))));
    // Accent line on the left edge.
    let edge = Rect::new(bar.left_top(), xy(4.0, bar.height()));
    p.paint(Shape::rect_filled(edge, Corners { right_top: 0.0, ..round }, parts::accent(theme, 1.0)));
}

fn bar_row(p: &mut Part, state: &mut AppState, theme: &Theme, cfg: &PanelConfig, status: &CaptureStatus, scale: f32) {
    p.right();
    p.space(8.0);
    let lock = if cfg.locked { Icon::Lock } else { Icon::Unlock };
    // Drawn about as large as each other: the cross fills less of its square.
    for (icon, edge, key, on, action) in [
        (Icon::Close, 0.1, "panels.remove", false, UiAction::RemovePanel(cfg.id.clone())),
        (lock, 0.24, "panels.locked", cfg.locked, UiAction::ToggleLock(cfg.id.clone())),
        (Icon::Pin, 0.18, "panels.pinned", cfg.pinned, UiAction::TogglePin(cfg.id.clone())),
    ] {
        if parts::icon_button_in(p, theme, icon, 32.0 * scale, edge, state.t(key), on).clicked {
            state.push_action(action);
        }
    }
    if let CaptureStatus::Live { fps, width, height } = status {
        let live = format!("{width}×{height}  {fps:.0} fps");
        label(p, Style::size(12.0).color(parts::dim(theme, 0.93)).of(&live));
    }
    p.left();
    p.space(12.0);
    // Grip dots.
    let grip = p.put(xy(14.0, 22.0));
    for i in 0..6 {
        let (column, row) = ((i % 2) as f32, (i / 2) as f32);
        let at = xy(grip.left + 4.0 + column * 5.0, grip.middle().y - 5.0 + row * 5.0);
        p.paint(Shape::circle_filled(at, 1.2, parts::dim(theme, 0.65)));
    }
    let source = cfg.source.short_label();
    let title = if cfg.title.is_empty() { &source } else { &cfg.title };
    label(p, Style::size(14.0).color(parts::text(theme, 0.97)).of(title));
    p.space(4.0);
    let (kind, color) = match status {
        CaptureStatus::Live { .. } => (format!("· {source}"), parts::success(theme, 1.0)),
        CaptureStatus::Waiting => (format!("· {source} · waiting"), parts::warning(theme, 1.0)),
        CaptureStatus::Error(_) => ("· Capture error".to_string(), parts::danger(theme, 1.0)),
        CaptureStatus::Paused => (format!("· {source} · paused"), parts::dim(theme, 0.9)),
    };
    label(p, Style::size(12.0).color(parts::dim(theme, 0.95)).of(&kind));
    p.space(2.0);
    let dot = p.put(Xy::both(8.0));
    p.paint(Shape::circle_filled(dot.middle(), 3.0, color));
}

/// In place of a missing capture: the wallpaper or a grid, and what to do.
fn no_capture(g: &mut Gui, state: &mut AppState, theme: &Theme, area: Rect, scale: f32) {
    let wallpaper = wallpaper::shown(g, state);
    let screen = g.screen;
    let p = &mut g.part("no capture", Layer::MAIN, screen);
    p.paint(Shape::rect_filled(area, Corners::SQUARE, parts::sunken(theme, 0.55)));
    if let Some(w) = wallpaper {
        w.paint(p, area, Corners::SQUARE, parts::sunken(theme, 0.9));
    } else {
        let (step, line) = (48.0 * scale, Stroke::new(1.0, parts::border(theme, 0.3)));
        let steps = |from: f32, to: f32| std::iter::successors(Some(from), move |v| Some(v + step)).take_while(move |v| *v < to);
        for x in steps(area.left, area.right) {
            p.paint(Shape::segment(xy(x, area.top), xy(x, area.bottom), line));
        }
        for y in steps(area.top, area.bottom) {
            p.paint(Shape::segment(xy(area.left, y), xy(area.right, y), line));
        }
    }
    for (down, key, size, alpha) in [(0.0, "status.waiting_source", 24.0, 0.8), (30.0, "capture.add_hint", 12.0, 0.6)] {
        let at = area.middle() + xy(0.0, down * scale);
        p.text_at(at, (Align::Center, Align::Center), Style::size(size * scale).color(parts::dim(theme, alpha)).of(state.t(key)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::clicks;

    #[test]
    fn its_buttons_work() {
        for (locked, live) in [(false, false), (true, true)] {
            let mut state = clicks::state();
            state.cfg.panels[0].locked = locked;
            if live {
                state.panels[0].status = CaptureStatus::Live { width: 1920, height: 1080, fps: 60.0 };
            }
            let places = (0..9).flat_map(|y| (0..320).map(move |x| xy(x as f32 * 5.0 + 2.3, y as f32 * 6.0 + 1.3)));
            let done = |s: &mut AppState| !std::mem::take(&mut s.actions).is_empty();
            let clicks = clicks::count((SurfaceId::Panel(0), panel), (1600, 900), 1.0, state, places, done);
            assert!(clicks > 50, "{clicks}");
        }
    }
}
