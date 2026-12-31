//! "PC" keyboard: a virtual physical keyboard. Each key sends the scan code
//! of the real key, so Windows treats it like a hardware keyboard: the
//! active keyboard layout and IME (Microsoft IME, Caps Lock / 半角全角 to
//! switch input modes, …) work as usual. Only the key labels depend on the
//! layout (JIS / US).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PcLayout {
    /// JIS on Japanese keyboards (GetKeyboardType), otherwise US.
    #[default]
    Auto,
    Jis,
    Us,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcKind {
    Normal,
    Shift,
    Ctrl,
    Alt,
    Win,
    /// Empty slot under a key that spans two rows (the JIS Enter).
    Gap,
}

#[derive(Clone, Debug)]
pub struct PcKey {
    pub label: &'static str,
    /// Label with Shift (empty: same as `label`).
    pub shift_label: &'static str,
    /// Set-1 scan code.
    pub scan: u16,
    /// E0-prefixed (arrows, Win, Delete, …).
    pub extended: bool,
    pub width: f32,
    /// Spans this row and the next (the next row has a `Gap` under it).
    pub tall: bool,
    pub kind: PcKind,
}

const fn k(label: &'static str, shift_label: &'static str, scan: u16) -> PcKey {
    PcKey {
        label,
        shift_label,
        scan,
        extended: false,
        width: 1.0,
        tall: false,
        kind: PcKind::Normal,
    }
}

impl PcKey {
    fn w(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    fn ext(mut self) -> Self {
        self.extended = true;
        self
    }
    fn kind(mut self, kind: PcKind) -> Self {
        self.kind = kind;
        self
    }
    fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    pub fn is_modifier(&self) -> bool {
        !matches!(self.kind, PcKind::Normal | PcKind::Gap)
    }

    fn is_letter(&self) -> bool {
        let mut c = self.label.chars();
        matches!((c.next(), c.next()), (Some(ch), None) if ch.is_ascii_alphabetic())
    }

    /// Text this key types with the given Shift / Caps Lock state (for
    /// Asprena's own text fields); None for function keys.
    pub fn text(&self, shift: bool, caps: bool) -> Option<char> {
        if self.scan == 0x39 {
            return Some(' ');
        }
        let mut chars = self.label.chars();
        let first = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        // The arrow keys' one-character labels are not typed text.
        if matches!(first, '←' | '→' | '↑' | '↓') {
            return None;
        }
        if first.is_ascii_alphabetic() {
            return Some(if shift != caps {
                first.to_ascii_uppercase()
            } else {
                first.to_ascii_lowercase()
            });
        }
        if shift {
            let mut s = self.shift_label.chars();
            match (s.next(), s.next()) {
                (Some(c), None) => Some(c),
                _ if self.shift_label.is_empty() => Some(first),
                _ => None,
            }
        } else {
            Some(first)
        }
    }

    /// Label as typed now: letters follow Shift xor Caps Lock, other keys
    /// show their Shift symbol while Shift is on.
    pub fn display(&self, shift: bool, caps: bool) -> String {
        if self.is_letter() {
            if shift != caps {
                self.label.to_ascii_uppercase()
            } else {
                self.label.to_ascii_lowercase()
            }
        } else if shift && !self.shift_label.is_empty() {
            self.shift_label.to_string()
        } else {
            self.label.to_string()
        }
    }
}

/// How much of a full keyboard to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PcSize {
    /// Main keys with the arrows tucked in (laptop style).
    #[default]
    Compact,
    /// Adds Insert/Home/PgUp/Delete/End/PgDn and separate arrows.
    Standard,
    /// Standard plus the number pad.
    Full,
}

fn gap(w: f32) -> PcKey {
    k("", "", 0).w(w).kind(PcKind::Gap)
}

fn letters(row: &[(&'static str, u16)]) -> Vec<PcKey> {
    row.iter().map(|(l, s)| k(l, "", *s)).collect()
}

fn arrow(label: &'static str, scan: u16) -> PcKey {
    k(label, "", scan).ext()
}

// Every row of the main block is exactly 15 units wide, so keys line up
// column by column (the tall JIS Enter, the arrows under ↑).

fn function_row(compact: bool) -> Vec<PcKey> {
    let fw = if compact { 1.0 } else { 1.125 };
    let mut r = vec![k("Esc", "", 0x01).w(1.5)];
    let f = [
        ("F1", 0x3B),
        ("F2", 0x3C),
        ("F3", 0x3D),
        ("F4", 0x3E),
        ("F5", 0x3F),
        ("F6", 0x40),
        ("F7", 0x41),
        ("F8", 0x42),
        ("F9", 0x43),
        ("F10", 0x44),
        ("F11", 0x57),
        ("F12", 0x58),
    ];
    for (l, s) in f {
        r.push(k(l, "", s).w(fw));
    }
    if compact {
        // No Delete elsewhere on the compact keyboard.
        r.push(k("Del", "", 0x53).ext().w(1.5));
    }
    r
}

fn number_row(jis: bool) -> Vec<PcKey> {
    if jis {
        vec![
            k("半/全", "", 0x29),
            k("1", "!", 0x02),
            k("2", "\"", 0x03),
            k("3", "#", 0x04),
            k("4", "$", 0x05),
            k("5", "%", 0x06),
            k("6", "&", 0x07),
            k("7", "'", 0x08),
            k("8", "(", 0x09),
            k("9", ")", 0x0A),
            k("0", "", 0x0B),
            k("-", "=", 0x0C),
            k("^", "~", 0x0D),
            k("¥", "|", 0x7D),
            k("BS", "", 0x0E),
        ]
    } else {
        vec![
            k("`", "~", 0x29),
            k("1", "!", 0x02),
            k("2", "@", 0x03),
            k("3", "#", 0x04),
            k("4", "$", 0x05),
            k("5", "%", 0x06),
            k("6", "^", 0x07),
            k("7", "&", 0x08),
            k("8", "*", 0x09),
            k("9", "(", 0x0A),
            k("0", ")", 0x0B),
            k("-", "_", 0x0C),
            k("=", "+", 0x0D),
            k("BS", "", 0x0E).w(2.0),
        ]
    }
}

fn qwerty_row(jis: bool) -> Vec<PcKey> {
    let mut r = vec![k("Tab", "", 0x0F).w(if jis { 1.75 } else { 1.5 })];
    r.extend(letters(&[
        ("Q", 0x10),
        ("W", 0x11),
        ("E", 0x12),
        ("R", 0x13),
        ("T", 0x14),
        ("Y", 0x15),
        ("U", 0x16),
        ("I", 0x17),
        ("O", 0x18),
        ("P", 0x19),
    ]));
    if jis {
        r.push(k("@", "`", 0x1A));
        r.push(k("[", "{", 0x1B));
        // One Enter over this row and the next.
        r.push(k("Enter", "", 0x1C).w(1.25).tall());
    } else {
        r.push(k("[", "{", 0x1A));
        r.push(k("]", "}", 0x1B));
        r.push(k("\\", "|", 0x2B).w(1.5));
    }
    r
}

fn home_row(jis: bool) -> Vec<PcKey> {
    let mut r = vec![k("Caps", "", 0x3A).w(1.75)];
    r.extend(letters(&[
        ("A", 0x1E),
        ("S", 0x1F),
        ("D", 0x20),
        ("F", 0x21),
        ("G", 0x22),
        ("H", 0x23),
        ("J", 0x24),
        ("K", 0x25),
        ("L", 0x26),
    ]));
    if jis {
        r.push(k(";", "+", 0x27));
        r.push(k(":", "*", 0x28));
        r.push(k("]", "}", 0x2B));
        r.push(gap(1.25));
    } else {
        r.push(k(";", ":", 0x27));
        r.push(k("'", "\"", 0x28));
        r.push(k("Enter", "", 0x1C).w(2.25));
    }
    r
}

fn shift_row(jis: bool, compact: bool) -> Vec<PcKey> {
    let shift = |w: f32, scan: u16| k("Shift", "", scan).w(w).kind(PcKind::Shift);
    let mut keys = letters(&[
        ("Z", 0x2C),
        ("X", 0x2D),
        ("C", 0x2E),
        ("V", 0x2F),
        ("B", 0x30),
        ("N", 0x31),
        ("M", 0x32),
    ]);
    keys.push(k(",", "<", 0x33));
    keys.push(k(".", ">", 0x34));
    keys.push(k("/", "?", 0x35));
    if jis {
        keys.push(k("\\", "_", 0x73));
    }
    let mut r = Vec::new();
    match (jis, compact) {
        // ↑ sits in the right Shift's place, over ↓ in the row below.
        (true, true) => {
            r.push(shift(2.0, 0x2A));
            r.extend(keys);
            r.push(arrow("↑", 0x48));
            r.push(shift(1.0, 0x36));
        }
        (false, true) => {
            r.push(shift(2.0, 0x2A));
            r.extend(keys);
            r.push(shift(1.0, 0x36));
            r.push(arrow("↑", 0x48));
            r.push(gap(1.0));
        }
        (true, false) => {
            r.push(shift(2.25, 0x2A));
            r.extend(keys);
            r.push(shift(1.75, 0x36));
        }
        (false, false) => {
            r.push(shift(2.25, 0x2A));
            r.extend(keys);
            r.push(shift(2.75, 0x36));
        }
    }
    r
}

fn bottom_row(jis: bool, compact: bool) -> Vec<PcKey> {
    let ctrl = |w: f32| k("Ctrl", "", 0x1D).w(w).kind(PcKind::Ctrl);
    let rctrl = |w: f32| k("Ctrl", "", 0x1D).ext().w(w).kind(PcKind::Ctrl);
    let win = |w: f32| k("Win", "", 0x5B).ext().w(w).kind(PcKind::Win);
    let rwin = |w: f32| k("Win", "", 0x5C).ext().w(w).kind(PcKind::Win);
    let alt = |w: f32| k("Alt", "", 0x38).w(w).kind(PcKind::Alt);
    let ralt = |w: f32| k("Alt", "", 0x38).ext().w(w).kind(PcKind::Alt);
    let space = |w: f32| k("Space", "", 0x39).w(w);
    let mut r = match (jis, compact) {
        (true, true) => vec![
            ctrl(1.25),
            win(1.0),
            alt(1.0),
            k("無変換", "", 0x7B).w(1.25),
            space(4.5),
            k("変換", "", 0x79).w(1.5),
            k("かな", "", 0x70).w(1.5),
        ],
        (false, true) => vec![ctrl(1.25), win(1.25), alt(1.25), space(6.25), ralt(1.0), rctrl(1.0)],
        (true, false) => vec![
            ctrl(1.25),
            win(1.25),
            alt(1.25),
            k("無変換", "", 0x7B).w(1.25),
            space(5.0),
            k("変換", "", 0x79).w(1.25),
            k("かな", "", 0x70).w(1.25),
            ralt(1.25),
            rctrl(1.25),
        ],
        (false, false) => vec![
            ctrl(1.25),
            win(1.25),
            alt(1.25),
            space(7.5),
            ralt(1.25),
            rwin(1.25),
            rctrl(1.25),
        ],
    };
    if compact {
        r.push(arrow("←", 0x4B));
        r.push(arrow("↓", 0x50));
        r.push(arrow("→", 0x4D));
    }
    r
}

/// Insert/Home/… and the arrows, 3 units wide, one entry per row.
fn nav_cluster() -> Vec<Vec<PcKey>> {
    vec![
        vec![k("PrtSc", "", 0x37).ext(), k("ScrLk", "", 0x46), gap(1.0)],
        vec![
            k("Ins", "", 0x52).ext(),
            k("Home", "", 0x47).ext(),
            k("PgUp", "", 0x49).ext(),
        ],
        vec![
            k("Del", "", 0x53).ext(),
            k("End", "", 0x4F).ext(),
            k("PgDn", "", 0x51).ext(),
        ],
        vec![gap(3.0)],
        vec![gap(1.0), arrow("↑", 0x48), gap(1.0)],
        vec![arrow("←", 0x4B), arrow("↓", 0x50), arrow("→", 0x4D)],
    ]
}

/// The number pad, 4 units wide. Its keys send the real keypad scan codes
/// (so Num Lock decides digits or navigation, as on a real keyboard).
fn numpad() -> Vec<Vec<PcKey>> {
    vec![
        vec![gap(4.0)],
        vec![
            k("Num", "", 0x45),
            k("/", "", 0x35).ext(),
            k("*", "", 0x37),
            k("-", "", 0x4A),
        ],
        vec![k("7", "", 0x47), k("8", "", 0x48), k("9", "", 0x49), k("+", "", 0x4E).tall()],
        vec![k("4", "", 0x4B), k("5", "", 0x4C), k("6", "", 0x4D), gap(1.0)],
        vec![
            k("1", "", 0x4F),
            k("2", "", 0x50),
            k("3", "", 0x51),
            k("Enter", "", 0x1C).ext().tall(),
        ],
        vec![k("0", "", 0x52).w(2.0), k(".", "", 0x53), gap(1.0)],
    ]
}

/// Gap between the main block and the clusters on its right.
const CLUSTER_GAP: f32 = 0.5;

fn build(jis: bool, size: PcSize) -> Vec<Vec<PcKey>> {
    let compact = size == PcSize::Compact;
    let mut rows = vec![
        function_row(compact),
        number_row(jis),
        qwerty_row(jis),
        home_row(jis),
        shift_row(jis, compact),
        bottom_row(jis, compact),
    ];
    let mut clusters = Vec::new();
    if !compact {
        clusters.push(nav_cluster());
    }
    if size == PcSize::Full {
        clusters.push(numpad());
    }
    for cluster in clusters {
        for (row, extra) in rows.iter_mut().zip(cluster) {
            row.push(gap(CLUSTER_GAP));
            row.extend(extra);
        }
    }
    rows
}

pub fn rows(layout: PcLayout, japanese_keyboard: bool, size: PcSize) -> Vec<Vec<PcKey>> {
    let jis = match layout {
        PcLayout::Jis => true,
        PcLayout::Us => false,
        PcLayout::Auto => japanese_keyboard,
    };
    build(jis, size)
}

/// Width of the layout in key units (every row has the same width).
pub fn width_units(rows: &[Vec<PcKey>]) -> f32 {
    rows.iter()
        .map(|r| r.iter().map(|k| k.width).sum::<f32>())
        .fold(0.0, f32::max)
}

/// Modifiers held for the next key (one-shot, like XSOverlay).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PcModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
}

impl PcModifiers {
    pub fn toggle(&mut self, kind: PcKind) {
        match kind {
            PcKind::Shift => self.shift = !self.shift,
            PcKind::Ctrl => self.ctrl = !self.ctrl,
            PcKind::Alt => self.alt = !self.alt,
            PcKind::Win => self.win = !self.win,
            PcKind::Normal | PcKind::Gap => {}
        }
    }
    pub fn set(&mut self, kind: PcKind, on: bool) {
        match kind {
            PcKind::Shift => self.shift = on,
            PcKind::Ctrl => self.ctrl = on,
            PcKind::Alt => self.alt = on,
            PcKind::Win => self.win = on,
            PcKind::Normal | PcKind::Gap => {}
        }
    }
    pub fn is(&self, kind: PcKind) -> bool {
        match kind {
            PcKind::Shift => self.shift,
            PcKind::Ctrl => self.ctrl,
            PcKind::Alt => self.alt,
            PcKind::Win => self.win,
            PcKind::Normal | PcKind::Gap => false,
        }
    }
    pub fn any(&self) -> bool {
        self.shift || self.ctrl || self.alt || self.win
    }
    /// These but not the ones in `held`.
    pub fn without(self, held: Self) -> Self {
        Self { shift: self.shift && !held.shift, ctrl: self.ctrl && !held.ctrl, alt: self.alt && !held.alt, win: self.win && !held.win }
    }
    /// Scan codes to hold around a key press (scan, extended).
    pub fn scans(&self) -> Vec<(u16, bool)> {
        let mut v = Vec::new();
        if self.ctrl {
            v.push((0x1D, false));
        }
        if self.shift {
            v.push((0x2A, false));
        }
        if self.alt {
            v.push((0x38, false));
        }
        if self.win {
            v.push((0x5B, true));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_have_unique_positions_and_text() {
        for rows in [build(true, PcSize::Compact), build(false, PcSize::Compact)] {
            assert_eq!(rows.len(), 6);
            let q = rows[2].iter().find(|k| k.label == "Q").unwrap();
            assert_eq!(q.text(false, false), Some('q'));
            assert_eq!(q.text(true, false), Some('Q'));
            assert_eq!(q.text(false, true), Some('Q'));
            assert_eq!(q.text(true, true), Some('q'));
            assert_eq!(q.display(false, false), "q");
            assert_eq!(q.display(false, true), "Q");
            assert_eq!(q.display(true, true), "q");
            assert!(rows[5].iter().any(|k| k.scan == 0x39));
        }
        let jis = build(true, PcSize::Compact);
        let two = jis[1].iter().find(|k| k.label == "2").unwrap();
        assert_eq!(two.text(true, false), Some('"'));
        assert_eq!(two.display(true, true), "\"");
        let us = build(false, PcSize::Compact);
        let two = us[1].iter().find(|k| k.label == "2").unwrap();
        assert_eq!(two.text(true, false), Some('@'));
        let enters: Vec<_> = jis.iter().flatten().filter(|k| k.label == "Enter").collect();
        assert_eq!(enters.len(), 1);
        assert!(enters[0].tall && enters[0].text(false, false).is_none());
    }

    #[test]
    fn arrows_type_nothing_and_the_right_win_is_its_own_key() {
        for jis in [true, false] {
            for size in [PcSize::Compact, PcSize::Standard, PcSize::Full] {
                for key in build(jis, size).iter().flatten() {
                    if ["←", "→", "↑", "↓"].contains(&key.label) {
                        assert_eq!(key.text(false, false), None, "{jis} {size:?} {}", key.label);
                        assert_eq!(key.text(true, true), None);
                    }
                }
            }
        }
        // US Standard/Full have both Win keys: left E0 5B, right E0 5C.
        for size in [PcSize::Standard, PcSize::Full] {
            let wins: Vec<u16> = build(false, size)
                .iter()
                .flatten()
                .filter(|k| k.label == "Win")
                .map(|k| k.scan)
                .collect();
            assert_eq!(wins, [0x5B, 0x5C], "{size:?}");
        }
    }

    /// x range of each key, in units.
    fn spans(row: &[PcKey]) -> Vec<(f32, f32)> {
        let mut x = 0.0;
        row.iter()
            .map(|k| {
                let s = (x, x + k.width);
                x += k.width;
                s
            })
            .collect()
    }

    #[test]
    fn every_size_lines_up() {
        for jis in [true, false] {
            for size in [PcSize::Compact, PcSize::Standard, PcSize::Full] {
                let rows = build(jis, size);
                let w = width_units(&rows);
                let expect = match size {
                    PcSize::Compact => 15.0,
                    PcSize::Standard => 18.5,
                    PcSize::Full => 23.0,
                };
                assert!((w - expect).abs() < 1e-4, "{jis} {size:?} {w}");
                for r in &rows {
                    let rw: f32 = r.iter().map(|k| k.width).sum();
                    assert!((rw - w).abs() < 1e-4, "{jis} {size:?}: row {rw} of {w}");
                }
                // A tall key has an empty slot of its width right below it.
                for ri in 0..rows.len() {
                    for (ci, key) in rows[ri].iter().enumerate() {
                        if !key.tall {
                            continue;
                        }
                        let span = spans(&rows[ri])[ci];
                        let below = spans(&rows[ri + 1]);
                        let hit = rows[ri + 1]
                            .iter()
                            .zip(below)
                            .find(|(_, s)| (s.0 - span.0).abs() < 1e-4)
                            .expect("slot below a tall key");
                        assert_eq!(hit.0.kind, PcKind::Gap);
                        assert!((hit.1 .1 - span.1).abs() < 1e-4);
                    }
                }
                // ↑ is right above ↓.
                let find = |label: &str| {
                    rows.iter().enumerate().find_map(|(ri, r)| {
                        r.iter()
                            .position(|k| k.label == label)
                            .map(|ci| (ri, spans(r)[ci]))
                    })
                };
                let (ur, us) = find("↑").unwrap();
                let (dr, ds) = find("↓").unwrap();
                assert_eq!(ur + 1, dr);
                assert!((us.0 - ds.0).abs() < 1e-4, "{jis} {size:?}");
                let has = |scan: u16, ext: bool| {
                    rows.iter().flatten().any(|k| k.scan == scan && k.extended == ext && k.kind != PcKind::Gap)
                };
                assert_eq!(has(0x47, true), size != PcSize::Compact, "Home");
                assert_eq!(has(0x47, false), size == PcSize::Full, "keypad 7");
                assert!(has(0x53, true), "Delete");
            }
        }
    }

    #[test]
    fn modifiers_are_one_shot_scans() {
        let mut m = PcModifiers::default();
        m.toggle(PcKind::Ctrl);
        m.toggle(PcKind::Shift);
        assert_eq!(m.scans(), vec![(0x1D, false), (0x2A, false)]);
        m.toggle(PcKind::Ctrl);
        assert!(m.shift && !m.ctrl);
    }
}
