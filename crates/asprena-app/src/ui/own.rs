//! The screens, which asprena-gui draws.

use std::cell::RefCell;
use std::rc::Rc;

use asprena_core::config::{Config, PanelAnimation};
use asprena_core::theme::{Accent, Theme};
use asprena_gui::damage;
use asprena_gui::{
    xy, Atlas, Button, Color, Damage, Event, Frame, Gaps, Gui, Look, Looks, Padding, PixelRect, Rect, ScrollStyle, Shadow, Shape, Stroke, Text, Xy,
};

use super::surface::Surface;
use crate::render::{Background, CaptureImage, GuiFrame};
use crate::state::{AppState, SurfaceId, UiAction};

/// Fills a surface, whose size in points is `Gui::screen`.
pub type Screen = fn(&mut Gui, &mut AppState, SurfaceId);

pub fn screen(id: SurfaceId) -> Option<Screen> {
    Some(match id {
        SurfaceId::Keyboard => super::keyboard_panel::keyboard,
        SurfaceId::Laser => super::laser::laser,
        SurfaceId::Toast => super::toasts::toasts,
        SurfaceId::Panel(_) => super::panel::panel,
        SurfaceId::Tutorial => super::tutorial::tutorial,
        SurfaceId::Splash => super::splash::splash,
        SurfaceId::WristMenu => super::wrist_menu::wrist_menu,
        SurfaceId::Settings => super::settings::settings,
        SurfaceId::Desktop => super::control_center::control_center,
        // Drawn by the plugin.
        SurfaceId::Plugin(_) => return None,
    })
}

/// What all these screens share.
#[derive(Default)]
pub struct OwnUi {
    /// There is no text to be had.
    failed: bool,
    /// Made for the first screen that needs it.
    text: Option<Rc<RefCell<Text>>>,
}

impl OwnUi {
    /// A new surface that shows `id`; None: there is nothing to draw it with.
    pub fn surface(&mut self, id: SurfaceId, size: (u32, u32)) -> Option<Surface> {
        Some(Surface::new(size, Own::new(id, screen(id)?, self.text()?)))
    }

    fn text(&mut self) -> Option<Rc<RefCell<Text>>> {
        if self.text.is_none() && !self.failed {
            match crate::render::dwrite::DirectWrite::new() {
                Ok(shaper) => self.text = Some(Text::shared(shaper)),
                Err(e) => {
                    log::error!("DirectWrite: {e}; Asprena cannot draw its screens");
                    self.failed = true;
                }
            }
        }
        self.text.clone()
    }

    /// Before anything is built. True: the glyph pictures started anew because some did not
    /// fit, so every surface has to be built again.
    pub fn begin_frame(&mut self) -> bool {
        self.text.as_ref().is_some_and(|t| t.borrow_mut().begin_frame())
    }
}

/// The picture behind a panel's GUI, as far as it decides the pixels.
#[derive(Clone, Copy, PartialEq)]
struct Behind {
    frame: u64,
    /// The texture (its address; 0 for another kind) and its size.
    texture: usize,
    image: (u32, u32),
    crop: [f32; 4],
    brightness: f32,
    sharpness: f32,
    top: f32,
    smooth: bool,
}

impl Behind {
    /// Where on a surface of `size` the change `c` of the picture shows, or all under the bar.
    fn shows(&self, c: Option<PixelRect>, size: (u32, u32)) -> PixelRect {
        let all = PixelRect { top: self.top as i32, ..PixelRect::whole(size) };
        let [u0, v0, u1, v1] = self.crop;
        let Some(c) = c.filter(|_| u1 > u0 && v1 > v0) else { return all };
        // The pixels next to it take from it too: smoothing one, sharpening one more.
        let place = |at: i32, more: i32, of: u32, from: f32, to: f32, long: f32| ((at + more) as f32 / of as f32 - from) / (to - from) * long;
        let (w, h) = (size.0 as f32, size.1 as f32 - self.top);
        PixelRect {
            left: place(c.left, -2, self.image.0, u0, u1, w).floor() as i32,
            top: (self.top + place(c.top, -2, self.image.1, v0, v1, h)).floor() as i32,
            right: place(c.right, 2, self.image.0, u0, u1, w).ceil() as i32,
            bottom: (self.top + place(c.bottom, 2, self.image.1, v0, v1, h)).ceil() as i32,
        }
        .intersect(all)
    }
}

/// One surface.
pub struct Own {
    id: SurfaceId,
    screen: Screen,
    gui: Gui,
    text: Rc<RefCell<Text>>,
    damage: Damage,
    /// What was drawn last: where to, and what lay behind.
    key: String,
    behind: Option<Behind>,
}

impl Own {
    pub fn new(id: SurfaceId, screen: Screen, text: Rc<RefCell<Text>>) -> Self {
        let gui = Gui::new(text.clone());
        Self { id, screen, gui, text, damage: Damage::default(), key: String::new(), behind: None }
    }

    /// How far the next press of `hand` may stray, in points.
    pub fn allow(&mut self, hand: asprena_gui::Hand, slack: f32) {
        self.gui.allow(hand, slack);
    }

    /// Builds the screen. `cursors`: where the hands point, in points. Returns in how many
    /// seconds it wants to be built again.
    #[allow(clippy::too_many_arguments)]
    pub fn build(&mut self, state: &mut AppState, size: (u32, u32), ppp: f32, scale_text: bool, mut events: Vec<Event>, cursors: &[Xy], now: f64) -> Option<f64> {
        let g = &mut self.gui;
        if matches!(self.id, SurfaceId::Panel(_)) {
            // Right below the buttons of its bar the window is clicked.
            g.reach = 0.0;
        }
        if self.id == SurfaceId::Keyboard {
            // Every button types: a right or middle click (the trigger with a thumb on a face
            // button, or the mouse) is a press like any other here.
            events.iter_mut().for_each(|e| {
                if let Event::PointerButton { button, .. } = e {
                    *button = Button::Primary;
                }
            });
        }
        set_style(g, &state.theme, &state.cfg, scale_text);
        g.screen = Rect::new(Xy::ZERO, xy(size.0 as f32 / ppp, size.1 as f32 / ppp));
        loop {
            g.begin(now, ppp, std::mem::take(&mut events));
            (self.screen)(g, state, self.id);
            let out = g.end();
            if let Some(text) = g.take_copied() {
                state.push_action(UiAction::CopyText(text));
            }
            if !out.rebuild {
                g.draw_on_top(cursors.iter().flat_map(cursor));
                return out.repaint_after;
            }
        }
    }

    /// Instead of `build`, when only pointers moved and the screen would come out the same:
    /// just takes the cursors along. False: it must be built.
    pub fn move_cursors(&mut self, events: &[Event], cursors: &[Xy], now: f64) -> bool {
        // A panel draws its pointer itself.
        let moves = !matches!(self.id, SurfaceId::Panel(_)) && self.gui.only_moves(now, events);
        if moves {
            self.gui.draw_on_top(cursors.iter().flat_map(cursor));
        }
        moves
    }

    /// Gives `send` what `build` made, if it looks different from what was drawn to `key`
    /// last. False: the picture there is right already. `there`: it still exists. `behind`:
    /// the window's picture and its number.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        key: &str,
        there: bool,
        size: (u32, u32),
        ppp: f32,
        clear: Color,
        behind: Option<(u64, Background)>,
        send: impl FnOnce(&GuiFrame, &mut Atlas) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        if !there || self.key != key {
            self.damage.forget();
            self.key = key.to_string();
        }
        let mut text = self.text.borrow_mut();
        let surface = damage::Surface { size, pixels_per_point: ppp, clear, generation: text.generation() };
        let mut changed = self.damage.update(surface, self.gui.shapes());
        let background = behind.map(|(_, b)| b).filter(|b| !b.image.is_none());
        let (texture, part) = match background.map(|b| b.image) {
            #[cfg(windows)]
            Some(CaptureImage::Gpu { texture, changed, .. }) => (windows::core::Interface::as_raw(texture) as usize, *changed),
            _ => (0, None),
        };
        let now = behind.filter(|_| background.is_some()).map(|(frame, b)| Behind {
            frame,
            texture,
            image: b.image.size(),
            crop: b.crop,
            brightness: b.brightness,
            sharpness: b.sharpness,
            top: b.top,
            smooth: b.smooth,
        });
        let before = std::mem::replace(&mut self.behind, now);
        if before != now {
            changed.add(match (before, now) {
                // Only the picture is another one, the next after the one drawn.
                (Some(b), Some(n)) if (Behind { frame: b.frame.wrapping_add(1), ..b }) == n => n.shows(part, size),
                _ => {
                    let top = before.iter().chain(&now).map(|b| b.top).fold(f32::INFINITY, f32::min);
                    PixelRect { top: top as i32, ..PixelRect::whole(size) }
                }
            });
        }
        if changed.is_empty() {
            return Ok(false);
        }
        let frame = GuiFrame { size, pixels_per_point: ppp, list: self.gui.shapes(), changed: Some(changed), clear, background };
        let sent = send(&frame, &mut text.atlas);
        if sent.is_err() {
            self.damage.forget();
        }
        sent.map(|()| true)
    }

    #[cfg(test)]
    pub fn shapes(&self) -> &asprena_gui::DrawList {
        self.gui.shapes()
    }
    #[cfg(test)]
    pub fn pressable(&self) -> impl Iterator<Item = Rect> + '_ {
        self.gui.pressable()
    }

    /// The renderer target key last drawn to.
    pub fn target_key(&self) -> &str {
        &self.key
    }

    /// The last picture did not get where it should: the next one is drawn as a whole.
    pub fn forget(&mut self) {
        self.damage.forget();
    }

    /// Drops CPU-side frame caches when the surface has been hidden for a long time.
    pub fn release_cache(&mut self) {
        self.gui.release_cache();
        self.damage.clear();
        self.behind = None;
    }

    /// A list longer than its place is at `at` (in points), as the screen was last built.
    pub fn can_scroll_at(&self, at: Xy) -> bool {
        self.gui.can_scroll_at(at)
    }
    pub fn wants_pointer(&self) -> bool {
        self.gui.wants_pointer()
    }
    pub fn wants_keyboard(&self) -> bool {
        self.gui.wants_keyboard()
    }
}

/// Where a hand points.
fn cursor(at: &Xy) -> [Shape; 2] {
    [Shape::circle_filled(*at, 7.0, Color::white(230)), Shape::circle_stroke(*at, 7.0, Stroke::new(2.0, Color::black(160)))]
}

pub fn color(c: Accent, alpha: f32) -> Color {
    Color::rgba(c.r, c.g, c.b, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The look of the controls, from the theme and the appearance settings.
fn set_style(g: &mut Gui, theme: &Theme, cfg: &Config, scale_text: bool) {
    let a = &cfg.appearance;

    g.text_scale = if scale_text { a.text_size.factor() } else { 1.0 };
    let scale = a.ui_scale.clamp(0.6, 2.0);
    g.spacing = Gaps::USUAL.scaled(scale);
    g.stripe = color(theme.bg_elevated, 0.55);
    g.ground = color(theme.glass, 1.0);
    let [handle, hovered, pressed] = if theme.dark { [180, 240, 255] } else { [60, 0, 0] }.map(Color::gray);
    g.scroll_style = ScrollStyle { ground: color(theme.bg_sunken, 1.0), handle, hovered, pressed };
    g.popup_frame = Frame {
        padding: Padding::all(6.0),
        rounding: 10.0,
        fill: color(theme.bg_elevated, 0.97),
        line: Some(Stroke::new(1.0, color(theme.border, 0.9))),
        shadow: Some(Shadow { offset: xy(0.0, 8.0), blur: 28.0, color: Color::black(if theme.dark { 140 } else { 60 }) }),
    };
    let line = |c, alpha| Stroke::new(1.0, color(c, alpha));
    let (bg, accent, border) = (theme.bg_elevated, theme.accent, theme.border);
    let [idle, pointed, strong] = if theme.dark { [190, 240, 255] } else { [80, 30, 0] }.map(Color::gray);
    // The border colour of the light theme cannot be seen on a card.
    let edge = |alpha| if theme.dark { line(border, alpha) } else { Stroke::new(1.0, Color::black((90.0 * alpha) as u8)) };
    // Letters on the accent colour are black unless it is dark.
    let light = 3 * u32::from(accent.r) + 6 * u32::from(accent.g) + u32::from(accent.b) > 1450;
    g.looks = Looks {
        idle: Look { fill: color(bg, 0.60), line: edge(0.85), sign: idle },
        pointed: Look { fill: color(accent, 0.28), line: line(accent, 0.85), sign: pointed },
        pressed: Look { fill: color(accent, 0.48), line: line(accent, 1.0), sign: strong },
        open: Look { fill: color(accent, 0.16), line: line(accent, 0.85), sign: pointed },
        rounding: 7.0 * scale,
        sunken: color(theme.bg_sunken, 1.0),
        accent: color(accent, 1.0),
        on_accent: Color::gray(if light { 0 } else { 255 }),
        chosen: color(accent, 0.45),
        handle: Color::gray(if theme.dark { 240 } else { 255 }),
        line: edge(0.75),
        bright: strong,
    };
    g.text_color = color(theme.text, 1.0);
    g.text_size = 14.0 * scale;
    g.mono_size = 13.0 * scale;
    g.animation_time = if a.open_animation == PanelAnimation::None { 0.0 } else { 0.16 / a.motion_speed.clamp(0.25, 4.0) };
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use asprena_core::config::AppPaths;
    use asprena_gui::text::FixedWidth;
    use asprena_gui::{Align, Button, Corners, Hand, Layer, React, Region, Style};

    use super::*;
    use crate::render::cpu::CpuRenderer;
    use crate::render::{CaptureImage, SurfaceRenderer};

    const SIZE: (u32, u32) = (200, 120);
    const CLEAR: Color = Color::TRANSPARENT;

    fn state() -> AppState {
        let dir = PathBuf::new;
        let paths = AppPaths { config_dir: dir(), data_dir: dir(), log_dir: dir(), plugin_dir: dir(), assets_dir: dir(), portable: false, exe_dir: dir() };
        AppState::new(Config::default(), paths, None)
    }

    /// A button that gets lighter under the pointer; a click turns the keyboard on or off.
    fn button(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
        let screen = g.screen;
        let p = &mut g.part("main", Layer::MAIN, screen);
        let (rect, r) = p.widget(xy(60.0, 30.0), React::Click);
        state.keyboard_open ^= r.clicked;
        p.paint(Shape::rect_filled(rect, Corners::all(4.0), Color::rgb(if r.pointed { 200 } else { 100 }, 90, 80)));
        p.text_at(xy(10.0, 60.0), (Align::Min, Align::Min), Style::size(14.0).color(Color::WHITE).of("still"));
    }

    fn own() -> Own {
        Own::new(SurfaceId::Toast, button, Text::shared(FixedWidth))
    }

    fn pixels(r: &CpuRenderer, key: &str) -> Vec<u8> {
        r.render_rgba(key).unwrap().2
    }

    #[test]
    fn nothing_is_drawn_when_nothing_changed() {
        let (mut o, mut s, mut r) = (own(), state(), CpuRenderer::new());
        let click = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: xy(10.0, 10.0), button: Button::Primary, pressed };
        // Built, and drawn where it changed: the same picture as all of it drawn anew.
        let mut time = 0.0;
        let mut step = |o: &mut Own, s: &mut AppState, events: Vec<Event>, cursors: &[Xy]| {
            time += 0.1;
            o.build(s, SIZE, 1.0, true, events, cursors, time);
            let mut part = Region::EMPTY;
            let drawn = o
                .draw("a", true, SIZE, 1.0, CLEAR, None, |f, atlas| {
                    part = f.changed.unwrap();
                    r.render_gui("a", f, atlas)?;
                    r.render_gui("whole", &GuiFrame { changed: None, ..*f }, atlas)
                })
                .unwrap();
            assert_eq!(pixels(&r, "a"), pixels(&r, "whole"));
            assert_eq!(drawn, !part.is_empty());
            part.bounds()
        };
        assert_eq!(step(&mut o, &mut s, vec![], &[]), PixelRect::whole(SIZE));
        assert!(step(&mut o, &mut s, vec![], &[]).is_empty());
        assert!(!o.wants_pointer());
        let hover = step(&mut o, &mut s, vec![Event::PointerMoved(Hand::MOUSE, xy(10.0, 10.0))], &[]);
        assert!(hover.right <= 62 && hover.bottom <= 32, "only the button: {hover:?}");
        assert!(o.wants_pointer());
        let open = s.keyboard_open;
        step(&mut o, &mut s, vec![click(true), click(false)], &[]);
        assert_ne!(s.keyboard_open, open, "clicked");
        let cursor = step(&mut o, &mut s, vec![], &[xy(150.0, 80.0)]);
        assert!(cursor.left > 130 && cursor.top > 60, "only the cursor: {cursor:?}");
        assert!(step(&mut o, &mut s, vec![], &[xy(150.0, 80.0)]).is_empty());
        step(&mut o, &mut s, vec![Event::PointerGone(Hand::MOUSE)], &[]);
        assert!(!o.wants_pointer());
    }

    /// Two of each screen: one is only built when it must be, the other whenever anything
    /// happens, and with all that is out of sight. Both always show the same, and the first wakes up in time.
    #[test]
    fn a_screen_not_built_would_have_come_out_the_same() {
        use crate::state::{SettingsTab, WristMenuExtra};
        use crate::ui::{keyboard_panel, settings, tutorial, wrist_menu};

        let mut seed = 11_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut screens: Vec<(SurfaceId, Screen, SettingsTab, Option<WristMenuExtra>)> = Vec::new();
        for extra in [None, Some(WristMenuExtra::Media), Some(WristMenuExtra::Performance), Some(WristMenuExtra::Notifications), Some(WristMenuExtra::AddPanel)] {
            screens.push((SurfaceId::WristMenu, wrist_menu::wrist_menu, SettingsTab::General, extra));
        }
        screens.extend(SettingsTab::ALL.map(|tab| (SurfaceId::Settings, settings::settings as Screen, tab, None)));
        screens.push((SurfaceId::Keyboard, keyboard_panel::keyboard, SettingsTab::General, None));
        screens.push((SurfaceId::Keyboard, keyboard_panel::keyboard, SettingsTab::General, None));
        screens.push((SurfaceId::Tutorial, tutorial::tutorial, SettingsTab::General, None));

        let now = state().now;
        let (mut stayed, mut moves, mut tooltips, mut hands) = (0, 0, 0, 1);
        for (id, screen, tab, extra) in screens {
            let size = match id {
                SurfaceId::WristMenu => {
                    let (w, h) = wrist_menu::Shape::of(Default::default()).size;
                    (w as u32, h as u32)
                },
                SurfaceId::Keyboard => (1600, 620),
                _ => (1600, 1000),
            };
            let make = || {
                let mut s = state();
                (s.now, s.deck_visible, s.settings_tab, s.wrist_menu_extra) = (now, true, tab, extra);
                for i in 0..6 {
                    s.toast(format!("No. {i}"), "body", asprena_core::notifications::NotificationKind::Info);
                }
                s
            };
            let (mut states, mut owns) = ([make(), make()], [(); 2].map(|()| Own::new(id, screen, Text::shared(FixedWidth))));
            let (mut time, mut due) = (1.0, 0.0);
            // One hand alone on every other screen; else two.
            hands = 3 - hands;
            let (mut at, mut down, mut there) = ([xy(50.0, 50.0); 2], [false; 2], [false; 2]);
            for step in 0..2000 {
                // Not shorter than what animations count after a pause (1/60).
                time += [0.017, 0.017, 0.017, 0.04, 0.3][next(5) as usize];
                let mut events = Vec::new();
                let mut only_moves = true;
                // Sometimes both do something at once.
                for _ in 0..=next(hands) {
                    let i = if hands == 1 { 1 } else { next(2) as usize };
                    let hand = Hand::ALL[i];
                    match next(40) {
                        // A hand shakes most of the time.
                        0..=23 => {
                            at[i] += xy(next(30) as f32 / 10.0 - 1.5, next(30) as f32 / 10.0 - 1.5);
                            events.push(Event::PointerMoved(hand, at[i]));
                            there[i] = true;
                        }
                        24..=27 => {
                            // At times to where the other one is.
                            at[i] = if next(3) == 0 { at[1 - i] } else { xy(next(size.0.into()) as f32, next(size.1.into()) as f32) };
                            events.push(Event::PointerMoved(hand, at[i]));
                            there[i] = true;
                        }
                        28..=30 => {
                            down[i] = !down[i];
                            events.push(Event::PointerButton { hand, pos: at[i], button: Button::Primary, pressed: down[i] });
                            there[i] = true;
                            only_moves = false;
                        }
                        31 => {
                            let by = xy(0.0, next(80) as f32 - 40.0);
                            events.push(if next(2) == 0 { Event::Scroll(hand, by) } else { Event::Notch(by) });
                            only_moves = false;
                        }
                        32 | 33 => {
                            events.push(if next(2) == 0 { Event::PointerGone(hand) } else { Event::PointerCancelled(hand) });
                            down[i] = false;
                            there[i] &= !matches!(events.last(), Some(Event::PointerGone(_)));
                            only_moves = false;
                        }
                        _ => {}
                    }
                }
                let cursors: Vec<Xy> = (0..2).filter(|i| there[*i]).map(|i| at[i]).collect();
                let [a, b] = &mut owns;
                let [sa, sb] = &mut states;
                moves += usize::from(only_moves && !events.is_empty());
                let stays = only_moves && step > 0 && time < due && a.move_cursors(&events, &cursors, time);
                b.gui.build_all();
                let after = b.build(sb, size, 1.0, true, events.clone(), &cursors, time).map_or(f64::INFINITY, |s| time + s);
                if stays {
                    stayed += usize::from(!events.is_empty());
                    assert!(due <= after + 1e-3, "{id:?} {tab:?} {step}: sleeps until {due}, not {after}");
                } else {
                    due = a.build(sa, size, 1.0, true, events, &cursors, time).map_or(f64::INFINITY, |s| time + s);
                }
                let (x, y) = (&a.gui.shapes().items, &b.gui.shapes().items);
                let other = x.iter().zip(y).position(|(x, y)| x != y);
                assert!(x == y, "{id:?} {tab:?} {step} at {at:?}, stays: {stays}: {} and {} shapes, {:?}", x.len(), y.len(), other.map(|i| (&x[i], &y[i])));
                assert_eq!(a.wants_pointer(), b.wants_pointer());
                let actions = states.each_mut().map(|s| std::mem::take(&mut s.actions));
                assert_eq!(actions[0], actions[1]);
                tooltips += usize::from(b_has_tooltip(&owns[1]));
            }
        }
        println!("{stayed} of {moves} moves without building, {tooltips} frames with a tooltip");
        assert!(stayed > moves / 2 && tooltips > 100, "{stayed} of {moves}, {tooltips}");
    }

    /// A shadow in front of all else but the cursors.
    fn b_has_tooltip(o: &Own) -> bool {
        o.gui.shapes().items.iter().rev().take(12).any(|c| matches!(c.shape, Shape::Rect { blur, .. } if blur > 0.0))
    }

    #[test]
    fn all_is_drawn_when_the_picture_is_gone() {
        let (mut o, mut s) = (own(), state());
        o.build(&mut s, SIZE, 1.0, true, vec![], &[], 0.0);
        let mut part = |key: &str, there: bool, works: bool| {
            let mut part = None;
            let r = o.draw(key, there, SIZE, 1.0, CLEAR, None, |f, _| {
                part = f.changed;
                anyhow::ensure!(works);
                Ok(())
            });
            assert_eq!(r.is_ok(), works || part.is_none());
            part.map(|p: Region| p.bounds())
        };
        let whole = Some(PixelRect::whole(SIZE));
        assert_eq!(part("a", true, true), whole);
        assert_eq!(part("a", true, true), None);
        assert_eq!(part("a", false, true), whole, "its texture is gone");
        assert_eq!(part("b", true, true), whole, "another panel took its place");
        assert_eq!(part("c", true, false), whole);
        assert_eq!(part("c", true, true), whole, "the last draw failed");
    }

    #[test]
    fn a_new_window_picture_is_drawn_under_the_bar_only() {
        let (mut o, mut s) = (own(), state());
        o.build(&mut s, SIZE, 1.0, true, vec![], &[], 0.0);
        let image = CaptureImage::Cpu { width: 1, height: 1, pixels: Arc::new(vec![255; 4]), bgra: false };
        let bg = Background { image: &image, crop: [0.0, 0.0, 1.0, 1.0], brightness: 1.0, sharpness: 0.0, top: 40.0, smooth: false };
        let none = Background { image: &CaptureImage::None, ..bg };
        let mut part = |frame: u64, bg: Background| {
            let mut part = None;
            o.draw("a", true, SIZE, 1.0, CLEAR, Some((frame, bg)), |f, _| {
                part = f.changed;
                Ok(())
            })
            .unwrap();
            part.map(|p: Region| p.bounds())
        };
        let below = |top: i32| Some(PixelRect { top, ..PixelRect::whole(SIZE) });
        assert_eq!(part(1, bg), below(0), "first");
        assert_eq!(part(1, bg), None);
        assert_eq!(part(2, bg), below(40), "a new picture");
        assert_eq!(part(2, Background { brightness: 0.5, ..bg }), below(40));
        assert_eq!(part(2, Background { top: 0.0, ..bg }), below(0), "the bar went away");
        assert_eq!(part(2, bg), below(0), "and came back");
        assert_eq!(part(2, none), below(40), "the window closed");
        assert_eq!(part(3, none), None, "no picture, no change");
    }
}
