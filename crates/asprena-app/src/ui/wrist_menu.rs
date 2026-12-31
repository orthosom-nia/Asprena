//! Wrist menu: a slim bar (time, date, show/hide everything, extras, settings). Extras (now
//! playing, performance, notifications) open above the bar inside the same overlay. While
//! everything is shown, a row of overlay tools (keyboard, recenter, add a panel) sits on top;
//! with the extras open it moves up above them.
//!
//! The tall styles have a card with a bigger clock and every button in place of the bar and
//! the tools row; the extras open above it as well.
use asprena_core::config::WristMenuStyle;
use asprena_core::notifications::NotificationKind;
use asprena_core::theme::Theme;
use asprena_gui::{
    button, cut_label, label, label_as, xy, Align, Corners, Frame, Gui, Layer, Padding, Part, React, Rect, Scroll, Shape as Paint, Stroke, Style, Xy,
};

use super::icons::Icon;
use super::parts::{self, icon_button};
use super::wallpaper::{self, Shown};
use crate::state::{AppState, SourceKind, SurfaceId, UiAction, WristMenuExtra};

/// Width of the bar in UI points: this is as wide as the settings say.
const BAR_WIDTH_PT: f32 = 400.0;
/// Height of the extras card above the bar.
const EXTRA_PT: f32 = 190.0;
/// Height of the overlay tools row.
const TOOLS_PT: f32 = 58.0;
const GAP_PT: f32 = 6.0;

/// The size of a style, in UI points.
#[derive(Clone, Copy)]
pub struct Shape {
    /// Of the whole overlay.
    pub size: (f32, f32),
    /// Height of the part that is always there, at the bottom.
    pub card: f32,
    /// Buttons side by side on it (0: the slim bar).
    columns: usize,
}

impl Shape {
    pub const fn of(style: WristMenuStyle) -> Self {
        match style {
            WristMenuStyle::Bar => Self { size: (BAR_WIDTH_PT, 344.0), card: 84.0, columns: 0 },
            WristMenuStyle::Tall => Self { size: (BAR_WIDTH_PT, 368.0), card: 170.0, columns: 6 },
            WristMenuStyle::TallNarrow => Self { size: (232.0, 434.0), card: 236.0, columns: 3 },
        }
    }

    /// How long `pt` is in VR.
    pub fn metres(&self, bar_width_m: f32, pt: f32) -> f32 {
        bar_width_m * pt / BAR_WIDTH_PT
    }
}

const LIST: Scroll = Scroll::vertical().shrink([false, false]);

pub fn wrist_menu(g: &mut Gui, state: &mut AppState, _: SurfaceId) {
    let theme = state.theme;
    let wp = wallpaper::shown(g, state);
    let screen = g.screen;
    let area = |top: f32, bottom: f32| Rect::corners(xy(screen.left + 2.0, top), xy(screen.right - 2.0, bottom));

    let shape = Shape::of(state.cfg.wrist_menu.style);
    let bar = area(screen.bottom - shape.card + 2.0, screen.bottom - 2.0);
    let p = &mut g.part("bar", Layer::MAIN, screen);
    card(p, bar, &theme, wp.as_ref());
    if state.wrist_menu_edit {
        // "Move the wrist menu" is on: grab it with the other hand.
        p.paint(Paint::rect_stroke(bar.grow(1.0), Corners::all(19.0), Stroke::new(3.0, parts::accent(&theme, 1.0))));
    }
    match shape.columns {
        0 => {
            p.row_at(bar.inset_xy(xy(16.0, 8.0)), |p| bar_row(p, state, &theme));
        }
        n => {
            p.at(bar.inset_xy(xy(12.0, 10.0)), |p| tall_card(p, state, &theme, n));
        }
    }

    let mut top = bar.top - GAP_PT;
    // Also settled in App::tick before the load poller reads it;
    // here again so the drawn page is never a stale one.
    state.normalize_wrist_extra();
    if let Some(extra) = state.wrist_menu_extra {
        let area = area(top - EXTRA_PT, top);
        top = area.top - GAP_PT;
        let p = &mut g.part("extra", Layer::MAIN, screen);
        card(p, area, &theme, wp.as_ref());
        p.clip_to(area.inset(4.0));
        p.at(area.inset(10.0), |p| match extra {
            WristMenuExtra::AddPanel => add_panel(p, state, &theme),
            _ => extras(p, state, &theme, extra),
        });
    }

    if state.deck_visible && shape.columns == 0 {
        let area = area(top - TOOLS_PT, top);
        let p = &mut g.part("tools", Layer::MAIN, screen);
        card(p, area, &theme, wp.as_ref());
        p.row_at(area.inset_xy(xy(14.0, 6.0)), |p| tools(p, state, &theme));
    }
}

/// A button of the wrist menu.
#[derive(Clone, Copy)]
pub enum Named {
    Deck,
    Keyboard,
}

/// The wrist menu as it looks now, in the middle of `room` and only to look at, with `lit` ringed.
pub fn picture(p: &mut Part, state: &mut AppState, room: Rect, lit: Option<Named>) {
    let theme = &state.theme.clone();
    let shape = Shape::of(state.cfg.wrist_menu.style);
    let shown = state.deck_visible;
    // The button is only there while the panels are shown.
    state.deck_visible |= matches!(lit, Some(Named::Keyboard));
    let tools_h = if state.deck_visible && shape.columns == 0 { TOOLS_PT + GAP_PT } else { 0.0 };
    let all = Rect::centred(room.middle(), xy(shape.size.0, shape.card + tools_h));
    let bar = Rect::corners(xy(all.left, all.bottom - shape.card), all.right_bottom());
    card(p, bar, theme, None);
    let (deck, mut keyboard) = match shape.columns {
        0 => (p.row_at(bar.inset_xy(xy(16.0, 8.0)), |p| bar_row(p, state, theme)), None),
        n => {
            let [deck, keyboard] = p.at(bar.inset_xy(xy(12.0, 10.0)), |p| tall_card(p, state, theme, n));
            (deck, Some(keyboard))
        }
    };
    if tools_h > 0.0 {
        let area = Rect::new(all.left_top(), xy(all.width(), TOOLS_PT));
        card(p, area, theme, None);
        keyboard = Some(p.row_at(area.inset_xy(xy(14.0, 6.0)), |p| tools(p, state, theme)));
    }
    state.deck_visible = shown;
    let ring = match lit {
        Some(Named::Deck) => Some(deck),
        Some(Named::Keyboard) => keyboard,
        None => None,
    };
    if let Some(r) = ring {
        p.paint(Paint::rect_stroke(r.grow(1.0), Corners::all(14.0), Stroke::new(3.0, parts::accent(theme, 1.0))));
    }
    // In front of its buttons.
    p.react(room, React::Click);
}

fn card(p: &mut Part, r: Rect, theme: &Theme, wp: Option<&Shown>) {
    let (fill, round) = (parts::elevated(theme, 0.96), Corners::all(18.0));
    p.paint(Paint::rect_filled(r, round, fill));
    if let Some(w) = wp {
        w.paint(p, r, round, fill);
    }
    p.paint(Paint::rect_stroke(r, round, Stroke::new(1.5, parts::accent(theme, 0.70))));
}

/// Returns where the eye is.
fn bar_row(p: &mut Part, state: &mut AppState, theme: &Theme) -> Rect {
    p.right();
    p.gaps.gap.x = 10.0;
    if icon_button(p, theme, Icon::Settings, 44.0, state.t("wrist_menu.open_settings"), state.settings_open).clicked {
        state.push_action(UiAction::ToggleSettings);
    }
    let open = state.wrist_menu_extra.is_some();
    if icon_button(p, theme, Icon::Grid, 44.0, state.t("wrist_menu.extras"), open).clicked {
        toggle_extras(state);
    }
    let visible = state.deck_visible;
    let eye = if visible { Icon::Eye } else { Icon::EyeOff };
    let deck = icon_button(p, theme, eye, 44.0, state.t("wrist_menu.toggle_deck"), visible);
    if deck.clicked {
        state.push_action(UiAction::ToggleDeck);
    }
    p.left();
    p.stack(|p| {
        p.gaps.gap.y = 0.0;
        let lines: Vec<_> = [date(state), battery(state)].into_iter().flatten().collect();
        label(p, Style::size(if lines.len() > 1 { 28.0 } else { 30.0 }).color(parts::text(theme, 1.0)).of(&time(state)));
        for line in &lines {
            label(p, Style::size(13.0).color(parts::dim(theme, 0.95)).of(line));
        }
    });
    deck.rect
}

fn time(state: &AppState) -> String {
    let cfg = &state.cfg.wrist_menu;
    state.now.format(match (cfg.clock_24h, cfg.show_seconds) {
        (true, true) => "%H:%M:%S",
        (true, false) => "%H:%M",
        (false, true) => "%I:%M:%S %p",
        (false, false) => "%I:%M %p",
    })
}

fn date(state: &AppState) -> Option<String> {
    state.cfg.wrist_menu.show_date.then(|| state.now.format("%m/%d (%a)"))
}

fn battery(state: &AppState) -> Option<String> {
    let b = &state.battery;
    let known = [("HMD", b.hmd), ("L", b.left), ("R", b.right)].into_iter().filter_map(|(name, v)| Some(format!("{name} {:.0}%", v? * 100.0)));
    let all = known.collect::<Vec<_>>().join("  ");
    (state.cfg.wrist_menu.show_battery && !all.is_empty()).then_some(all)
}

/// The card of the tall styles: the clock, and below it every button with its name.
/// Returns where the eye and the keyboard are.
fn tall_card(p: &mut Part, state: &mut AppState, theme: &Theme, columns: usize) -> [Rect; 2] {
    let area = p.room();
    let narrow = columns < 6;
    let (bright, dim) = (parts::text(theme, 1.0), parts::dim(theme, 0.95));
    let clock_h = if narrow { 74.0 } else { 66.0 };
    let clock = Rect::corners(area.left_top(), xy(area.right, area.top + clock_h));
    let (date, battery) = (date(state), battery(state));
    if narrow {
        let size = if state.cfg.wrist_menu.clock_24h { 40.0 } else { 31.0 };
        p.text_at(xy(clock.middle().x, clock.top + 21.0), (Align::Center, Align::Center), Style::size(size).color(bright).of(&time(state)));
        for (line, y) in [date, battery].iter().flatten().zip([50.0, 66.0]) {
            p.text_at(xy(clock.middle().x, clock.top + y), (Align::Center, Align::Center), Style::size(13.0).color(dim).of(line));
        }
    } else {
        p.text_at(xy(clock.left + 6.0, clock.middle().y), (Align::Min, Align::Center), Style::size(46.0).color(bright).of(&time(state)));
        let lines: Vec<_> = [date, battery].into_iter().flatten().collect();
        for (i, line) in lines.iter().enumerate() {
            let y = clock.middle().y + (i as f32 - (lines.len() - 1) as f32 / 2.0) * 22.0;
            p.text_at(xy(clock.right - 6.0, y), (Align::Max, Align::Center), Style::size(15.0).color(dim).of(line));
        }
    }
    let y = clock.bottom + 3.0;
    p.paint(Paint::segment(xy(area.left + 4.0, y), xy(area.right - 4.0, y), Stroke::new(1.0, parts::border(theme, 0.8))));

    let extra = state.wrist_menu_extra;
    let adding = extra == Some(WristMenuExtra::AddPanel);
    let buttons = [
        (if state.deck_visible { Icon::Eye } else { Icon::EyeOff }, "wrist_menu.short_deck", "wrist_menu.toggle_deck", state.deck_visible),
        (Icon::Keyboard, "wrist_menu.open_keyboard", "", state.keyboard_open),
        (Icon::Recenter, "wrist_menu.recenter", "", false),
        (Icon::Plus, "wrist_menu.short_add", "wrist_menu.add_panel", adding),
        (Icon::Grid, "wrist_menu.short_extras", "wrist_menu.extras", extra.is_some() && !adding),
        (Icon::Settings, "wrist_menu.open_settings", "", state.settings_open),
    ];
    let top = clock.bottom + 8.0;
    let mut places = [Rect::NONE; 2];
    let cell = xy(area.width() / columns as f32, (area.bottom - top) / buttons.len().div_ceil(columns) as f32);
    for (i, (icon, name, hint, on)) in buttons.into_iter().enumerate() {
        let min = xy(area.left + cell.x * (i % columns) as f32, top + cell.y * (i / columns) as f32);
        let r = Rect::new(min, cell);
        let place = Rect::new(xy(r.middle().x - 23.0, r.top), Xy::both(46.0));
        if let Some(kept) = places.get_mut(i) {
            *kept = place;
        }
        let hint = if hint.is_empty() { "" } else { state.t(hint) };
        let icon = p.at(place, |p| icon_button(p, theme, icon, 46.0, hint, on));
        let name_at = Rect::corners(xy(r.left, place.bottom), r.right_bottom());
        let below = p.react_as(p.name(("name", i)), name_at, React::Click);
        p.text_at(xy(r.middle().x, place.bottom + 9.0), (Align::Center, Align::Center), Style::size(12.0).color(dim).of(state.t(name)));
        if icon.clicked || below.clicked {
            match i {
                0 => state.push_action(UiAction::ToggleDeck),
                1 => state.push_action(UiAction::ToggleKeyboard),
                2 => state.push_action(UiAction::Recenter),
                3 => toggle_add_panel(state),
                4 if adding => state.wrist_menu_extra = Some(first_extra(state)),
                4 => toggle_extras(state),
                _ => state.push_action(UiAction::ToggleSettings),
            }
        }
    }
    places
}

fn first_extra(state: &AppState) -> WristMenuExtra {
    if state.media_visible() { WristMenuExtra::Media } else { WristMenuExtra::Performance }
}

fn toggle_extras(state: &mut AppState) {
    state.wrist_menu_extra = if state.wrist_menu_extra.is_some() { None } else { Some(first_extra(state)) };
}

fn toggle_add_panel(state: &mut AppState) {
    if state.wrist_menu_extra == Some(WristMenuExtra::AddPanel) {
        state.wrist_menu_extra = None;
    } else {
        state.wrist_menu_extra = Some(WristMenuExtra::AddPanel);
        state.push_action(UiAction::RefreshSources);
    }
}

fn extras(p: &mut Part, state: &mut AppState, theme: &Theme, extra: WristMenuExtra) {
    const TABS: [(WristMenuExtra, Icon, &str); 3] = [
        (WristMenuExtra::Media, Icon::Play, "wrist_menu.extra_media"),
        (WristMenuExtra::Performance, Icon::Gpu, "wrist_menu.extra_perf"),
        (WristMenuExtra::Notifications, Icon::Bell, "wrist_menu.extra_notifications"),
    ];
    p.row(|p| {
        for (tab, icon, key) in TABS {
            if tab == WristMenuExtra::Notifications && !state.cfg.wrist_menu.show_notifications {
                continue;
            }
            if tab == WristMenuExtra::Media && !state.media_visible() {
                continue;
            }
            if icon_button(p, theme, icon, 34.0, state.t(key), extra == tab).clicked {
                state.wrist_menu_extra = Some(tab);
            }
        }
        p.right();
        let title = TABS.iter().find(|t| t.0 == extra).map_or("", |t| state.t(t.2));
        cut_label(p, Style::size(13.0).color(parts::dim(theme, 0.95)).of(title));
    });
    p.space(6.0);
    match extra {
        WristMenuExtra::Media => media(p, state, theme),
        WristMenuExtra::Performance => perf(p, state, theme),
        WristMenuExtra::Notifications => notifications(p, state, theme),
        WristMenuExtra::AddPanel => {}
    }
}

/// Displays and windows not shown yet; tapping one adds it as a panel.
fn add_panel(p: &mut Part, state: &mut AppState, theme: &Theme) {
    p.row(|p| {
        label(p, Style::size(15.0).color(parts::text(theme, 0.98)).of(state.t("wrist_menu.add_panel")));
        p.right();
        if icon_button(p, theme, Icon::Refresh, 30.0, "", false).clicked {
            state.push_action(UiAction::RefreshSources);
        }
    });
    p.space(4.0);
    let candidates: Vec<_> = state.sources.iter().filter(|s| !s.is_added(&state.cfg.panels)).collect();
    if candidates.is_empty() {
        label(p, Style::size(13.0).color(parts::dim(theme, 0.9)).of(state.t("wrist_menu.add_panel_none")));
        return;
    }
    let row = Frame { padding: Padding::each(8.0, 5.0), rounding: 8.0, fill: parts::bg(theme, 0.4), ..Frame::default() };
    let mut add = None;
    p.scroll(LIST, "sources", |p| {
        for s in &candidates {
            p.boxed(&row, |p| {
                p.row(|p| {
                    let icon = if s.kind == SourceKind::Monitor { Icon::Monitor } else { Icon::Window };
                    parts::label_icon(p, icon, 18.0, parts::accent(theme, 0.8));
                    cut_label(p, Style::size(13.0).color(parts::text(theme, 0.95)).of(&s.title));
                });
            });
            let r = p.react(p.last(), React::Click);
            if r.pointed {
                p.paint(Paint::rect_stroke(r.rect, Corners::all(8.0), Stroke::new(1.5, parts::accent(theme, 0.7))));
            }
            if r.clicked {
                add = Some(s.capture_source());
            }
            p.space(3.0);
        }
    });
    if let Some(source) = add {
        state.push_action(UiAction::AddPanel(source));
        state.wrist_menu_extra = None;
    }
}

/// How the VR game runs (SteamVR's figures, not Asprena's own): its frame rate over the
/// headset's, its GPU time over the time a frame may take, video
/// memory, and how busy the GPU and CPU are.
fn perf(p: &mut Part, state: &AppState, theme: &Theme) {
    use asprena_core::stats::{fps_label, gpu_ms_label, percent_label, vram_label};
    let s = &state.perf;
    let g = &s.game;
    let text = parts::text(theme, 0.95);
    let stats = [
        (state.t("wrist_menu.perf_fps"), fps_label(g), parts::accent(theme, 1.0)),
        (state.t("wrist_menu.perf_gpu_ms"), gpu_ms_label(g), parts::success(theme, 1.0)),
        (state.t("wrist_menu.perf_vram"), vram_label(s.vram), text),
        ("GPU", percent_label(s.gpu_percent), parts::success(theme, 1.0)),
        ("CPU", percent_label(s.cpu_percent), parts::warning(theme, 1.0)),
    ];
    let narrow = p.width() < 300.0;
    // The narrow style has room for 2 columns, so 3 rows: smaller text and gaps keep the
    // third row inside the card ("10.2/11.1" and "リプロジェクション" fit half its width).
    let (columns, size, caption) = if narrow { (2, 16.0, 10.0) } else { (3, 22.0, 12.0) };
    let gaps = p.gaps;
    if narrow {
        p.gaps.gap.y = 2.0;
    }
    for row in stats.chunks(columns) {
        p.columns(columns, |p, i| {
            let Some((name, value, color)) = row.get(i) else {
                return;
            };
            cut_label(p, Style::size(size).color(*color).of(value));
            cut_label(p, Style::size(caption).color(parts::dim(theme, 0.95)).of(name));
        });
    }
    p.gaps = gaps;
}

/// Overlay tools, one row: keyboard and recenter (icon + label, both clickable), and at the
/// right end "+" to add a panel.
/// Returns where the keyboard is.
fn tools(p: &mut Part, state: &mut AppState, theme: &Theme) -> Rect {
    let mut keyboard = Rect::NONE;
    p.gaps.gap.x = 8.0;
    for (icon, key, action, active) in [
        (Icon::Keyboard, "wrist_menu.open_keyboard", UiAction::ToggleKeyboard, state.keyboard_open),
        (Icon::Recenter, "wrist_menu.recenter", UiAction::Recenter, false),
    ] {
        let sign = icon;
        let icon = icon_button(p, theme, icon, 40.0, "", active);
        if matches!(sign, Icon::Keyboard) {
            keyboard = icon.rect;
        }
        let name = label_as(p, React::Click, Style::size(14.0).of(state.t(key)));
        if icon.clicked || name.clicked {
            state.push_action(action);
        }
        p.space(10.0);
    }
    p.right();
    let open = state.wrist_menu_extra == Some(WristMenuExtra::AddPanel);
    if icon_button(p, theme, Icon::Plus, 40.0, state.t("wrist_menu.add_panel"), open).clicked {
        toggle_add_panel(state);
    }
    keyboard
}

fn notifications(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let most = state.cfg.wrist_menu.max_notifications.min(8);
    let list: Vec<_> = state.journal.history().iter().rev().take(most).cloned().collect();
    if list.is_empty() {
        label(p, Style::size(13.0).color(parts::dim(theme, 0.9)).of(state.t("wrist_menu.no_notifications")));
        return;
    }
    if button(p, Style::size(13.0).of(state.t("notifications.clear_all"))).clicked {
        state.push_action(UiAction::ClearNotifications);
    }
    p.scroll(LIST, "notifications", |p| {
        for n in list {
            p.row(|p| {
                let color = match n.kind {
                    NotificationKind::Success => parts::success(theme, 1.0),
                    NotificationKind::Warning => parts::warning(theme, 1.0),
                    NotificationKind::Error => parts::danger(theme, 1.0),
                    NotificationKind::Media => parts::MEDIA,
                    _ => parts::accent(theme, 1.0),
                };
                p.right();
                if icon_button(p, theme, Icon::Close, 22.0, "", false).clicked {
                    state.push_action(UiAction::DismissToast(n.id));
                }
                p.left();
                let dot = p.put(Xy::both(8.0));
                p.paint(Paint::circle_filled(dot.middle(), 3.0, color));
                let title = format!("{}  {}", n.timestamp.format("%H:%M"), n.title);
                label(p, Style::size(13.0).color(parts::text(theme, 0.95)).of(&title));
            });
            if !n.body.is_empty() {
                label(p, Style::size(12.0).color(parts::dim(theme, 0.95)).of(&truncate(&n.body, 60)));
            }
            p.space(4.0);
        }
    });
}

fn media(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let m = &state.media;
    let title = if m.title.is_empty() { state.t("wrist_menu.media_none") } else { &m.title };
    let artist = if m.artist.is_empty() { &m.app } else { &m.artist };
    if p.width() < 300.0 {
        cut_label(p, Style::size(16.0).color(parts::text(theme, 0.98)).of(title));
        cut_label(p, Style::size(13.0).color(parts::dim(theme, 0.95)).of(artist));
    } else {
        label(p, Style::size(16.0).color(parts::text(theme, 0.98)).of(&truncate(title, 34)));
        label(p, Style::size(13.0).color(parts::dim(theme, 0.95)).of(&truncate(artist, 40)));
    }
    if m.duration_sec > 0.0 {
        p.space(6.0);
        let bar = p.put(xy(p.width(), 4.0));
        let done = Rect::new(bar.left_top(), xy(bar.width() * m.progress(), 4.0));
        p.paint(Paint::rect_filled(bar, Corners::all(2.0), parts::bg(theme, 0.6)));
        p.paint(Paint::rect_filled(done, Corners::all(2.0), parts::accent(theme, 0.8)));
    }
    p.space(8.0);
    let play = if m.playing { Icon::Pause } else { Icon::Play };
    // They keep a press when the bar above comes or goes.
    let keys = p.name("keys");
    let row = |p: &mut Part| {
        p.gaps.gap.x = 14.0;
        for (icon, size, action) in [
            (Icon::Prev, 40.0, UiAction::SetMediaPrevious),
            (play, 44.0, UiAction::SetMediaPlayPause),
            (Icon::Next, 40.0, UiAction::SetMediaNext),
        ] {
            if icon_button(p, theme, icon, size, "", false).clicked {
                state.push_action(action);
            }
        }
    };
    p.named(keys, |p| p.row(row));
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SourceInfo;
    use crate::ui::clicks;

    fn state(deck: bool, extra: Option<WristMenuExtra>) -> AppState {
        let mut s = clicks::state();
        (s.deck_visible, s.wrist_menu_extra) = (deck, extra);
        s.media.title = "A song".into();
        s.media.duration_sec = 100.0;
        for i in 0..6 {
            s.toast(format!("No. {i}"), if i % 2 == 0 { "body" } else { "" }, NotificationKind::Info);
            s.sources.push(SourceInfo {
                kind: SourceKind::Window,
                title: format!("Window {i}"),
                detail: String::new(),
                width: 100,
                height: 100,
                primary: false,
                hwnd: 1000 + i,
                monitor_index: 0,
                monitor_device: String::new(),
                process: String::new(),
            });
        }
        s
    }

    #[test]
    fn its_buttons_work() {
        use WristMenuExtra as E;
        for style in [WristMenuStyle::Bar, WristMenuStyle::Tall, WristMenuStyle::TallNarrow] {
            let (w, h) = Shape::of(style).size;
            let size = (w as u32 * 2, h as u32 * 2);
            let mut clicks = 0;
            for (deck, extra) in [(false, None), (true, Some(E::Media)), (true, Some(E::Performance)), (false, Some(E::Notifications)), (true, Some(E::AddPanel))] {
                let places = (0..h as u32 / 12 + 1).flat_map(|y| (0..w as u32 / 10).map(move |x| xy(x as f32 * 10.0 + 5.3, y as f32 * 12.0 + 3.3)));
                let done = |s: &mut AppState| {
                    let now = std::mem::replace(&mut s.wrist_menu_extra, extra);
                    !std::mem::take(&mut s.actions).is_empty() || now != extra
                };
                let mut s = state(deck, extra);
                s.cfg.wrist_menu.style = style;
                clicks += clicks::count((SurfaceId::WristMenu, wrist_menu), size, 2.0, s, places, done);
            }
            assert!(clicks > 500, "{style:?} {clicks}");
        }
    }
}
