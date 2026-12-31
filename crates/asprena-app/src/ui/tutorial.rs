//! The tutorial: one card per step. Most steps ask for something, and go on once it is done.
use std::time::{Duration, Instant};

use asprena_core::theme::Theme;
use asprena_gui::{button, label, xy, Align, Button, Color, Corners, Gui, Hand, Layer, Part, PushButton, Rect, Shape, Stroke, Style, Xy};

use super::icons::{self, Icon};
use super::parts::{self, icon_button};
use super::wrist_menu::{self, Named};
use crate::state::{AppState, SurfaceId};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Welcome,
    WristMenu,
    Panels,
    Grab,
    Keyboard,
    RightClick,
    Game,
}

/// In order: the panels start hidden, and the wrist menu brings them.
const PAGES: [(Page, &str, &str, Icon); 7] = [
    (Page::Welcome, "tutorial.welcome", "tutorial.welcome_body", Icon::Sparkle),
    (Page::WristMenu, "tutorial.wrist_menu", "tutorial.wrist_menu_body", Icon::WristMenu),
    (Page::Panels, "tutorial.toggle", "tutorial.toggle_body", Icon::Eye),
    (Page::Grab, "tutorial.grab", "tutorial.grab_body", Icon::Grid),
    (Page::Keyboard, "tutorial.keyboard", "tutorial.keyboard_body", Icon::Keyboard),
    (Page::RightClick, "tutorial.clicks", "tutorial.clicks_body", Icon::Gamepad),
    (Page::Game, "tutorial.game", "tutorial.game_body", Icon::Gamepad),
];

/// So long it says that the step is done.
const DONE_FOR: Duration = Duration::from_millis(1200);
const BOTTOM_ROW: f32 = 36.0;

fn page(state: &AppState) -> Page {
    PAGES[state.tutorial.step.min(PAGES.len() - 1)].0
}

/// What the page asks for happens elsewhere: the card makes room.
pub fn steps_aside(state: &AppState) -> bool {
    matches!(page(state), Page::WristMenu | Page::Panels | Page::Grab | Page::Keyboard)
}

/// Notices that the step is done, and goes on a moment later. What was so when the page came
/// does not count. `holds`: a hand holds something. Returns whether the card looks different now.
pub fn follow(state: &mut AppState, holds: bool, now: Instant) -> bool {
    let so = match page(state) {
        Page::Welcome | Page::Game => return false,
        Page::WristMenu => state.wrist_menu_visible(),
        Page::Panels => state.deck_visible,
        // Held, then let go.
        Page::Grab => !holds,
        Page::Keyboard => state.keyboard_open,
        Page::RightClick => state.tutorial.right_clicked,
    };
    let t = &mut state.tutorial;
    let was = t.was.replace(so);
    match t.done_at {
        None if was == Some(false) && so => t.done_at = Some(now),
        Some(at) if now.duration_since(at) >= DONE_FOR => go_to(state, state.tutorial.step + 1),
        _ => return was != Some(so),
    }
    true
}

fn go_to(state: &mut AppState, step: usize) {
    state.tutorial = crate::state::TutorialState { active: true, step, ..Default::default() };
}

fn finish(state: &mut AppState) {
    state.tutorial.active = false;
    state.cfg.tutorial_done = true;
    state.mark_dirty();
}

pub fn tutorial(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    if !state.tutorial.active {
        return;
    }
    let theme = &state.theme.clone();
    let screen = g.screen;
    let card = screen.inset(8.0);
    let round = Corners::all(18.0);
    let p = &mut g.part("tutorial", Layer::MAIN, screen);
    p.paint(Shape::rect_filled(card.shifted(xy(0.0, 6.0)), round, Color::black(90)));
    p.paint(Shape::rect_filled(card, round, parts::elevated(theme, 0.96)));
    p.paint(Shape::rect_stroke(card, round, Stroke::new(1.0, parts::border(theme, 0.85))));

    let p = &mut g.part("page", Layer::MAIN, card.inset(18.0));
    let step = state.tutorial.step.min(PAGES.len() - 1);
    let (page, title, body, icon) = PAGES[step];
    p.row(|p| {
        p.right();
        if icon_button(p, theme, Icon::Close, 30.0, state.t("tutorial.skip"), false).clicked {
            finish(state);
        }
        p.left();
        let r = p.put(Xy::both(38.0));
        p.paint(Shape::circle_filled(r.middle(), 19.0, parts::accent(theme, 0.28)));
        icons::draw(r.inset(9.0), icon, parts::accent(theme, 1.0), 1.8, &mut |s| p.paint(s));
        label(p, Style::size(25.0).color(parts::text(theme, 1.0)).of(state.t(title)));
    });
    p.space(8.0);
    label(p, Style::size(17.0).color(parts::text(theme, 0.95)).of(state.t(body)));
    below_body(p, state, theme, page);
    p.space(8.0);

    // The picture fills the card down to the bottom row.
    let r = p.put(xy(p.width(), (p.height() - BOTTOM_ROW - 26.0).max(100.0)));
    let done = state.tutorial.done_at.is_some();
    p.paint(Shape::rect_filled(r, Corners::all(10.0), parts::bg(theme, 0.55)));
    let edge = if done { Stroke::new(3.0, parts::success(theme, 1.0)) } else { Stroke::new(1.0, parts::border(theme, 0.6)) };
    p.paint(Shape::rect_stroke(if done { r.inset(1.5) } else { r }, Corners::all(10.0), edge));
    picture(p, state, theme, page, r);

    p.space(12.0);
    // One bottom row: progress dots on the left, buttons on the right (kept inside the card).
    let mut row = p.room();
    (row.right, row.bottom) = (row.right - 6.0, row.top + BOTTOM_ROW);
    p.row_at(row, |p| {
        p.right();
        if step + 1 == PAGES.len() {
            if button(p, state.t("app.close")).clicked {
                finish(state);
            }
        } else if step > 0 && button(p, state.t("tutorial.next")).clicked {
            go_to(state, step + 1);
        }
        if step > 0 && button(p, state.t("tutorial.back")).clicked {
            go_to(state, step - 1);
        }
        p.left();
        for i in 0..PAGES.len() {
            let r = p.put(xy(14.0, 8.0));
            let color = if i == step { parts::accent(theme, 1.0) } else { parts::dim(theme, 0.5) };
            p.paint(Shape::circle_filled(r.middle(), 3.0, color));
        }
        if done {
            p.space(16.0);
            parts::label_icon(p, Icon::Check, 24.0, parts::success(theme, 1.0));
            label(p, Style::size(18.0).color(parts::success(theme, 1.0)).of(state.t("tutorial.well_done")));
        }
    });
}

/// The other way to do it, or what is in the way.
fn below_body(p: &mut Part, state: &mut AppState, theme: &Theme, page: Page) {
    let (hint, warns) = match page {
        Page::Welcome => return,
        Page::WristMenu if state.cfg.wrist_menu.enabled => return,
        Page::WristMenu => ("tutorial.wrist_menu_off", true),
        Page::Panels if state.deck_visible && state.tutorial.done_at.is_none() => ("tutorial.toggle_again", true),
        Page::Panels => ("tutorial.toggle_hint", false),
        Page::Grab => ("tutorial.grab_hint", false),
        Page::Keyboard => ("tutorial.keyboard_hint", false),
        Page::RightClick => ("tutorial.clicks_hint", false),
        Page::Game => match state.steamvr_keeps_from_game {
            Some(true) => {
                label(p, Style::size(16.0).color(parts::success(theme, 1.0)).of(state.t("tutorial.game_on")));
                return;
            }
            Some(false) => ("tutorial.game_off", true),
            None => return,
        },
    };
    let color = if warns { parts::warning(theme, 1.0) } else { parts::dim(theme, 1.0) };
    label(p, Style::size(14.0).color(color).of(state.t(hint)));
    if page == Page::WristMenu && button(p, state.t("tutorial.wrist_menu_turn_on")).clicked {
        state.cfg.wrist_menu.enabled = true;
        state.mark_dirty();
    }
    // Nothing to take hold of: the page before was passed over.
    if page == Page::Grab && !state.deck_visible && button(p, state.t("tutorial.show_panels")).clicked {
        state.push_action(crate::state::UiAction::ToggleDeck);
    }
}

fn picture(p: &mut Part, state: &mut AppState, theme: &Theme, page: Page, r: Rect) {
    let accent = |alpha| parts::accent(theme, alpha);
    match page {
        Page::Welcome => {
            let words = Style::size(24.0).color(parts::text(theme, 1.0)).of(state.t("tutorial.start"));
            let start = PushButton { least: xy(240.0, 76.0), fill: Some(accent(0.48)), rounding: Some(14.0), ..PushButton::of(words) };
            if p.at(Rect::centred(r.middle(), xy(240.0, 76.0)), |p| button(p, start)).clicked {
                go_to(state, state.tutorial.step + 1);
            }
        }
        Page::WristMenu => wrist_menu::picture(p, state, r, None),
        Page::Panels => wrist_menu::picture(p, state, r, Some(Named::Deck)),
        Page::Keyboard => wrist_menu::picture(p, state, r, Some(Named::Keyboard)),
        Page::Grab => Drawing { p, theme, scale: r.height() / 130.0, center: r.middle() }.grab(),
        Page::RightClick => {
            let target = r.inset(14.0);
            // The trigger with a thumb on A or X: a right click.
            let clicked = Hand::ALL.iter().any(|h| {
                let pointer = p.gui.pointer(*h);
                pointer.pressed(Button::Secondary) && pointer.pos().is_some_and(|at| target.contains(at))
            });
            let pointed = p.react(target, asprena_gui::React::Click).pointed;
            state.tutorial.right_clicked |= clicked;
            p.paint(Shape::rect_filled(target, Corners::all(12.0), accent(if state.tutorial.right_clicked { 0.4 } else if pointed { 0.24 } else { 0.12 })));
            p.paint(Shape::rect_stroke(target, Corners::all(12.0), Stroke::new(2.0, accent(0.9))));
            let at = target.middle();
            p.text_at(at - xy(0.0, target.height() * 0.3), (Align::Center, Align::Center), Style::size(20.0).color(parts::text(theme, 1.0)).of(state.t("tutorial.clicks_here")));
            Drawing { p, theme, scale: r.height() / 190.0, center: at + xy(0.0, target.height() * 0.12) }.right_click();
        }
        Page::Game => Drawing { p, theme, scale: (r.height() / 130.0).min(1.7), center: r.middle() }.game(),
    }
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
    fn accent(&self, alpha: f32) -> Color {
        parts::accent(self.theme, alpha)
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
    fn text(&mut self, at: Xy, text: &str, size: f32, color: Color) {
        self.p.text_at(at, (Align::Center, Align::Center), Style::size(size * self.scale).color(color).of(text));
    }
    /// A round controller button with its letter.
    fn button(&mut self, x: f32, letter: &str) {
        let (at, fill) = (self.at(x, 0.0), self.accent(0.55));
        self.p.paint(Shape::circle_filled(at, 15.0 * self.scale, fill));
        self.text(at, letter, 15.0, parts::text(self.theme, 0.95));
    }
    fn tile(&mut self, at: Xy, icon: Icon, lit: bool) {
        let r = Rect::centred(at, Xy::both(40.0 * self.scale));
        self.fill(r, 10.0 * self.scale, self.accent(if lit { 0.3 } else { 0.16 }));
        icons::draw(r.inset(10.0 * self.scale), icon, parts::text(self.theme, 0.95), 1.8, &mut |s| self.p.paint(s));
    }

    /// Touch A / X + trigger: the right button of a mouse.
    fn right_click(&mut self) {
        let scale = self.scale;
        self.button(-110.0, "A");
        self.button(-74.0, "X");
        self.text(self.at(-46.0, 0.0), "+", 14.0, parts::dim(self.theme, 0.95));
        // Trigger: a finger rest.
        self.fill(self.rect(-20.0, 0.0, 18.0, 40.0), 9.0 * scale, self.accent(0.7));
        self.arrow(self.at(8.0, 0.0), 34.0, 0.0, parts::dim(self.theme, 0.95));
        let mouse = self.rect(78.0, 0.0, 32.0, 46.0);
        self.fill(mouse, 15.0 * scale, self.accent(0.16));
        let right = Rect::corners(xy(mouse.middle().x + 1.0, mouse.top), xy(mouse.right, mouse.top + 18.0 * scale));
        self.p.paint(Shape::rect_filled(right, Corners { right_top: 15.0 * scale, ..Corners::SQUARE }, self.accent(0.8)));
    }
    /// A press goes to Asprena's keyboard and not to the game.
    fn game(&mut self) {
        self.button(0.0, "A");
        self.arrow(self.at(-22.0, 0.0), -34.0, 0.0, self.accent(0.9));
        self.tile(self.at(-84.0, 0.0), Icon::Keyboard, true);
        self.arrow(self.at(22.0, 0.0), 34.0, 0.0, parts::dim(self.theme, 0.6));
        self.line(self.at(30.0, -9.0), self.at(48.0, 9.0), 3.0, parts::warning(self.theme, 1.0));
        self.line(self.at(48.0, -9.0), self.at(30.0, 9.0), 3.0, parts::warning(self.theme, 1.0));
        self.tile(self.at(84.0, 0.0), Icon::Gamepad, false);
    }
    /// A panel, held by a ray, on its way from one place to another.
    fn grab(&mut self) {
        let old = self.rect(-62.0, 8.0, 92.0, 52.0);
        self.p.paint(Shape::rect_stroke(old, Corners::all(6.0), Stroke::new(1.5, self.accent(0.4))));
        self.arrow(self.at(-10.0, -6.0), 24.0, -6.0, parts::dim(self.theme, 0.95));
        let new = self.rect(70.0, -14.0, 92.0, 52.0);
        self.fill(new, 6.0, self.accent(0.3));
        self.p.paint(Shape::rect_stroke(new, Corners::all(6.0), Stroke::new(2.0, self.accent(0.9))));
        let held = self.at(70.0, -8.0);
        self.line(self.at(24.0, 56.0), held, 2.0, self.accent(0.9));
        self.p.paint(Shape::circle_filled(held, 5.0, parts::text(self.theme, 0.95)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::clicks;

    #[test]
    fn its_buttons_work() {
        for (step, menu) in [(0, true), (1, true), (1, false), (2, true), (4, true), (6, true)] {
            let start = move |s: &mut AppState| {
                go_to(s, step);
                (s.cfg.tutorial_done, s.cfg.wrist_menu.enabled) = (false, menu);
                s.dirty = false;
            };
            let now = |s: &AppState| (s.tutorial.active, s.tutorial.step, s.cfg.tutorial_done, s.cfg.wrist_menu.enabled, s.dirty);
            let mut state = clicks::state();
            start(&mut state);
            let done = |s: &mut AppState| {
                // The wrist menu in the picture is only to look at.
                assert!(s.actions.is_empty() && s.wrist_menu_extra.is_none(), "step {step}");
                let did = now(s);
                start(s);
                did != now(s)
            };
            let places = (0..65).flat_map(|y| (0..72).map(move |x| xy(x as f32 * 10.0 + 4.3, y as f32 * 8.0 + 3.3)));
            let n = clicks::count((SurfaceId::Tutorial, tutorial), (720, 520), 1.0, state, places, done);
            assert!(n > 20, "step {step}: {n}");
        }
    }

    /// Each step goes on by itself once it was done, and not because it was so already.
    #[test]
    fn it_goes_on_when_a_step_is_done() {
        type Set = fn(&mut AppState, bool);
        let steps: [(usize, Set); 5] = [
            (1, |s, on| s.wrist_menu_open = on),
            (2, |s, on| s.deck_visible = on),
            (3, |_, _| {}),
            (4, |s, on| s.keyboard_open = on),
            (5, |s, on| s.tutorial.right_clicked = on),
        ];
        for (step, set) in steps {
            let mut s = clicks::state();
            let t = Instant::now();
            go_to(&mut s, step);
            for on in [true, true, false, false] {
                set(&mut s, on);
                follow(&mut s, !on, t);
                assert!(s.tutorial.done_at.is_none(), "step {step}");
            }
            set(&mut s, true);
            assert!(follow(&mut s, false, t) && s.tutorial.done_at.is_some(), "step {step}");
            follow(&mut s, false, t + DONE_FOR / 2);
            assert_eq!(s.tutorial.step, step);
            assert!(follow(&mut s, false, t + DONE_FOR));
            assert!(s.tutorial.active && s.tutorial.step == step + 1 && s.tutorial.done_at.is_none());
        }
    }
}
