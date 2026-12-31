//! What the screens are made of.

use std::ops::RangeInclusive;

use asprena_core::config::Language;
use asprena_core::i18n::tr;
use asprena_core::theme::Theme;
use asprena_gui::number::{number_text, parse_number};
use asprena_gui::{
    button, choice, field, fold_as, label, list, slider, xy, Align, Answer, Color, Corners, Edited, Field, Frame, Gui, Id, Key, Padding, Part, PushButton, React, Rect,
    Shadow, Shape, Slider, Stroke, Style,
};

use super::icons::{self, Icon};
use super::own::color;
use crate::state::SettingsTab;

/// How strong the accent lies behind the chosen tab.
pub const CHOSEN: f32 = 0.26;

pub fn accent(theme: &Theme, alpha: f32) -> Color {
    color(theme.accent, alpha)
}
pub fn text(theme: &Theme, alpha: f32) -> Color {
    color(theme.text, alpha)
}
pub fn dim(theme: &Theme, alpha: f32) -> Color {
    color(theme.text_dim, alpha)
}
pub fn success(theme: &Theme, alpha: f32) -> Color {
    color(theme.success, alpha)
}
pub fn warning(theme: &Theme, alpha: f32) -> Color {
    color(theme.warning, alpha)
}
pub fn danger(theme: &Theme, alpha: f32) -> Color {
    color(theme.danger, alpha)
}
/// Something that plays.
pub const MEDIA: Color = Color::rgb(196, 166, 246);

pub fn bg(theme: &Theme, alpha: f32) -> Color {
    color(theme.bg, alpha)
}
pub fn elevated(theme: &Theme, alpha: f32) -> Color {
    color(theme.bg_elevated, alpha)
}
pub fn sunken(theme: &Theme, alpha: f32) -> Color {
    color(theme.bg_sunken, alpha)
}
pub fn border(theme: &Theme, alpha: f32) -> Color {
    color(theme.border, alpha)
}

pub fn icon_button(p: &mut Part, theme: &Theme, icon: Icon, size: f32, tooltip: &str, selected: bool) -> Answer {
    icon_button_in(p, theme, icon, size, 0.28, tooltip, selected)
}

/// With `edge` (share of the size) free on every side of the icon.
pub fn icon_button_in(p: &mut Part, theme: &Theme, icon: Icon, size: f32, edge: f32, tooltip: &str, selected: bool) -> Answer {
    let (rect, r) = p.widget(xy(size, size), React::Click);
    if selected || r.pointed {
        let fill = if selected { accent(theme, 0.34) } else { accent(theme, 0.18) };
        p.paint(Shape::rect_filled(rect, Corners::all(size * 0.28), fill));
    }
    let color = match (selected, r.pointed) {
        (true, _) => accent(theme, 1.0),
        (_, true) => text(theme, 0.95),
        _ => dim(theme, 0.95),
    };
    icons::draw(rect.inset(size * edge), icon, color, (size * 0.075).clamp(1.2, 2.2), &mut |s| p.paint(s));
    if !tooltip.is_empty() {
        r.tip(p, tooltip);
    }
    r
}

pub fn label_icon(p: &mut Part, icon: Icon, size: f32, color: Color) {
    let rect = p.put(xy(size, size));
    icons::draw(rect.inset(size * 0.12), icon, color, (size * 0.08).clamp(1.0, 2.0), &mut |s| p.paint(s));
}

pub fn glass(theme: &Theme, strength: f32) -> Frame {
    Frame {
        padding: Padding::all(14.0),
        rounding: 14.0,
        fill: elevated(theme, 0.86 * strength),
        line: Some(Stroke::new(1.0, border(theme, 0.75))),
        shadow: Some(Shadow { offset: xy(0.0, 6.0), blur: 24.0, color: Color::black(if theme.dark { 90 } else { 30 }) }),
    }
}

pub fn card<R: Default>(p: &mut Part, theme: &Theme, add: impl FnOnce(&mut Part) -> R) -> R {
    p.boxed(&glass(theme, 0.9), add)
}

/// Lists right below each other would look like one, so settings stand further apart than other things.
fn apart<R>(add: impl FnOnce(&mut Part) -> R) -> impl FnOnce(&mut Part) -> R {
    |p| {
        p.gaps.gap.y += 4.0;
        add(p)
    }
}

/// A title and a card below it.
pub fn section<R: Default>(p: &mut Part, theme: &Theme, title: &str, add: impl FnOnce(&mut Part) -> R) -> R {
    p.stack(|p| {
        p.space(4.0);
        label(p, Style::size(14.0).color(accent(theme, 1.0)).of(explained(title).0));
        p.space(2.0);
        let r = card(p, theme, apart(add));
        p.space(8.0);
        r
    })
}

/// What is seldom changed on a tab (`name`: of the tab, or what it is about): a card at its end that is closed at first. `changed`: for
/// each setting in it, whether it is no longer as it came; how many are is in the title.
pub fn details<R: Default>(p: &mut Part, theme: &Theme, lang: Language, name: &str, changed: &[bool], add: impl FnOnce(&mut Part) -> R) -> R {
    let n = changed.iter().filter(|c| **c).count();
    let mut title = tr(lang, "app.details").to_string();
    if n > 0 {
        title += &format!(" ({})", tr(lang, "app.changed").replace("{n}", &n.to_string()));
    }
    let r = card(p, theme, |p| fold_as(p, name, &title, apart(add)).unwrap_or_default());
    p.space(8.0);
    r
}

/// Whether a slider is somewhere else than at `usual`.
pub fn moved(value: f32, usual: f32) -> bool {
    (value - usual).abs() > 0.001
}

/// The name of a setting, and what changing it does (its second line; empty without one).
fn explained(title: &str) -> (&str, &str) {
    title.split_once('\n').unwrap_or((title, ""))
}

pub fn hint(p: &mut Part, text: &str, theme: &Theme) {
    label(p, Style::size(13.0).color(dim(theme, 1.0)).of(text));
}

/// A second press counts as one of its own only after this (seconds): a trigger can jump …
const TOO_SOON: f64 = 0.4;
/// … and it is not forgotten what the first one was for until this.
const SURE: f64 = 4.0;

/// A button for what cannot be undone. The first press only asks, by saying `again`; true at
/// the second. `armed`: which such button was pressed last, and when; there is one at a time.
pub fn press_twice(p: &mut Part, theme: &Theme, armed: &mut Option<(Id, f64)>, id: Id, words: &str, again: &str) -> bool {
    let now = p.gui.time();
    let passed = armed.filter(|a| a.0 == id).map(|(_, then)| now - then).filter(|s| (0.0..SURE).contains(s));
    // As wide as the wider text: the second press finds it where the first one did.
    let wide = [words, again].map(|t| p.lay(t, f32::INFINITY).size().x).into_iter().fold(0.0, f32::max);
    let least = xy(wide + 2.0 * p.gaps.padding.x, 0.0);
    let (words, fill) = if let Some(passed) = passed {
        p.gui.request_repaint_after(SURE - passed);
        let on_it = if theme.dark { Color::BLACK } else { Color::WHITE };
        (Style::USUAL.color(on_it).of(again), Some(danger(theme, 1.0)))
    } else {
        (Style::USUAL.color(danger(theme, 1.0)).of(words), None)
    };
    if !button(p, PushButton { least, fill, ..PushButton::of(words) }).clicked {
        return false;
    }
    match passed {
        Some(passed) if passed >= TOO_SOON => *armed = None,
        Some(_) => return false,
        None => {
            *armed = Some((id, now));
            p.gui.request_repaint();
            return false;
        }
    }
    true
}

/// A bare on/off switch (no label).
pub fn switch(p: &mut Part, value: &mut bool, theme: &Theme) -> Edited {
    let (rect, answer) = p.widget(xy(46.0, 26.0), React::Click);
    *value ^= answer.clicked;
    let fill = if *value { accent(theme, 1.0) } else { sunken(theme, 0.9) };
    let rounding = Corners::all(13.0);
    p.paint(Shape::rect_filled(rect, rounding, fill));
    p.paint(Shape::rect_stroke(rect, rounding, Stroke::new(1.0, border(theme, 0.85))));
    let x = if *value { rect.right - 13.0 } else { rect.left + 13.0 };
    p.paint(Shape::circle_filled(xy(x, rect.middle().y), 9.0, Color::WHITE));
    Edited { changed: answer.clicked, answer }
}

/// A switch that is not a setting: nothing to go back to.
pub fn plain_toggle(p: &mut Part, theme: &Theme, title: &str, explain: &str, value: &mut bool) -> bool {
    let usual = *value;
    setting_toggle(p, theme, title, explain, value, usual)
}

/// A switch at the right end of a row that reacts as a whole. True when it was changed.
pub fn setting_toggle(p: &mut Part, theme: &Theme, title: &str, explain: &str, value: &mut bool, usual: bool) -> bool {
    let back = p.next_name().with("back");
    let named = p.row(|p| {
        p.right();
        knob(p, theme, *value);
        p.left();
        Some(name(p, theme, title, explain))
    });
    // Shown from the next frame on.
    let mut clicked = p.react(p.last(), React::Click).clicked;
    clicked |= *value != usual && named.is_some_and(|named| back_button(p, theme, back, named));
    *value ^= clicked;
    clicked
}

/// After the name of a setting that is not as Asprena comes: puts it back. True when pressed.
/// It takes no place, so that nothing moves while a slider is dragged.
pub fn back_button(p: &mut Part, theme: &Theme, id: Id, named: Rect) -> bool {
    let rect = Rect::centred(xy(named.right + 20.0, named.middle().y), xy(28.0, 28.0));
    let r = p.react_as(id, rect, React::Click);
    p.paint(Shape::rect_filled(rect.inset(1.0), Corners::all(8.0), accent(theme, if r.pointed { 0.34 } else { 0.13 })));
    icons::draw(rect.inset(4.0), Icon::Refresh, text(theme, 0.95), 1.6, &mut |s| p.paint(s));
    r.clicked
}

fn knob(p: &mut Part, theme: &Theme, on: bool) {
    let track = p.put(xy(38.0, 22.0));
    let (fill, color, x) = if on {
        (accent(theme, 1.0), text(theme, 1.0), track.right - 11.0)
    } else {
        (sunken(theme, 0.9), dim(theme, 0.9), track.left + 11.0)
    };
    p.paint(Shape::rect_filled(track, Corners::all(11.0), fill));
    p.paint(Shape::circle_filled(xy(x, track.middle().y), 8.5, color));
}

pub fn color_button(p: &mut Part, color: Color, size: f32, tooltip: &str) -> Answer {
    let (rect, r) = p.widget(xy(size, size), React::Click);
    let rounding = Corners::all(size * 0.28);
    p.paint(Shape::rect_filled(rect, rounding, color));
    p.paint(Shape::rect_stroke(rect, rounding, Stroke::new(1.0, Color::white(120))));
    r.tip(p, tooltip)
}

pub fn status_dot(p: &mut Part, color: Color, size: f32) {
    let rect = p.put(xy(size, size));
    p.paint(Shape::circle_filled(rect.middle(), size * 0.35, color));
}

/// One of the tabs on the left. Usually 38 high.
pub fn nav_button(p: &mut Part, theme: &Theme, icon: Icon, title: &str, selected: bool, height: f32) -> Answer {
    let size = xy(p.width(), height);
    let (rect, r) = p.widget(size, React::Click);
    let middle = rect.middle().y;
    let (icon_color, text_color) = if selected { (accent(theme, 1.0), text(theme, 1.0)) } else { (dim(theme, 0.95), dim(theme, 0.95)) };
    if selected || r.pointed {
        let fill = if selected { accent(theme, CHOSEN) } else { accent(theme, 0.13) };
        p.paint(Shape::rect_filled(rect, Corners::all(9.0), fill));
    }
    let place = Rect::centred(xy(rect.left + 20.0, middle), xy(17.0, 17.0));
    icons::draw(place, icon, icon_color, 1.6, &mut |s| p.paint(s));
    p.text_at(xy(rect.left + 38.0, middle), (Align::Min, Align::Center), Style::size(14.0).color(text_color).of(title));
    if selected {
        let mark = Rect::centred(xy(rect.right - 2.0, middle), xy(3.0, 20.0));
        p.paint(Shape::rect_filled(mark, Corners::all(2.0), accent(theme, 1.0)));
    }
    r
}

/// True in the frame where another settings tab (or the changelog) shows than in the last one (a new tab
/// starts at its top).
pub fn tab_changed(gui: &mut Gui, key: &str, tab: SettingsTab, changelog: bool) -> bool {
    gui.shows_other(Id::new(("last-tab", key)), tab as u64 * 2 + u64::from(changelog))
}

/// A slider with its title on the left and its value on the right.
pub fn slider_f32(p: &mut Part, theme: &Theme, title: &str, value: &mut f32, usual: f32, range: RangeInclusive<f32>, suffix: &str) -> bool {
    // Wide ranges (degrees, milliseconds) read better as whole numbers.
    let decimals = if range.end() - range.start() >= 20.0 { 0 } else { 2 };
    titled_slider(p, theme, title, (value, usual), range, suffix, decimals)
}

pub fn slider_u32(p: &mut Part, theme: &Theme, title: &str, value: &mut u32, usual: u32, range: RangeInclusive<u32>, suffix: &str) -> bool {
    let mut v = *value as f32;
    let changed = titled_slider(p, theme, title, (&mut v, usual as f32), *range.start() as f32..=*range.end() as f32, suffix, 0);
    if changed {
        *value = v.round() as u32;
    }
    changed
}

fn titled_slider(p: &mut Part, theme: &Theme, title: &str, (value, usual): (&mut f32, f32), range: RangeInclusive<f32>, suffix: &str, decimals: usize) -> bool {
    let back = Some(usual).filter(|u| moved(*value, *u));
    titled(p, theme, title, value, back, |p, value| {
        let half = 0.5 * p.width();
        let typed = typed_number(p, theme, *value, suffix, decimals);
        let typed = typed.map(|v| v.clamp(*range.start(), *range.end())).filter(|v| v != value);
        *value = typed.unwrap_or(*value);
        // All sliders of a page begin at the same place.
        let length = (p.width() - half).max(80.0);
        // No finer than what is shown.
        let step = if decimals == 0 { 1.0 } else { 0.01 };
        slider(p, value, Slider { length, step, number: false, ..range.into() }).changed || typed.is_some()
    })
}

/// The number beside a slider. A click makes it a field; returns what was typed there once
/// Enter or a click elsewhere ends it (Escape leaves the number as it was).
fn typed_number(p: &mut Part, theme: &Theme, value: f32, suffix: &str, decimals: usize) -> Option<f32> {
    let id = p.next_name().with("typed");
    let size = xy(78.0, 30.0);
    let Some(mut typed) = p.gui.take_typed(id) else {
        let (rect, r) = p.widget(size, React::Click);
        if r.pointed {
            p.paint(Shape::rect_filled(rect, Corners::all(7.0), accent(theme, 0.24)));
        }
        let number = number_text(f64::from(value), decimals);
        // Where it also is while it is typed over.
        p.text_at(rect.right_middle() - xy(8.0, 0.0), (Align::Max, Align::Center), Style::size(14.0).color(text(theme, 1.0)).of(&format!("{number}{suffix}")));
        if r.clicked {
            p.gui.keep_typed(id, number);
            p.gui.wants_typing = true;
        }
        return None;
    };
    let name = id.with("field");
    field(p, &mut typed, Field { name: Some(name), size: Some(size), align: Align::Max, ..Field::USUAL });
    if p.gui.lost_focus(name) {
        // Left as it was shown, it keeps what was rounded off.
        if typed == number_text(f64::from(value), decimals) || p.gui.key_pressed(Key::Escape) {
            return None;
        }
        return parse_number(typed.trim().trim_end_matches(suffix.trim())).map(|v| v as f32);
    }
    p.gui.focus(name);
    p.gui.keep_typed(id, typed);
    None
}

/// A list to choose from, with its title on the left. True when another one was chosen.
pub fn combo<T: PartialEq + Copy>(p: &mut Part, theme: &Theme, title: &str, current: &mut T, usual: T, options: &[(T, &str)]) -> bool {
    let back = Some(usual).filter(|u| u != current);
    titled(p, theme, title, current, back, |p, current| {
        let chosen = options.iter().find(|(v, _)| v == current).map_or("—", |(_, s)| *s);
        let mut changed = false;
        list(p, explained(title).0, chosen, 190.0, |p| {
            for (v, text) in options {
                if choice(p, v == current, *text).clicked {
                    *current = *v;
                    changed = true;
                }
            }
        });
        changed
    })
}

/// A row: the title on the left, what it does below it, `add` from the right. `back`: what a
/// button after the title puts back. True when `value` was changed.
fn titled<T>(p: &mut Part, theme: &Theme, title: &str, value: &mut T, back: Option<T>, add: impl FnOnce(&mut Part, &mut T) -> bool) -> bool {
    let id = p.next_name().with("back");
    let (mut changed, named): (bool, Option<Rect>) = p.row(|p| {
        p.right();
        let changed = add(p, value);
        p.left();
        (changed, name(p, theme, title, "").into())
    });
    // Without a place for the name the row is out of sight.
    if let (Some(usual), Some(named)) = (back, named) {
        if back_button(p, theme, id, named) {
            *value = usual;
            changed = true;
        }
    }
    changed
}

/// The name of a setting and what it does (`explain`, or else its second line). Returns where the name is.
fn name(p: &mut Part, theme: &Theme, title: &str, explain: &str) -> Rect {
    let (title, what) = explained(title);
    let explain = if explain.is_empty() { what } else { explain };
    let title = Style::size(14.0).color(text(theme, 0.95)).of(title);
    if explain.is_empty() {
        label(p, title);
        return p.last();
    }
    let mut named = p.last();
    p.stack(|p| {
        p.gaps.gap.y = 3.0;
        label(p, title);
        named = p.last();
        hint(p, explain, theme);
    });
    named
}

#[cfg(test)]
mod tests {
    use asprena_gui::text::FixedWidth;
    use asprena_gui::{Event, Hand, Layer, Text, Xy};

    use super::*;
    use crate::ui::clicks;

    /// Presses at each of these times (seconds); returns at which it did something, and where
    /// the button was in every frame.
    fn pressed_at(times: &[f64]) -> (Vec<f64>, Vec<Rect>) {
        let theme = clicks::state().theme;
        let (mut g, mut armed) = (Gui::new(Text::shared(FixedWidth)), None);
        g.screen = Rect::new(Xy::ZERO, xy(300.0, 100.0));
        let (mut did, mut places) = (Vec::new(), Vec::new());
        let mut frame = |time: f64, events: Vec<Event>| {
            g.begin(time, 1.0, events);
            let screen = g.screen;
            if press_twice(&mut g.part("test", Layer::MAIN, screen), &theme, &mut armed, Id::new("it"), "Delete", "Press again") {
                did.push(time);
            }

            g.end();
            places.extend(g.pressable());
        };
        frame(0.0, vec![]);
        for t in times {
            let at = xy(20.0, 15.0);
            let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: at, button: asprena_gui::Button::Primary, pressed };
            frame(t - 0.02, vec![Event::PointerMoved(Hand::MOUSE, at), button(true)]);
            frame(*t, vec![button(false)]);
            frame(t + 0.01, vec![]);
        }
        (did, places)
    }

    #[test]
    fn a_setting_is_put_back_by_the_button_after_its_name() {
        let theme = clicks::state().theme;
        let mut g = Gui::new(Text::shared(FixedWidth));
        g.screen = Rect::new(Xy::ZERO, xy(600.0, 300.0));
        let mut now = (false, 0.9, 3);
        let mut time = 0.0;
        let mut frame = |now: &mut (bool, f32, i32), events: Vec<Event>| {
            time += 0.4;
            g.begin(time, 1.0, events);
            let screen = g.screen;
            let p = &mut g.part("test", Layer::MAIN, screen);
            // Away from the edge, which would cut the first button.
            p.space(20.0);
            let changed = [
                setting_toggle(p, &theme, "On\nWhat it does", "", &mut now.0, true),
                slider_f32(p, &theme, "Size", &mut now.1, 0.5, 0.0..=1.0, ""),
                combo(p, &theme, "Kind", &mut now.2, 1, &[(1, "One"), (3, "Three")]),
            ];
            g.end();
            // The buttons are the only square ones of this size.
            let buttons: Vec<_> = g.pressable().filter(|r| (r.width() - 28.0).abs() + (r.height() - 28.0).abs() < 0.01).map(|r| r.middle()).collect();
            (changed.iter().filter(|c| **c).count(), buttons)
        };
        frame(&mut now, vec![]);
        for left in (0..3).rev() {
            let (_, buttons) = frame(&mut now, vec![]);
            assert_eq!(buttons.len(), left + 1);
            let button = |pressed| Event::PointerButton { hand: Hand::MOUSE, pos: buttons[0], button: asprena_gui::Button::Primary, pressed };
            assert_eq!(frame(&mut now, vec![Event::PointerMoved(Hand::MOUSE, buttons[0]), button(true)]).0, 0);
            assert_eq!(frame(&mut now, vec![button(false)]).0, 1, "only this one, once");
        }
        assert_eq!(now, (true, 0.5, 1));
        assert!(frame(&mut now, vec![]).1.is_empty());
    }

    #[test]
    fn what_cannot_be_undone_is_pressed_twice() {
        for (times, did) in [
            (vec![1.0], vec![]),
            (vec![1.0, 2.0], vec![2.0]),
            // The trigger jumped; the press after that counts.
            (vec![1.0, 1.2], vec![]),
            (vec![1.0, 1.2, 2.0], vec![2.0]),
            // Forgotten meanwhile: it asks again.
            (vec![1.0, 6.0], vec![]),
            (vec![1.0, 6.0, 7.0], vec![7.0]),
            // Done; the next one is a new one.
            (vec![1.0, 2.0, 3.0], vec![2.0]),
        ] {
            let (was, places) = pressed_at(&times);
            assert_eq!(was, did, "{times:?}");
            assert!(places.windows(2).all(|p| p[0] == p[1]), "it stays where it is");
        }
    }
}
