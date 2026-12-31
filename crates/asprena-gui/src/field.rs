//! A field for one row of text. Places in the text are counted in letters (`char`s).

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use crate::answer::{Edited, React};
use crate::controls::{Laid, Style};
use crate::draw::{Corners, Shape, Stroke};
use crate::geom::{xy, Rect, Xy};
use crate::gui::Id;
use crate::hash::Quick;
use crate::input::{Event, Key, Modifiers};
use crate::layout::Align;
use crate::part::{filled, Part};

const PADDING: f32 = 8.0;
const CURSOR: f32 = 2.0;
const NARROWEST: f32 = 40.0;
const MOST_STEPS: usize = 50;
/// And at most this much remembered text in total (both directions):
/// 50 snapshots of a long paste would otherwise hold megabytes per field.
const MOST_HISTORY_BYTES: usize = 256 * 1024;

/// `field(p, &mut text, Field::USUAL)`, or with more: `Field { width: 360.0, ..Field::USUAL }`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    /// To be asked for its focus, or to keep it when things are added before it.
    pub name: Option<Id>,
    pub mono: bool,
    /// At most the space there is.
    pub width: f32,
    /// This, instead; no wider than the space there is either.
    pub size: Option<Xy>,
    /// Of a text that has space.
    pub align: Align,
}

impl Field {
    pub const USUAL: Self = Self { name: None, mono: false, width: 280.0, size: None, align: Align::Min };
}

// ---- What is remembered

/// The kind of a change: some of one kind in a row are undone together.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Typing,
    Deleting,
    /// Always by itself.
    Single,
}

#[derive(Clone, Debug)]
struct Step {
    text: String,
    cursor: usize,
    other: usize,
}

#[derive(Clone, Debug, Default)]
struct History {
    // (trimmed by `trim` after every push)
    back: Vec<Step>,
    forth: Vec<Step>,
    /// The last change, and where it left the cursor, while it may go on.
    going: Option<(Change, usize)>,
    /// Sums up the text it belongs to.
    of: u64,
}

impl History {
    /// Drops the oldest steps until both caps hold. One step is always
    /// kept, however large, so a huge paste can still be undone.
    fn trim(&mut self) {
        while self.back.len() > MOST_STEPS {
            self.back.remove(0);
        }
        let bytes = |h: &History| h.back.iter().chain(&h.forth).map(|s| s.text.len()).sum::<usize>();
        while bytes(self) > MOST_HISTORY_BYTES {
            if self.back.len() > 1 {
                self.back.remove(0);
            } else if !self.forth.is_empty() {
                self.forth.remove(0);
            } else {
                break;
            }
        }
    }
}

/// A field that was there.
#[derive(Clone, Debug)]
pub(crate) struct Typing {
    cursor: usize,
    /// The other end of what is selected.
    other: usize,
    /// Of the text from the left of the field.
    offset: f32,
    /// Only once it was typed into.
    history: Option<Box<History>>,
    /// Until it was typed into or pressed the cursor is at the end, wherever that is.
    used: bool,
}

impl Typing {
    /// All of `text` is selected.
    pub fn all_of(text: &str) -> Self {
        Self { other: 0, used: true, ..Self::after(text) }
    }
    fn after(text: &str) -> Self {
        let end = text.chars().count();
        Self { cursor: end, other: end, offset: PADDING, history: None, used: false }
    }
    fn selected(&self) -> Range<usize> {
        self.cursor.min(self.other)..self.cursor.max(self.other)
    }
}

fn sum_of(text: &str) -> u64 {
    let mut h = Quick::default();
    text.hash(&mut h);
    h.finish()
}

// ---- Letters

#[derive(Clone, Copy, PartialEq)]
enum Letter {
    Space,
    Hiragana,
    Katakana,
    Kanji,
    Word,
    Sign,
}

fn kind(c: char) -> Letter {
    match c {
        _ if c.is_whitespace() => Letter::Space,
        '\u{3041}'..='\u{309f}' => Letter::Hiragana,
        '\u{30a1}'..='\u{30fa}' | '\u{30fc}'..='\u{30ff}' | '\u{ff66}'..='\u{ff9f}' => Letter::Katakana,
        '々' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => Letter::Kanji,
        _ if c == '_' || c.is_alphanumeric() => Letter::Word,
        _ => Letter::Sign,
    }
}

/// Over letters of one kind, then over spaces.
fn word_after(l: &[char], from: usize) -> usize {
    let first = l.get(from).map(|c| kind(*c));
    let end = from + l[from..].iter().take_while(|c| Some(kind(**c)) == first).count();
    end + l[end..].iter().take_while(|c| kind(**c) == Letter::Space).count()
}
/// Back over spaces, then over letters of one kind.
fn word_before(l: &[char], from: usize) -> usize {
    let end = from - l[..from].iter().rev().take_while(|c| kind(**c) == Letter::Space).count();
    let last = l[..end].last().map(|c| kind(*c));
    end - l[..end].iter().rev().take_while(|c| Some(kind(**c)) == last).count()
}
/// The word the letter `at` is in.
fn word_at(l: &[char], at: usize) -> Range<usize> {
    let Some(at) = l.len().checked_sub(1).map(|last| at.min(last)) else { return 0..0 };
    let same = |c: &&char| kind(**c) == kind(l[at]);
    at - l[..at].iter().rev().take_while(same).count()..at + l[at..].iter().take_while(same).count()
}

// ---- Keys

/// The text while this frame's keys change it.
struct Edit<'a> {
    letters: Vec<char>,
    m: &'a mut Typing,
    h: Box<History>,
    changed: bool,
    copied: Option<String>,
}

impl Edit<'_> {
    fn step(&self) -> Step {
        Step { text: self.letters.iter().collect(), cursor: self.m.cursor, other: self.m.other }
    }
    fn change(&mut self, what: Change, range: Range<usize>, with: &[char]) {
        if range.is_empty() && with.is_empty() {
            return;
        }
        let blank = |c: Option<&char>| c.is_some_and(|c| kind(*c) == Letter::Space);
        let new_word = what == Change::Typing && !blank(with.first()) && blank(self.letters[..range.start].last());
        let goes_on = what != Change::Single && self.h.going == Some((what, self.m.cursor)) && self.m.selected().is_empty() && !new_word;
        if !goes_on {
            let step = self.step();
            self.h.back.push(step);
        }
        self.h.forth.clear();
        self.h.trim();
        let cursor = range.start + with.len();
        self.letters.splice(range, with.iter().copied());
        (self.m.cursor, self.m.other, self.changed) = (cursor, cursor, true);
        self.h.going = Some((what, cursor));
    }
    fn replace(&mut self, what: Change, with: &[char]) {
        self.change(what, self.m.selected(), with);
    }
    /// Deletes what is selected, else up to `to`.
    fn delete(&mut self, to: usize, word: bool) {
        let (selected, cursor) = (self.m.selected(), self.m.cursor);
        if !selected.is_empty() {
            self.change(Change::Single, selected, &[]);
        } else {
            self.change(if word { Change::Single } else { Change::Deleting }, cursor.min(to)..cursor.max(to), &[]);
        }
    }
    /// Undoes, or does again.
    fn travel(&mut self, back: bool) {
        let now = self.step();
        let (from, to) = if back { (&mut self.h.back, &mut self.h.forth) } else { (&mut self.h.forth, &mut self.h.back) };
        let Some(step) = from.pop() else { return };
        to.push(now);
        self.h.trim();
        self.letters = step.text.chars().collect();
        (self.m.cursor, self.m.other, self.changed, self.h.going) = (step.cursor, step.other, true, None);
    }
    fn go(&mut self, to: usize, keep: bool) {
        self.m.cursor = to;
        if !keep {
            self.m.other = to;
        }
        self.h.going = None;
    }

    /// False: that ended it.
    fn take(&mut self, e: &Event) -> bool {
        match e {
            // Letter by letter: undone word by word, however they came.
            Event::Text(text) => text.chars().filter(|c| !c.is_control()).for_each(|c| self.replace(Change::Typing, &[c])),
            Event::Copy | Event::Cut if !self.m.selected().is_empty() => {
                self.copied = Some(self.letters[self.m.selected()].iter().collect());
                if *e == Event::Cut {
                    self.replace(Change::Single, &[]);
                }
            }
            Event::Paste(text) => {
                let row = text.trim_end_matches(['\r', '\n']).replace("\r\n", " ");
                let row: Vec<char> = row.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                if !row.is_empty() {
                    self.replace(Change::Single, &row);
                }
            }
            Event::Key { key: Key::Enter, pressed: true, .. } => return false,
            Event::Key { key, pressed: true, modifiers } => self.key(*key, *modifiers),
            _ => {}
        }
        true
    }
    // Alt is ignored: Alt+key does whatever the plain key does (the
    // host does not send menu mnemonics through here).
    fn key(&mut self, key: Key, Modifiers { ctrl, shift, .. }: Modifiers) {
        let (l, cursor, end) = (&self.letters, self.m.cursor, self.letters.len());
        let before = if ctrl { word_before(l, cursor) } else { cursor.saturating_sub(1) };
        let after = if ctrl { word_after(l, cursor) } else { (cursor + 1).min(end) };
        let selected = Some(self.m.selected()).filter(|s| !s.is_empty() && !shift && !ctrl);
        match key {
            Key::Left => self.go(selected.map_or(before, |s| s.start), shift),
            Key::Right => self.go(selected.map_or(after, |s| s.end), shift),
            Key::Home => self.go(0, shift),
            Key::End => self.go(end, shift),
            Key::Backspace => self.delete(before, ctrl),
            Key::Delete => self.delete(after, ctrl),
            Key::Letter('A') if ctrl => {
                self.go(end, true);
                self.m.other = 0;
            }
            Key::Letter('Z') if ctrl => self.travel(!shift),
            Key::Letter('Y') if ctrl => self.travel(false),
            _ => {}
        }
    }
}

// ---- The field

/// Control characters are shown as spaces.
fn one_row(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_control) { text.replace(char::is_control, " ").into() } else { text.into() }
}

pub fn field(p: &mut Part, text: &mut String, how: Field) -> Edited {
    // Counted also with a name: what follows keeps its own when a number turns into a field.
    let counted = p.count_name();
    let id = how.name.unwrap_or(counted);
    let words = if how.mono { Style::MONO } else { Style::USUAL };
    let style = p.text_style(words);
    let mut laid = p.lay(words.of(&one_row(text)), f32::INFINITY);
    let room = p.width();
    let asked = how.size.unwrap_or(xy(how.width, p.around(laid.size()).y));
    let width = if p.is_wide() { room } else { asked.x.min(room) }.max(NARROWEST);
    let place = p.take(xy(width, asked.y));
    let r = p.react_as(id, place, React::Both);
    let mut m = p.gui.kept.fields.remove(&id).unwrap_or_else(|| Typing::after(text));
    if !m.used {
        m = Typing { offset: m.offset, ..Typing::after(text) };
    }
    let was = (m.cursor, m.other);

    if let Some((at, hand)) = r.at.zip(r.hand) {
        let pressed = r.pointed && p.gui.has_pressed(hand);
        let clicks = if r.clicked { p.gui.pointer(hand).clicks() } else { 0 };
        if pressed || r.clicked || r.drag.on {
            let (carets, x) = (p.gui.carets(&one_row(text), &style), at.x - place.left - m.offset);
            let gap = carets.windows(2).filter(|c| 0.5 * (c[0] + c[1]) < x).count();
            if pressed {
                (m.cursor, m.other, m.used) = (gap, gap, true);
            } else if r.drag.on {
                m.cursor = gap;
            }
            if clicks > 1 {
                let letters: Vec<char> = text.chars().collect();
                let letter = carets[1..].iter().filter(|end| **end < x).count();
                let all = if clicks == 2 { word_at(&letters, letter) } else { 0..letters.len() };
                (m.other, m.cursor) = (all.start, all.end);
            }
            p.gui.focus(id);
        }
    }

    // `follow`: the keys, not the pointer, put the cursor where it is; or it is seen for the first time.
    let (mut changed, mut follow) = (false, false);
    if p.gui.has_focus(id) {
        let end = text.chars().count();
        (m.cursor, m.other) = (m.cursor.min(end), m.other.min(end));
        let mut h = m.history.take().unwrap_or_default();
        if h.of != sum_of(text) {
            // It was changed from outside.
            *h = History::default();
        }
        let known = m.used.then_some((m.cursor, m.other));
        m.used = true;
        if (m.cursor, m.other) != was {
            h.going = None;
        }
        if !p.gui.events().is_empty() {
            let mut e = Edit { letters: text.chars().collect(), m: &mut m, h, changed: false, copied: None };
            let goes_on = p.gui.events().iter().all(|event| e.take(event));
            changed = e.changed;
            if changed {
                *text = e.letters.iter().collect();
            }
            let copied = e.copied.take();
            h = e.h;
            copied.into_iter().for_each(|text| p.gui.copy(text));
            if !goes_on {
                p.gui.unfocus(id);
            }
        }
        h.of = sum_of(text);
        m.history = Some(h);
        follow = changed || known != Some((m.cursor, m.other));
    }
    if changed {
        laid = p.lay(words.of(&one_row(text)), f32::INFINITY);
    }
    show(p, &mut m, laid, place, how.align, p.gui.has_focus(id).then(|| p.gui.carets(&one_row(text), &style)), follow, p.gui.looks.of(&r).line);
    p.gui.kept.fields.insert(id, m);
    Edited { changed, answer: r }
}

/// `carets`: only with the focus. `follow`: the cursor has to come into sight.
#[allow(clippy::too_many_arguments)]
fn show(p: &mut Part, m: &mut Typing, laid: Laid, place: Rect, align: Align, carets: Option<std::sync::Arc<[f32]>>, follow: bool, line: Stroke) {
    let looks = p.gui.looks;
    let x = |letter: usize| carets.as_ref().map_or(0.0, |c| c[letter.min(c.len() - 1)]);
    let (room, wide, cursor) = (place.width() - 2.0 * PADDING, laid.size().x, x(m.cursor));
    m.offset = PADDING
        + if wide <= room {
            [0.0, 0.5, 1.0][align as usize] * (room - wide)
        } else {
            // Only as far as needed.
            (m.offset - PADDING).max(-cursor).min(room - cursor).clamp(room - wide, 0.0)
        };
    let left = place.left + m.offset;
    let middle = place.middle().y;
    let row = Rect { left, right: left, top: middle - 0.5 * laid.size().y, bottom: middle + 0.5 * laid.size().y };
    let ppp = p.gui.pixels_per_point();
    p.paint(filled(place, looks.round(), looks.sunken, if carets.is_some() { Stroke::new(1.5, looks.accent) } else { line }));
    p.clipped(place.inset_xy(xy(PADDING - 2.0, 0.0)), |p| {
        let selected = m.selected();
        if carets.is_some() && !selected.is_empty() {
            p.paint(Shape::rect_filled(Rect { left: left + x(selected.start), right: left + x(selected.end), ..row }, Corners::SQUARE, looks.chosen));
        }
        p.paint(laid.at(row.left_top()));
        if carets.is_some() {
            let at = ((left + cursor) * ppp).round() / ppp;
            p.paint(Shape::rect_filled(Rect { left: at, right: at + CURSOR, ..row }, Corners::SQUARE, looks.accent));
        }
    });
    if follow && carets.is_some() {
        p.gui.reveal = Some(Rect { left: left + cursor, right: left + cursor, ..row }.grow(8.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_end_where_the_kind_of_letter_changes() {
        let l: Vec<char> = "Asprena の設定、キーボード  a_1".chars().collect();
        let walk = |from: usize, f: fn(&[char], usize) -> usize| {
            std::iter::successors(Some(f(&l, from)), |at| Some(f(&l, *at))).take(6).collect::<Vec<_>>()
        };
        assert_eq!(walk(0, word_after), [8, 9, 11, 12, 19, 22]);
        assert_eq!(walk(22, word_before), [19, 12, 11, 9, 8, 0]);
        assert_eq!([0, 8, 10, 13, 99].map(|i| word_at(&l, i)), [0..7, 8..9, 9..11, 12..17, 19..22]);
        assert_eq!((word_at(&[], 0), word_after(&[], 0), word_before(&[], 0)), (0..0, 0, 0));
    }

    #[test]
    fn history_trim_caps_steps_and_bytes_from_the_oldest() {
        let step = |text: String| Step { text, cursor: 0, other: 0 };
        let mut h = History {
            back: (0..60).map(|i| step(format!("{i}"))).collect(),
            ..History::default()
        };
        h.trim();
        assert_eq!(h.back.len(), MOST_STEPS);
        assert_eq!(h.back[0].text, "10");

        let mut h = History {
            back: (0..4).map(|i| step(format!("{i}{}", "x".repeat(99_999)))).collect(),
            ..History::default()
        };
        h.trim();
        assert_eq!(h.back.len(), 2);
        assert!(h.back[0].text.starts_with('2'));
        assert!(h.back.iter().map(|s| s.text.len()).sum::<usize>() <= MOST_HISTORY_BYTES);

        // One oversized step is still kept, so a huge paste can be undone.
        let mut h = History { back: vec![step("x".repeat(MOST_HISTORY_BYTES + 1))], ..History::default() };
        h.trim();
        assert_eq!(h.back.len(), 1);
    }
}
