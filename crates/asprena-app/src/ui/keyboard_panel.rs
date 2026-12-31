//! Virtual keyboard: a PC keyboard. Every key sends its real key press (scan code) to the
//! focused desktop app or the VR game, so the Windows IME handles Japanese input.

use std::time::{Duration, Instant};

use asprena_core::config::Language;
use asprena_core::pc_keyboard::{self, PcKey, PcKind, PcModifiers, PcSize};
use asprena_gui::{button, label, xy, Act, Align, Button, Color, Corners, Gui, Hand, Layer, Part, PushButton, Rect, Shape, Stroke, Style, Xy};

use super::icons::Icon;
use super::parts::{self, icon_button};
use crate::hands::hand_of;
use crate::state::{AppState, KeyTarget, SurfaceId, UiAction};

fn l(state: &AppState, ja: &'static str, en: &'static str) -> &'static str {
    if state.language == Language::Ja {
        ja
    } else {
        en
    }
}

/// The PC keys for the current settings.
fn pc_rows(state: &AppState) -> Vec<Vec<asprena_core::pc_keyboard::PcKey>> {
    asprena_core::pc_keyboard::rows(
        state.cfg.keyboard.pc_layout,
        state.keyboard.jis_hardware,
        state.cfg.keyboard.pc_size,
    )
}

/// How much wider than the compact keyboard the overlay is: the larger PC
/// layouts add keys at the same key size.
pub fn width_factor(state: &AppState) -> f32 {
    let units = asprena_core::pc_keyboard::width_units(&pc_rows(state));
    (units / 15.0).max(1.0)
}

pub fn keyboard(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = &state.theme.clone();
    let screen = g.screen;
    let card = screen.inset(4.0);
    let p = &mut g.part("keyboard", Layer::MAIN, screen);
    let round = Corners::all(22.0);
    p.paint(Shape::rect_filled(card, round, parts::elevated(theme, 0.96)));
    p.paint(Shape::rect_stroke(card, round, Stroke::new(1.5, parts::border(theme, 0.85))));
    // Kept clear of the rounded corners, or its square ends stick out past the card.
    let bar = Rect::corners(xy(card.left + 22.0, card.top + 1.0), xy(card.right - 22.0, card.top + 5.0));
    p.paint(Shape::rect_filled(bar, Corners::all(2.0), parts::accent(theme, 0.75)));

    let p = &mut g.part("keys", Layer::MAIN, card.inset(14.0));
    header(p, state);
    p.space(4.0);
    pc_keys(p, state);
}

/// Where the keys are, row by row; None for a gap.
fn places(rows: &[Vec<PcKey>], area: Rect) -> (Vec<Vec<Option<Rect>>>, f32) {
    const GAP: f32 = 5.0;
    let n = rows.len() as f32;
    let height = ((area.height().max(120.0) - GAP * (n - 1.0)) / n).clamp(26.0, 110.0);
    // One key unit; every row is the same number of units wide, so columns
    // line up (tall Enter, arrows).
    let unit = (area.width() + GAP) / pc_keyboard::width_units(rows).max(1.0);
    let row = |(i, row): (usize, &Vec<PcKey>)| {
        let mut at = area.left_top() + xy(0.0, i as f32 * (height + GAP));
        let place = |key: &PcKey| {
            let mut r = Rect::new(at, xy(unit * key.width - GAP, height));
            at.x += unit * key.width;
            // A tall key covers the gap slot in the row below.
            if key.tall && i + 1 < rows.len() {
                r.bottom += height + GAP;
            }
            (key.kind != PcKind::Gap).then_some(r)
        };
        row.iter().map(place).collect()
    };
    (rows.iter().enumerate().map(row).collect(), height)
}

/// PC keyboard: every key sends its scan code on press (no click needed,
/// so controller jitter cannot swallow it) and repeats while held.
///
/// Both hands type: a key pressed while the other hand holds one counts too, and
/// from then on only the new one repeats, as on a real keyboard. The key that
/// one hand holds does nothing for the other.
fn pc_keys(p: &mut Part, state: &mut AppState) {
    let rows = pc_rows(state);
    let (places, height) = places(&rows, p.room());
    let key_at = |p: Xy| {
        let in_row = |row: &Vec<Option<Rect>>| row.iter().position(|r| r.is_some_and(|r| r.contains(p)));
        places.iter().enumerate().find_map(|(r, row)| in_row(row).map(|c| (r, c)))
    };
    places.iter().flatten().flatten().for_each(|r| p.gui.watch(*r));
    let pointed_at = Hand::ALL.map(|h| p.gui.pointer(h).pos().and_then(key_at));
    press(p.gui, state, &rows, key_at);

    let theme = &state.theme;
    let kb = &state.keyboard;
    for (r, row) in rows.iter().enumerate() {
        for (c, key) in row.iter().enumerate() {
            let Some(rect) = places[r][c] else { continue };
            let me = Some((r, c));
            let hovered = pointed_at.contains(&me);
            let held = kb.pc_held.contains(&me) && !key.is_modifier();
            let fill = if kb.pc_mods.is(key.kind) || held {
                parts::accent(theme, 0.65)
            } else if hovered {
                parts::accent(theme, 0.28)
            } else if key.is_modifier() || key.width > 1.05 || r == 0 {
                parts::sunken(theme, 0.75)
            } else {
                parts::bg(theme, 0.6)
            };
            let round = Corners::all(7.0);
            p.paint(Shape::rect_filled(rect, round, fill));
            if kb.pc_locked.is(key.kind) {
                // Locked: a bar along the bottom, like a Caps Lock light.
                let bar = Rect::corners(xy(rect.left + 8.0, rect.bottom - 7.0), xy(rect.right - 8.0, rect.bottom - 3.0));
                p.paint(Shape::rect_filled(bar, Corners::all(2.0), parts::text(theme, 0.95)));
            }
            let edge = if hovered { parts::accent(theme, 0.7) } else { parts::border(theme, 0.6) };
            p.paint(Shape::rect_stroke(rect, round, Stroke::new(1.0, edge)));

            let color = parts::text(theme, 0.96);
            if !paint_sign(p, rect, key, color) {
                let sign = key.display(kb.pc_mods.shift, kb.caps_lock);
                let one = sign.chars().count() <= 1;
                let size = if one { (height * 0.42).clamp(14.0, 28.0) } else { (height * 0.30).clamp(12.0, 20.0) };
                p.text_at(rect.middle(), (Align::Center, Align::Center), Style::size(size).color(color).of(&sign));
            }
            // Shifted symbol in the corner, as printed on real keys.
            if !kb.pc_mods.shift && !key.shift_label.is_empty() {
                let style = Style::size((height * 0.24).clamp(11.0, 16.0)).color(parts::dim(theme, 0.9));
                p.text_at(rect.left_top() + xy(6.0, 4.0), (Align::Min, Align::Min), style.of(key.shift_label));
            }
        }
    }
}

/// Types the keys that were pressed, in their order, or the one that is held.
fn press(g: &mut Gui, state: &mut AppState, rows: &[Vec<PcKey>], key_at: impl Fn(Xy) -> Option<(usize, usize)>) {
    const REPEAT_CHECK: f64 = 0.03;
    let now = Instant::now();
    for (hand, act) in g.acts().to_vec() {
        let kb = &mut state.keyboard;
        kb.pc_held[hand as usize] = None;
        kb.pc_repeat = kb.pc_repeat.filter(|(by, _)| *by != hand);
        let Act::Pressed(p) = act else { continue };
        let Some(at) = key_at(p).filter(|at| kb.pc_held[hand.other() as usize] != Some(*at)) else { continue };
        kb.pc_held[hand as usize] = Some(at);
        let repeats = type_key(state, &rows[at.0][at.1], hand, false, now);
        // A modifier tap does not repeat, and must not cancel the other
        // hand's repeating key either.
        if repeats {
            state.keyboard.pc_repeat = Some((hand, now + Duration::from_millis(450)));
        } else if state.keyboard.pc_repeat.is_some_and(|(by, _)| by == hand) {
            state.keyboard.pc_repeat = None;
        }
    }
    for hand in Hand::ALL {
        if !g.pointer(hand).is_down(Button::Primary) {
            state.keyboard.pc_held[hand as usize] = None;
        }
    }
    let Some((hand, next)) = state.keyboard.pc_repeat else { return };
    // It may have gone with the layout.
    let Some(key) = state.keyboard.pc_held[hand as usize].and_then(|(r, c)| rows.get(r)?.get(c)) else {
        state.keyboard.pc_repeat = None;
        return;
    };
    if now >= next {
        type_key(state, key, hand, true, now);
        state.keyboard.pc_repeat = Some((hand, now + Duration::from_millis(45)));
    }
    g.request_repaint_after(REPEAT_CHECK);
}

/// Whether it repeats while it is held.
fn type_key(state: &mut AppState, key: &PcKey, hand: Hand, again: bool, now: Instant) -> bool {
    if !again {
        // Its sound and vibration.
        state.push_action(UiAction::KeyboardKey(hand_of(hand)));
    }
    if key.is_modifier() {
        if !press_win_alone(state, key) {
            tap_modifier(state, key.kind, now);
        }
        return false;
    }
    let mods = state.keyboard.pc_mods;
    let text = key.text(mods.shift, state.keyboard.caps_lock);
    state.push_action(UiAction::PcKey { scan: key.scan, extended: key.extended, mods, text });
    if !again {
        // One-shot modifiers end with the key they modified; locked ones stay.
        state.keyboard.pc_mods = state.keyboard.pc_locked;
        state.keyboard.pc_mod_tap = None;
    }
    true
}

/// The keyboard's Shift, Ctrl and Alt go with a press on the desktop as with a key, and end with it
/// unless they are locked. Not Win: it waits for its key (let go after a click, it would open the
/// Start menu). Only while the keyboard is open, where a lit key shows it, and types on the desktop.
pub(crate) fn take_click_mods(state: &mut AppState) -> PcModifiers {
    if !state.keyboard_open || state.keyboard.target != KeyTarget::Desktop {
        return PcModifiers::default();
    }
    let kb = &mut state.keyboard;
    let win = kb.pc_mods.win;
    let mods = PcModifiers { win: false, ..kb.pc_mods };
    if mods.any() {
        kb.pc_mods = PcModifiers { win, ..kb.pc_locked };
        kb.pc_mod_tap = None;
    }
    mods
}

/// Win tapped while Win is already armed: send Win by itself (opens the Start
/// menu), like pressing and releasing the real key. Win never locks.
fn press_win_alone(state: &mut AppState, key: &asprena_core::pc_keyboard::PcKey) -> bool {
    use asprena_core::pc_keyboard::PcKind;
    if key.kind != PcKind::Win || !state.keyboard.pc_mods.win {
        return false;
    }
    let mut mods = state.keyboard.pc_mods;
    mods.win = false;
    state.push_action(UiAction::PcKey {
        scan: key.scan,
        extended: key.extended,
        mods,
        text: None,
    });
    state.keyboard.pc_locked.win = false;
    state.keyboard.pc_mods = state.keyboard.pc_locked;
    state.keyboard.pc_mod_tap = None;
    true
}

/// A tap on a PC modifier key: one tap holds it for the next key, a quick
/// second tap locks it on until it is tapped again.
fn tap_modifier(
    state: &mut AppState,
    kind: asprena_core::pc_keyboard::PcKind,
    now: std::time::Instant,
) {
    const DOUBLE_TAP: std::time::Duration = std::time::Duration::from_millis(450);
    let kb = &mut state.keyboard;
    let double = matches!(kb.pc_mod_tap, Some((k, at)) if k == kind && now.duration_since(at) <= DOUBLE_TAP);
    if kb.pc_locked.is(kind) {
        kb.pc_locked.set(kind, false);
        kb.pc_mods.set(kind, false);
        kb.pc_mod_tap = None;
    } else if double {
        kb.pc_locked.set(kind, true);
        kb.pc_mods.set(kind, true);
        kb.pc_mod_tap = None;
    } else {
        kb.pc_mods.toggle(kind);
        kb.pc_mod_tap = Some((kind, now));
    }
}

fn header(p: &mut Part, state: &mut AppState) {
    let theme = &state.theme.clone();
    p.row(|p| {
        p.right();
        if icon_button(p, theme, Icon::Close, 34.0, state.t("app.close"), false).clicked {
            state.push_action(UiAction::ToggleKeyboard);
        }
        let locked = state.cfg.keyboard.locked;
        if icon_button(p, theme, if locked { Icon::Lock } else { Icon::Unlock }, 34.0, state.t("panels.locked"), locked).clicked {
            state.cfg.keyboard.locked = !locked;
            state.mark_dirty();
        }
        // Where keys go; tap to switch.
        let to_game = state.keyboard.target == KeyTarget::VrApp;
        let name = match &state.keyboard.vr_app_name {
            Some(name) if to_game => name,
            _ if to_game => l(state, "VR アプリ", "VR app"),
            _ => l(state, "デスクトップ", "Desktop"),
        };
        let to = format!("{} {name}", l(state, "送り先:", "To:"));
        let fill = if to_game { parts::accent(theme, 0.48) } else { parts::sunken(theme, 0.75) };
        let words = Style::size(16.0).color(parts::text(theme, 0.95)).of(&to);
        let r = button(p, PushButton { least: xy(120.0, 36.0), fill: Some(fill), rounding: Some(6.0), ..PushButton::of(words) });
        let explain = l(
            state,
            "押すとデスクトップと VR アプリを切り替えます。VR アプリへ送る間は、ゲームへのボタン入力を止めます。",
            "Tap to switch between the desktop and the VR app. While typing into the VR app, its controller input is paused.",
        );
        if r.tip(p, explain).clicked {
            state.push_action(UiAction::ToggleKeyTarget);
        }
        // Right to left: largest first.
        for (size, name) in [
            (PcSize::Full, l(state, "大", "Large")),
            (PcSize::Standard, l(state, "中", "Medium")),
            (PcSize::Compact, l(state, "小", "Small")),
        ] {
            let selected = state.cfg.keyboard.pc_size == size;
            let (color, fill) = if selected { (parts::text(theme, 1.0), parts::accent(theme, 0.36)) } else { (parts::dim(theme, 0.95), Color::TRANSPARENT) };
            let words = Style::size(15.0).color(color).of(name);
            let r = button(p, PushButton { least: xy(64.0, 34.0), fill: Some(fill), rounding: Some(6.0), ..PushButton::of(words) });
            if r.clicked && !selected {
                state.cfg.keyboard.pc_size = size;
                state.keyboard.pc_held = [None; 2];
                state.keyboard.pc_repeat = None;
                state.mark_dirty();
            }
        }
        p.left();
        parts::label_icon(p, Icon::Keyboard, 26.0, parts::accent(theme, 1.0));
        label(p, Style::size(18.0).color(parts::text(theme, 0.95)).of(state.t("keyboard.title")));
    });
}

/// Arrows and Backspace are drawn as shapes. False for the other keys.
fn paint_sign(p: &mut Part, rect: Rect, key: &PcKey, color: Color) -> bool {
    let c = rect.middle();
    let s = (rect.height().min(rect.width()) * 0.2).clamp(7.0, 16.0);
    let stroke = Stroke::new(2.5, color);
    let dir: Xy = match key.scan {
        0x4B if key.extended => xy(-1.0, 0.0),
        0x4D if key.extended => xy(1.0, 0.0),
        0x48 if key.extended => xy(0.0, -1.0),
        0x50 if key.extended => xy(0.0, 1.0),
        0x0E => {
            // A key cap pointing left with an × inside.
            let (w, h) = (s * 1.6, s * 0.9);
            let cap = [(-w, 0.0), (-w * 0.45, -h), (w, -h), (w, h), (-w * 0.45, h)];
            p.paint(Shape::closed_line(cap.map(|(x, y)| c + xy(x, y)), stroke));
            let (x, d) = (c + xy(w * 0.25, 0.0), h * 0.45);
            p.paint(Shape::segment(x + xy(-d, -d), x + xy(d, d), stroke));
            p.paint(Shape::segment(x + xy(-d, d), x + xy(d, -d), stroke));
            return true;
        }
        _ => return false,
    };
    let (tip, side) = (c + dir * s, xy(-dir.y, dir.x) * s * 0.6);
    p.paint(Shape::segment(c - dir * s, tip, stroke));
    for side in [side, side * -1.0] {
        p.paint(Shape::segment(tip, tip - dir * s * 0.7 + side, stroke));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use asprena_gui::text::FixedWidth;
    use asprena_gui::{Event, Text};

    use crate::ui::clicks;
    use crate::ui::own::Own;

    fn screen() -> Own {
        Own::new(SurfaceId::Keyboard, keyboard, Text::shared(FixedWidth))
    }

    fn frame(own: &mut Own, state: &mut AppState, events: Vec<Event>) -> Vec<u16> {
        own.build(state, (1600, 620), 1.0, false, events, &[], 0.0);
        state
            .actions
            .drain(..)
            .filter_map(|a| match a {
                UiAction::PcKey { scan, .. } => Some(scan),
                _ => None,
            })
            .collect()
    }

    fn button(pos: Xy, pressed: bool) -> Event {
        Event::PointerButton { hand: Hand::MOUSE,
            pos,
            button: Button::Primary,
            pressed,
        }
    }

    const K: Xy = xy(950.0, 380.0);
    const Q: Xy = xy(245.0, 290.0);

    fn board() -> (Own, AppState) {
        let mut state = clicks::state();
        state.keyboard.jis_hardware = true;
        let mut own = screen();
        frame(&mut own, &mut state, vec![]);
        (own, state)
    }
    fn by(hand: Hand, pos: Xy, pressed: bool) -> Event {
        Event::PointerButton { hand, pos, button: Button::Primary, pressed }
    }
    fn wait() {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    /// The right hand holds "k" while the left one presses "q": both type, and only "q"
    /// repeats, until it is let go.
    #[test]
    fn a_key_counts_while_the_other_hand_holds_one() {
        let (mut own, mut state) = board();
        let mut go = |events| frame(&mut own, &mut state, events);
        assert_eq!(go(vec![by(Hand::Right, K, true)]), [0x25]);
        assert_eq!(go(vec![by(Hand::Left, Q, true)]), [0x10]);
        assert_eq!(go(vec![]), [0_u16; 0]);
        wait();
        assert_eq!(go(vec![]), [0x10], "the last one repeats");
        assert_eq!(go(vec![by(Hand::Right, K, false)]), [0_u16; 0], "letting go of the first changes nothing");
        wait();
        assert_eq!(go(vec![]), [0x10]);
        assert_eq!(go(vec![by(Hand::Left, Q, false)]), [0_u16; 0]);
        wait();
        assert_eq!(go(vec![]), [0_u16; 0]);
    }

    #[test]
    fn what_both_hands_do_in_one_frame_is_typed_in_order() {
        use Hand::{Left, Right};
        let (mut own, mut state) = board();
        let mut go = |events| frame(&mut own, &mut state, events);
        assert_eq!(go(vec![by(Left, Q, true), by(Right, K, true)]), [0x10, 0x25]);
        assert_eq!(go(vec![by(Left, Q, false), by(Right, K, false)]), [0_u16; 0]);
        assert_eq!(go(vec![by(Right, K, true), by(Right, K, false), by(Left, Q, true), by(Right, K, true), by(Left, Q, false)]), [0x25, 0x10, 0x25]);
        assert_eq!(go(vec![by(Right, K, false)]), [0_u16; 0]);
        // Pressed, and the laser is elsewhere by the end of the frame.
        assert_eq!(go(vec![by(Right, K, true), Event::PointerMoved(Right, Q), by(Right, Q, false)]), [0x25]);
    }

    /// One hand holds the key: the other does not type it again, and does not let go of it.
    #[test]
    fn a_key_has_one_holder() {
        use Hand::{Left, Right};
        let (mut own, mut state) = board();
        let mut go = |events| frame(&mut own, &mut state, events);
        assert_eq!(go(vec![by(Right, K, true)]), [0x25]);
        assert_eq!(go(vec![by(Left, K, true)]), [0_u16; 0]);
        assert_eq!(go(vec![by(Left, K, false)]), [0_u16; 0]);
        wait();
        assert_eq!(go(vec![]), [0x25], "still held");
        assert_eq!(go(vec![Event::PointerCancelled(Right)]), [0_u16; 0]);
        wait();
        assert_eq!(go(vec![]), [0_u16; 0], "a cancelled press does not repeat");
        assert_eq!(go(vec![by(Left, K, true)]), [0x25]);
    }

    /// Shift ends with the click; a locked Ctrl stays, and Win waits for its key.
    #[test]
    fn a_click_takes_the_held_modifiers() {
        let (_, mut state) = board();
        let t = std::time::Instant::now();
        super::tap_modifier(&mut state, PcKind::Shift, t);
        super::tap_modifier(&mut state, PcKind::Win, t);
        state.keyboard.pc_locked.set(PcKind::Ctrl, true);
        state.keyboard.pc_mods.set(PcKind::Ctrl, true);
        let held = state.keyboard.pc_mods;
        state.keyboard_open = false;
        assert!(!super::take_click_mods(&mut state).any() && state.keyboard.pc_mods == held);
        state.keyboard_open = true;
        state.keyboard.target = KeyTarget::VrApp;
        assert!(!super::take_click_mods(&mut state).any() && state.keyboard.pc_mods == held);
        state.keyboard.target = KeyTarget::Desktop;
        assert_eq!(super::take_click_mods(&mut state), PcModifiers { shift: true, ctrl: true, ..Default::default() });
        assert_eq!(state.keyboard.pc_mods, PcModifiers { ctrl: true, win: true, ..Default::default() });
    }

    /// Shift by one hand is for the next key of the other.
    #[test]
    fn shift_with_one_hand_and_a_letter_with_the_other() {
        let (mut own, mut state) = board();
        own.build(&mut state, (1600, 620), 1.0, false, vec![by(Hand::Left, xy(100.0, 470.0), true), by(Hand::Right, K, true)], &[], 0.0);
        let shifts: Vec<_> = state.actions.iter().filter_map(|a| if let UiAction::PcKey { mods, .. } = a { Some(mods.shift) } else { None }).collect();
        assert_eq!((shifts, state.keyboard.pc_mods.shift), (vec![true], false));
        let hands: Vec<_> = state.actions.iter().filter(|a| matches!(a, UiAction::KeyboardKey(_))).cloned().collect();
        assert_eq!(hands, [asprena_core::config::Hand::Left, asprena_core::config::Hand::Right].map(UiAction::KeyboardKey));
    }

    /// However two hands rattle on it, every press on a key that the other does not hold types
    /// once.
    #[test]
    fn nothing_is_typed_twice_or_lost() {
        let (mut own, mut state) = board();
        // Letters only, so that nothing depends on Shift.
        let keys = [(K, 0x25), (Q, 0x10)];
        let mut seed = 9_u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let (mut held, mut total) = ([None; 2], 0);
        for _ in 0..3000 {
            let (mut events, mut wanted) = (Vec::new(), Vec::new());
            for _ in 0..next(5) {
                let i = next(2) as usize;
                let hand = Hand::ALL[i];
                if let Some(key) = held[i].take() {
                    let (at, _): (Xy, u16) = keys[key];
                    events.push(if next(4) == 0 { Event::PointerGone(hand) } else { by(hand, at, false) });
                } else {
                    let key = next(2) as usize;
                    events.push(by(hand, keys[key].0, true));
                    if held[1 - i] != Some(key) {
                        wanted.push(keys[key].1);
                        held[i] = Some(key);
                    } else {
                        events.push(by(hand, keys[key].0, false));
                    }
                }
            }
            total += wanted.len();
            // Nothing repeats meanwhile.
            state.keyboard.pc_repeat = None;
            assert_eq!(frame(&mut own, &mut state, events), wanted);
        }
        assert!(total > 1000);
    }

    /// The tall JIS Enter is pressed from its lower half too.
    #[test]
    fn tall_enter_lower_half() {
        let dir = std::env::temp_dir().join("asprena-kb-test2");
        let paths = asprena_core::config::AppPaths::for_test(dir);
        let mut state = AppState::new(asprena_core::config::Config::default(), paths, None);
        state.keyboard_open = true;
        state.keyboard.jis_hardware = true;
        let mut own = screen();
        let p = xy(1500.0, 390.0);
        frame(&mut own, &mut state, vec![]);
        let typed = frame(&mut own, &mut state, vec![Event::PointerMoved(Hand::MOUSE, p), button(p, true)]);
        assert_eq!(typed, vec![0x1C]);
    }
    /// One Shift tap is for the next key; a quick double tap locks it until
    /// the next tap.
    #[test]
    fn shift_double_tap_locks() {
        use asprena_core::pc_keyboard::PcKind;
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join("asprena-kb-test3");
        let paths = asprena_core::config::AppPaths::for_test(dir);
        let mut state = AppState::new(asprena_core::config::Config::default(), paths, None);
        let t = Instant::now();
        super::tap_modifier(&mut state, PcKind::Shift, t);
        assert!(state.keyboard.pc_mods.shift && !state.keyboard.pc_locked.shift);
        super::tap_modifier(&mut state, PcKind::Shift, t + Duration::from_millis(200));
        assert!(state.keyboard.pc_mods.shift && state.keyboard.pc_locked.shift);
        // A slow tap later unlocks.
        super::tap_modifier(&mut state, PcKind::Shift, t + Duration::from_secs(3));
        assert!(!state.keyboard.pc_mods.shift && !state.keyboard.pc_locked.shift);
        // Two slow taps: on, then off, never locked.
        super::tap_modifier(&mut state, PcKind::Shift, t + Duration::from_secs(5));
        super::tap_modifier(&mut state, PcKind::Shift, t + Duration::from_secs(6));
        assert!(!state.keyboard.pc_mods.shift && !state.keyboard.pc_locked.shift);
    }

    /// Win once arms it for the next key; Win again sends Win by itself.
    #[test]
    fn win_twice_sends_win_alone() {
        use asprena_core::pc_keyboard::{PcKey, PcKind};
        let dir = std::env::temp_dir().join("asprena-kb-test4");
        let paths = asprena_core::config::AppPaths::for_test(dir);
        let mut state = AppState::new(asprena_core::config::Config::default(), paths, None);
        let win: PcKey = pc_rows(&state)
            .into_iter()
            .flatten()
            .find(|k| k.kind == PcKind::Win)
            .expect("layout has a Win key");
        assert!(!press_win_alone(&mut state, &win));
        super::tap_modifier(&mut state, PcKind::Win, std::time::Instant::now());
        assert!(state.keyboard.pc_mods.win);
        assert!(press_win_alone(&mut state, &win));
        assert!(!state.keyboard.pc_mods.win && !state.keyboard.pc_locked.win);
        let sent: Vec<_> = state
            .actions
            .drain(..)
            .filter_map(|a| match a {
                UiAction::PcKey { scan, extended, mods, .. } => Some((scan, extended, mods.win)),
                _ => None,
            })
            .collect();
        assert_eq!(sent, vec![(0x5B, true, false)]);
    }

    /// A right or middle click types too: the trigger with a thumb resting on a face button.
    #[test]
    fn other_buttons_type_too() {
        let at = xy(950.0, 380.0);
        let typed = |button| {
            let mut state = clicks::state();
            let mut own = screen();
            let press = Event::PointerButton { hand: Hand::MOUSE, pos: at, button, pressed: true };
            frame(&mut own, &mut state, vec![Event::PointerMoved(Hand::MOUSE, at), press])
        };
        let left = typed(Button::Primary);
        assert_eq!(left.len(), 1);
        assert_eq!(typed(Button::Secondary), left);
        assert_eq!(typed(Button::Middle), left);
    }

    #[test]
    fn its_buttons_work() {
        use asprena_core::pc_keyboard::PcSize;
        for (size, jis, w) in [(PcSize::Compact, true, 1600), (PcSize::Full, false, 2453)] {
            let mut state = clicks::state();
            state.keyboard.jis_hardware = jis;
            state.cfg.keyboard.pc_size = size;
            let places = (0..36).flat_map(|y| (0..w / 23).map(move |x| xy(x as f32 * 23.0 + 4.3, y as f32 * 17.0 + 3.3)));
            let done = |s: &mut AppState| {
                let k = &mut s.keyboard;
                k.pc_mod_tap = None;
                (k.pc_mods, k.pc_locked) = Default::default();
                let now = std::mem::replace(&mut s.cfg.keyboard.pc_size, size);
                !std::mem::take(&mut s.actions).is_empty() || now != size
            };
            let clicks = clicks::count((SurfaceId::Keyboard, keyboard), (w as u32, 620), 1.0, state, places, done);
            assert!(clicks > 1500, "{clicks}");
        }
    }
}
