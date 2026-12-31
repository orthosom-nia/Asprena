//! The tutorial: one card per step, with a picture.
use asprena_core::theme::Theme;
use asprena_gui::{button, label, xy, Align, Color, Corners, Gui, Layer, Part, Rect, Shape, Stroke, Style, Xy};

use super::icons::{self, Icon};
use super::parts::{self, icon_button};
use crate::state::{AppState, SurfaceId};

/// What a page's picture shows.
#[derive(Clone, Copy)]
enum Picture {
    Welcome,
    Clicks,
    WristMenu,
    Toggle,
    Keyboard,
    Grab,
    Game,
    Done,
}

/// Pages in order: the panels start hidden, so the wrist menu comes before
/// showing panels and opening the keyboard (both explained wrist menu
/// first, shortcut second); clicking and moving them come after.
const STEPS: [(&str, &str, Icon, Picture); 8] = [
    ("tutorial.welcome", "tutorial.welcome_body", Icon::Sparkle, Picture::Welcome),
    ("tutorial.wrist_menu", "tutorial.wrist_menu_body", Icon::WristMenu, Picture::WristMenu),
    ("tutorial.toggle", "tutorial.toggle_body", Icon::Eye, Picture::Toggle),
    ("tutorial.keyboard", "tutorial.keyboard_body", Icon::Keyboard, Picture::Keyboard),
    ("tutorial.clicks", "tutorial.clicks_body", Icon::Gamepad, Picture::Clicks),
    ("tutorial.grab", "tutorial.grab_body", Icon::Grid, Picture::Grab),
    ("tutorial.game", "tutorial.game_body", Icon::Gamepad, Picture::Game),
    ("tutorial.done", "tutorial.done_body", Icon::Check, Picture::Done),
];

const BOTTOM_ROW: f32 = 36.0;

pub fn tutorial(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    if !state.tutorial.active {
        return;
    }
    let theme = &state.theme.clone();
    let (screen, scale) = (g.screen, g.pixels_per_point().max(0.5));
    let card = screen.inset(8.0 * scale);
    let round = Corners::all(18.0);
    let p = &mut g.part("tutorial", Layer::MAIN, screen);
    p.paint(Shape::rect_filled(card.shifted(xy(0.0, 6.0)), round, Color::black(90)));
    p.paint(Shape::rect_filled(card, round, parts::elevated(theme, 0.96)));
    p.paint(Shape::rect_stroke(card, round, Stroke::new(1.0, parts::border(theme, 0.85))));

    let p = &mut g.part("page", Layer::MAIN, card.inset(18.0 * scale));
    let step = state.tutorial.step.min(STEPS.len() - 1);
    let (title, body, icon, picture) = STEPS[step];
    p.row(|p| {
        p.right();
        if icon_button(p, theme, Icon::Close, 24.0 * scale, state.t("tutorial.skip"), false).clicked {
            finish(state);
        }
        p.left();
        let r = p.put(Xy::both(34.0 * scale));
        p.paint(Shape::circle_filled(r.middle(), 17.0 * scale, parts::accent(theme, 0.28)));
        icons::draw(r.inset(8.0), icon, parts::accent(theme, 1.0), 1.8, &mut |s| p.paint(s));
        p.stack(|p| {
            label(p, Style::size(24.0).color(parts::text(theme, 1.0)).of(state.t(title)));
            label(p, Style::size(12.0).color(parts::dim(theme, 0.82)).of(state.t("app.name")));
        });
    });
    p.space(10.0);
    label(p, Style::size(14.0).color(parts::text(theme, 0.92)).of(state.t(body)));
    if matches!(picture, Picture::WristMenu) {
        // Depends on whether the wrist menu is switched on.
        p.space(6.0);
        if state.cfg.wrist_menu.enabled {
            label(p, Style::size(13.0).color(parts::dim(theme, 1.0)).of(state.t("tutorial.wrist_menu_on")));
        } else {
            label(p, Style::size(14.0).color(parts::warning(theme, 1.0)).of(state.t("tutorial.wrist_menu_off")));
            if button(p, state.t("tutorial.wrist_menu_turn_on")).clicked {
                state.cfg.wrist_menu.enabled = true;
                state.mark_dirty();
            }
        }
    }
    if let (Picture::Game, Some(on)) = (picture, state.steamvr_keeps_from_game) {
        p.space(6.0);
        let (key, color) = if on { ("tutorial.game_on", parts::success(theme, 1.0)) } else { ("tutorial.game_off", parts::warning(theme, 1.0)) };
        label(p, Style::size(14.0).color(color).of(state.t(key)));
    }
    p.space(10.0);

    // The picture fills the card down to the bottom row, so pages with
    // less text get a larger picture instead of empty space.
    let height = (p.height() - BOTTOM_ROW - 34.0).max(100.0 * scale);
    let r = p.put(xy(p.width(), height));
    draw(p, r, picture, theme, scale);

    p.space(14.0);
    // One bottom row: progress dots on the left, buttons on the right (kept inside the card).
    let mut row = p.room();
    (row.right, row.bottom) = (row.right - 6.0, row.top + BOTTOM_ROW);
    p.row_at(row, |p| {
        p.right();
        if step + 1 < STEPS.len() {
            if button(p, state.t("tutorial.next")).clicked {
                state.tutorial.step += 1;
            }
        } else if button(p, state.t("app.close")).clicked {
            finish(state);
        }
        if step > 0 && button(p, state.t("tutorial.back")).clicked {
            state.tutorial.step -= 1;
        }
        p.left();
        for i in 0..STEPS.len() {
            let r = p.put(xy(14.0, 8.0));
            let color = if i == step { parts::accent(theme, 1.0) } else { parts::dim(theme, 0.5) };
            p.paint(Shape::circle_filled(r.middle(), 3.0, color));
        }
    });
}

fn finish(state: &mut AppState) {
    state.tutorial.active = false;
    state.cfg.tutorial_done = true;
    state.mark_dirty();
}

fn draw(p: &mut Part, rect: Rect, picture: Picture, theme: &Theme, scale: f32) {
    let round = Corners::all(10.0);
    p.paint(Shape::rect_filled(rect, round, parts::bg(theme, 0.55)));
    p.paint(Shape::rect_stroke(rect, round, Stroke::new(1.0, parts::border(theme, 0.6))));
    // Drawings are laid out for a 130 pt tall box; grow them with the box.
    let scale = scale * (rect.height() / (130.0 * scale)).clamp(1.0, 1.7);
    Drawing { p, theme, scale, center: rect.middle() }.show(picture);
}

/// Places and sizes are in units of `scale`, places from `center`.
struct Drawing<'a, 'b> {
    p: &'a mut Part<'b>,
    theme: &'a Theme,
    scale: f32,
    center: Xy,
}

impl Drawing<'_, '_> {
    fn at(&self, x: f32, y: f32) -> Xy {
        self.center + xy(x, y) * self.scale
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::centred(self.at(x, y), xy(w, h) * self.scale)
    }
    /// `round` in points.
    fn fill(&mut self, r: Rect, round: f32, color: Color) {
        self.p.paint(Shape::rect_filled(r, Corners::all(round), color));
    }
    fn line(&mut self, from: Xy, to: Xy, width: f32, color: Color) {
        self.p.paint(Shape::segment(from, to, Stroke::new(width, color)));
    }
    fn arrow(&mut self, from: Xy, x: f32, y: f32, color: Color) {
        for s in Shape::arrow(from, xy(x, y) * self.scale, Stroke::new(2.0, color)) {
            self.p.paint(s);
        }
    }
    fn text(&mut self, at: Xy, across: Align, text: &str, size: f32, color: Color) {
        self.p.text_at(at, (across, Align::Center), Style::size(size * self.scale).color(color).of(text));
    }

    /// A round controller button with its letter (lit = touched or pressed).
    fn button(&mut self, x: f32, letter: &str, lit: bool) {
        let color = if lit { parts::accent(self.theme, 0.55) } else { parts::accent(self.theme, 0.16) };
        let at = self.at(x, 0.0);
        self.p.paint(Shape::circle_filled(at, 15.0 * self.scale, color));
        self.text(at, Align::Center, letter, 15.0, parts::text(self.theme, 0.95));
    }
    /// A wrist menu button.
    fn tile(&mut self, at: Xy, icon: Icon, lit: bool) {
        let r = Rect::centred(at, Xy::both(40.0 * self.scale));
        let color = if lit { parts::accent(self.theme, 0.3) } else { parts::accent(self.theme, 0.16) };
        self.fill(r, 10.0 * self.scale, color);
        icons::draw(r.inset(10.0 * self.scale), icon, parts::text(self.theme, 0.95), 1.8, &mut |s| self.p.paint(s));
    }
    fn small(&mut self, x: f32, text: &str) {
        self.text(self.at(x, 0.0), Align::Center, text, 14.0, parts::dim(self.theme, 0.95));
    }
    /// Wrist menu button on the left, a divider, the shortcut (drawn after this) on the right.
    fn or_shortcut(&mut self, icon: Icon) {
        self.tile(self.at(-70.0, 0.0), icon, true);
        self.line(self.at(0.0, -30.0), self.at(0.0, 30.0), 1.0, parts::border(self.theme, 0.9));
    }

    fn show(&mut self, picture: Picture) {
        let (theme, scale) = (self.theme, self.scale);
        let accent = |alpha| parts::accent(theme, alpha);
        match picture {
            Picture::Welcome => {
                // A ray from the controller to a button on the card.
                let target = self.at(50.0, -14.0);
                self.fill(self.rect(50.0, -14.0, 84.0, 32.0), 6.0, accent(0.48));
                self.line(self.at(-90.0, 40.0), target, 2.0, accent(0.9));
                self.p.paint(Shape::circle_filled(target, 4.5, accent(0.95)));
            }
            Picture::Clicks => {
                // Touch A / X + trigger -> right button.
                self.button(-110.0, "A", true);
                self.button(-74.0, "X", true);
                self.small(-46.0, "+");
                // Trigger: a finger rest.
                self.fill(self.rect(-20.0, 0.0, 18.0, 40.0), 9.0 * scale, accent(0.7));
                self.arrow(self.at(8.0, 0.0), 34.0, 0.0, parts::dim(theme, 0.95));
                // A mouse with its right button lit.
                let mouse = self.rect(78.0, 0.0, 32.0, 46.0);
                self.fill(mouse, 15.0 * scale, parts::accent(theme, 0.16));
                let right = Rect::corners(xy(mouse.middle().x + 1.0, mouse.top), xy(mouse.right, mouse.top + 18.0 * scale));
                self.p.paint(Shape::rect_filled(right, Corners { right_top: 15.0 * scale, ..Corners::SQUARE }, accent(0.8)));
            }
            Picture::Game => {
                // A press goes to Asprena's keyboard and not to the game.
                self.button(0.0, "A", true);
                self.arrow(self.at(-22.0, 0.0), -34.0, 0.0, accent(0.9));
                self.tile(self.at(-84.0, 0.0), Icon::Keyboard, true);
                self.arrow(self.at(22.0, 0.0), 34.0, 0.0, parts::dim(theme, 0.6));
                self.line(self.at(30.0, -9.0), self.at(48.0, 9.0), 3.0, parts::warning(theme, 1.0));
                self.line(self.at(48.0, -9.0), self.at(30.0, 9.0), 3.0, parts::warning(theme, 1.0));
                self.tile(self.at(84.0, 0.0), Icon::Gamepad, false);
            }
            Picture::WristMenu => {
                // The wrist menu: a clock, then a row of buttons.
                self.fill(self.rect(0.0, 0.0, 250.0, 96.0), 14.0 * scale, parts::accent(theme, 0.10));
                self.text(self.at(-109.0, -26.0), Align::Min, "12:34", 18.0, parts::text(theme, 0.95));
                for (i, icon) in [Icon::Eye, Icon::Keyboard, Icon::Plus, Icon::Recenter, Icon::Settings].into_iter().enumerate() {
                    self.tile(self.at(-95.0 + i as f32 * 47.5, 20.0), icon, false);
                }
            }
            Picture::Toggle => {
                self.or_shortcut(Icon::Eye);
                self.button(52.0, "X", true);
                self.button(90.0, "X", true);
            }
            Picture::Keyboard => {
                self.or_shortcut(Icon::Keyboard);
                // Touch X, press the right stick twice.
                self.button(40.0, "X", true);
                self.small(66.0, "+");
                self.button(92.0, "R", false);
                self.p.paint(Shape::circle_stroke(self.at(92.0, 0.0), 20.0 * scale, Stroke::new(1.5, accent(0.8))));
                self.small(126.0, "x2");
            }
            Picture::Grab => {
                // A panel with arrows: up/down = farther/nearer, left/right = size.
                self.fill(self.rect(0.0, 0.0, 110.0, 56.0), 6.0, parts::accent(theme, 0.14));
                for (x, y, dx, dy) in [(-61.0, 0.0, -26.0, 0.0), (61.0, 0.0, 26.0, 0.0), (0.0, -32.0, 0.0, -14.0), (0.0, 32.0, 0.0, 14.0)] {
                    self.arrow(self.at(x, y), dx, dy, accent(0.9));
                }
            }
            Picture::Done => {
                let green = parts::success(theme, 1.0);
                self.p.paint(Shape::circle_stroke(self.center, 28.0 * scale, Stroke::new(2.0, green)));
                self.line(self.at(-13.0, 0.0), self.at(-3.0, 10.0), 3.0, green);
                self.line(self.at(-3.0, 10.0), self.at(14.0, -10.0), 3.0, green);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::clicks;

    #[test]
    fn its_buttons_work() {
        for (step, menu) in [(0, true), (1, true), (1, false), (7, true)] {
            let start = move |s: &mut AppState| {
                (s.tutorial.active, s.tutorial.step, s.cfg.tutorial_done, s.cfg.wrist_menu.enabled) = (true, step, false, menu);
                s.dirty = false;
            };
            let now = |s: &AppState| (s.tutorial.active, s.tutorial.step, s.cfg.tutorial_done, s.cfg.wrist_menu.enabled, s.dirty);
            let mut state = clicks::state();
            start(&mut state);
            let done = |s: &mut AppState| {
                let did = now(s);
                start(s);
                did != now(s)
            };
            let places = (0..65).flat_map(|y| (0..72).map(move |x| xy(x as f32 * 10.0 + 4.3, y as f32 * 8.0 + 3.3)));
            let n = clicks::count((SurfaceId::Tutorial, tutorial), (720, 520), 1.0, state, places, done);
            assert!(n > 20, "step {step}: {n}");
        }
    }
}
