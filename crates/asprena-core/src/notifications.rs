use std::collections::VecDeque;
use std::sync::Arc;

use crate::time::LocalTime;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
    Plugin,
    Media,
    System,
}

#[derive(Clone, Debug)]
pub struct NotificationAction {
    pub label: String,
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct Notification {
    pub id: u64,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub kind: NotificationKind,
    pub timestamp: LocalTime,
    pub read: bool,
    pub ttl_sec: f32,
    pub actions: Vec<NotificationAction>,
    /// Optional small RGBA icon (already decoded).
    pub icon: Option<Arc<[u8]>>,
    pub icon_size: (u32, u32),
    /// Colour of the toast's accent stripe (plugins can choose one).
    pub accent: Option<[u8; 3]>,
    /// The sender plays its own sound; skip the default notification sound.
    pub own_sound: bool,
    /// Plugin id that sent it (empty for Asprena / system notifications).
    pub source: String,
}

impl Notification {
    pub fn new(
        app_name: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id: next_id(),
            app_name: app_name.into(),
            title: title.into(),
            body: body.into(),
            kind: NotificationKind::Info,
            timestamp: LocalTime::now(),
            read: false,
            ttl_sec: 0.0,
            actions: Vec::new(),
            icon: None,
            icon_size: (0, 0),
            accent: None,
            own_sound: false,
            source: String::new(),
        }
    }

    pub fn kind(mut self, kind: NotificationKind) -> Self {
        self.kind = kind;
        self
    }
    pub fn ttl(mut self, sec: f32) -> Self {
        self.ttl_sec = sec;
        self
    }
    pub fn action(mut self, label: impl Into<String>, command: impl Into<String>) -> Self {
        self.actions.push(NotificationAction {
            label: label.into(),
            command: command.into(),
        });
        self
    }
    pub fn age_sec_at(&self, now_unix_ms: i64) -> f32 {
        now_unix_ms.saturating_sub(self.timestamp.unix_ms).max(0) as f32 / 1000.0
    }
    pub fn age_sec(&self) -> f32 {
        self.age_sec_at(LocalTime::now_unix_ms())
    }
    pub fn is_expired_at(&self, now_unix_ms: i64, history_sec: f32) -> bool {
        // Same lower bound configure() applies, so the two never disagree.
        // (f32::max also turns a NaN history_sec into the bound.)
        self.age_sec_at(now_unix_ms) > history_sec.max(MIN_HISTORY_SEC)
    }
    pub fn is_expired(&self, history_sec: f32) -> bool {
        self.is_expired_at(LocalTime::now_unix_ms(), history_sec)
    }
}

/// Shortest history window, in seconds (configure() and expiry agree).
pub const MIN_HISTORY_SEC: f32 = 10.0;

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub notification: Notification,
    pub born: std::time::Instant,
    pub duration: f32,
    pub dismissing: bool,
}

impl Toast {
    pub fn progress(&self) -> f32 {
        (self.born.elapsed().as_secs_f32() / self.duration.max(0.1)).clamp(0.0, 1.0)
    }
    pub fn done(&self) -> bool {
        self.dismissing || self.born.elapsed().as_secs_f32() >= self.duration
    }
}

/// The notification history and the toasts on screen.
///
/// The pub fields are the live settings; assign them through
/// [`NotificationJournal::configure`] where possible, since direct
/// assignment bypasses its clamps (readers still guard against NaN).
#[derive(Clone, Debug)]
pub struct NotificationJournal {
    history: VecDeque<Notification>,
    toasts: Vec<Toast>,
    pub max_history: usize,
    pub history_sec: f32,
    pub toast_sec: f32,
    pub enabled: bool,
    pub sound: bool,
    /// Notifications shown since the last [`NotificationJournal::clear`]:
    /// a running total, not a count of what is currently unread. It grows
    /// on every shown push (even one already marked read) and does not
    /// shrink when entries expire or are evicted; callers that want a
    /// badge or a sound watch it change.
    pub unread: usize,
}

/// The default journal is a usable one, exactly like [`NotificationJournal::new`].
impl Default for NotificationJournal {
    fn default() -> Self {
        Self {
            history: VecDeque::new(),
            toasts: Vec::new(),
            max_history: 64,
            history_sec: 1800.0,
            toast_sec: 5.0,
            enabled: true,
            sound: true,
            unread: 0,
        }
    }
}

impl NotificationJournal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configure(
        &mut self,
        enabled: bool,
        toast_sec: f32,
        history_sec: f32,
        max_history: usize,
        sound: bool,
    ) {
        self.apply_config(enabled, toast_sec, history_sec, max_history, sound);
        self.trim();
    }

    pub fn configure_at(
        &mut self,
        enabled: bool,
        toast_sec: f32,
        history_sec: f32,
        max_history: usize,
        sound: bool,
        now_unix_ms: i64,
    ) {
        self.apply_config(enabled, toast_sec, history_sec, max_history, sound);
        self.trim_at(now_unix_ms);
    }

    fn apply_config(
        &mut self,
        enabled: bool,
        toast_sec: f32,
        history_sec: f32,
        max_history: usize,
        sound: bool,
    ) {
        self.enabled = enabled;
        // clamp passes NaN through; fall back to the new() defaults.
        self.toast_sec = if toast_sec.is_nan() {
            5.0
        } else {
            toast_sec.clamp(0.5, 60.0)
        };
        self.history_sec = if history_sec.is_nan() {
            1800.0
        } else {
            history_sec.clamp(MIN_HISTORY_SEC, 86400.0)
        };
        self.max_history = max_history.clamp(1, 512);
        self.sound = sound;
    }

    /// Adds a notification. Returns true when it was shown as a toast;
    /// false when it was dropped (notifications off, non-Error) or only
    /// filed in the history because its timestamp is already past the
    /// history window (no toast, no unread bump for an old replay).
    pub fn push(&mut self, n: Notification) -> bool {
        self.push_inner(n, false)
    }

    fn push_inner(&mut self, mut n: Notification, force: bool) -> bool {
        if !force && !self.enabled && n.kind != NotificationKind::Error {
            return false;
        }
        n.ttl_sec = if n.ttl_sec.is_finite() && n.ttl_sec > 0.0 {
            n.ttl_sec.clamp(0.5, 60.0)
        } else if self.toast_sec.is_finite() && self.toast_sec > 0.0 {
            self.toast_sec.clamp(0.5, 60.0)
        } else {
            5.0
        };
        let duration = n.ttl_sec;
        let expired = n.is_expired(self.history_sec);
        if !expired {
            self.unread += 1;
        }
        let mut hist = n.clone();
        hist.icon = None;
        hist.icon_size = (0, 0);
        self.history.push_back(hist);
        while self.history.len() > self.max_history {
            self.history.pop_front();
        }
        if expired {
            return false;
        }
        self.toasts.push(Toast {
            notification: n,
            born: std::time::Instant::now(),
            duration,
            dismissing: false,
        });
        if self.toasts.len() > 6 {
            self.toasts.remove(0);
        }
        true
    }

    /// A short message from Asprena itself ("panel locked", "at most 8
    /// panels"): shown as a toast even with notifications off, and not kept
    /// in the history. The same message again restarts its timer. Matching
    /// is by kind (System) and body text only, so an external System
    /// notification with the identical body would be restarted instead of
    /// a new toast appearing; that collision is accepted.
    pub fn flash(&mut self, text: &str, secs: f32) {
        // A non-finite or negative duration must not make a toast that
        // never leaves (or leaves before it is read).
        let secs = if secs.is_finite() { secs.clamp(0.5, 60.0) } else { 3.0 };
        let now = std::time::Instant::now();
        if let Some(t) = self.toasts.iter_mut().find(|t| {
            t.notification.kind == NotificationKind::System && t.notification.body == text
        }) {
            t.born = now;
            t.duration = secs;
            t.dismissing = false;
            return;
        }
        // The body wraps; the title line does not.
        let n = Notification::new("", "Asprena", text).kind(NotificationKind::System);
        self.toasts.push(Toast {
            notification: n,
            born: now,
            duration: secs,
            dismissing: false,
        });
        if self.toasts.len() > 6 {
            self.toasts.remove(0);
        }
    }

    pub fn tick(&mut self) {
        self.toasts.retain(|t| !t.done());
        self.trim();
    }

    pub fn tick_at(&mut self, now_unix_ms: i64) {
        self.toasts.retain(|t| !t.done());
        self.trim_at(now_unix_ms);
    }

    fn trim(&mut self) {
        self.trim_at(LocalTime::now_unix_ms());
    }

    fn trim_at(&mut self, now_unix_ms: i64) {
        // Expired entries first, wherever they sit (timestamps need not be
        // monotonic), then the count cap applies to what is still live.
        let cutoff = self.history_sec;
        self.history
            .retain(|n| !n.is_expired_at(now_unix_ms, cutoff));
        while self.history.len() > self.max_history {
            self.history.pop_front();
        }
    }

    pub fn history(&self) -> &VecDeque<Notification> {
        &self.history
    }
    pub fn history_mut(&mut self) -> &mut VecDeque<Notification> {
        &mut self.history
    }
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    pub fn clear(&mut self) {
        self.history.clear();
        self.toasts.clear();
        self.unread = 0;
    }

    /// Starts dismissing the first toast with this id (ids are unique in
    /// practice; duplicates, if hand-built, dismiss one at a time).
    pub fn dismiss_toast(&mut self, id: u64) {
        if let Some(t) = self.toasts.iter_mut().find(|t| t.notification.id == id) {
            t.dismissing = true;
        }
    }

    pub fn latest(&self) -> Option<&Notification> {
        self.history.back()
    }

    pub fn test_notification(&mut self) {
        let mut n = Notification::new(
            "Asprena",
            "Test notification",
            "If you can read this, notifications are working.",
        )
        .kind(NotificationKind::Success)
        .ttl(self.toast_sec);
        n.actions.push(NotificationAction {
            label: "Open Settings".into(),
            command: "toggle_settings".into(),
        });
        // A test must answer even with notifications off: that is exactly
        // when the user presses it to see whether anything works.
        self.push_inner(n, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_queue() {
        let mut j = NotificationJournal::new();
        j.configure(true, 1.0, 60.0, 2, false);
        for i in 0..5 {
            j.push(Notification::new("app", format!("t{i}"), "body"));
        }
        assert_eq!(j.history().len(), 2);
        assert_eq!(j.history().back().unwrap().title, "t4");
    }

    #[test]
    fn toasts_have_ids() {
        let mut j = NotificationJournal::new();
        j.push(Notification::new("a", "b", "c"));
        assert_eq!(j.toasts().len(), 1);
        let id = j.toasts()[0].notification.id;
        j.dismiss_toast(id);
        assert!(j.toasts()[0].dismissing);
    }

    #[test]
    fn dismissed_toast_is_removed_on_tick() {
        let mut j = NotificationJournal::new();
        j.configure(true, 30.0, 60.0, 10, false);
        j.push(Notification::new("a", "b", "c"));
        let id = j.toasts()[0].notification.id;
        assert!(!j.toasts()[0].done());
        j.dismiss_toast(id);
        assert!(j.toasts()[0].done());
        j.tick();
        assert!(j.toasts().is_empty());
    }

    #[test]
    fn expiry_uses_supplied_timestamp() {
        let mut j = NotificationJournal::new();
        let mut n = Notification::new("app", "old", "body");
        n.timestamp = LocalTime::utc(100_000);
        j.push(n);
        let mut fresh = Notification::new("app", "fresh", "body");
        fresh.timestamp = LocalTime::utc(125_000);
        j.push(fresh);

        j.configure_at(true, 1.0, 20.0, 10, false, 115_000);
        assert_eq!(j.history().len(), 2);
        j.tick_at(121_000);
        assert_eq!(j.history().len(), 1);
        assert_eq!(j.history()[0].title, "fresh");
    }

    #[test]
    fn history_drops_icon_while_toast_keeps_it() {
        let mut j = NotificationJournal::new();
        let mut n = Notification::new("app", "t", "body");
        n.icon = Some(vec![255u8; 64 * 64 * 4].into());
        n.icon_size = (64, 64);
        j.push(n);
        assert!(j.history()[0].icon.is_none());
        assert_eq!(j.history()[0].icon_size, (0, 0));
        assert!(j.toasts()[0].notification.icon.is_some());
        assert_eq!(j.toasts()[0].notification.icon_size, (64, 64));
    }

    #[test]
    fn expiry_reaches_past_a_fresh_front_entry() {
        // Timestamps need not arrive in order: an expired entry behind a
        // fresh one must still go, and the count cap must not evict a live
        // entry while an expired one is kept.
        let mut j = NotificationJournal::new();
        j.configure_at(true, 1.0, 20.0, 10, false, 0);
        for (title, ts) in [("fresh", 100_000), ("old", 0), ("mid", 50_000)] {
            let mut n = Notification::new("app", title, "body");
            n.timestamp = LocalTime::utc(ts);
            j.push(n);
        }
        j.max_history = 2;
        j.tick_at(100_000);
        assert_eq!(j.history().len(), 1);
        assert_eq!(j.history()[0].title, "fresh");
    }

    #[test]
    fn configure_nan_falls_back_to_defaults() {
        let mut j = NotificationJournal::new();
        j.configure(true, f32::NAN, f32::NAN, 10, false);
        assert_eq!(j.toast_sec, 5.0);
        assert_eq!(j.history_sec, 1800.0);
        j.push(Notification::new("app", "t", "body"));
        assert_eq!(j.toasts()[0].duration, 5.0);
    }

    #[test]
    fn push_enforces_the_history_cap_fully() {
        // max_history 0 (only reachable by direct assignment): nothing kept.
        let mut j = NotificationJournal::default();
        j.max_history = 0;
        j.push(Notification::new("app", "t", "body").kind(NotificationKind::Error));
        assert!(j.history().is_empty());
        // Entries injected past the cap are all trimmed on the next push.
        let mut j = NotificationJournal::new();
        j.configure(true, 1.0, 60.0, 3, false);
        for i in 0..7 {
            j.history_mut()
                .push_back(Notification::new("app", format!("x{i}"), "body"));
        }
        j.push(Notification::new("app", "new", "body"));
        assert_eq!(j.history().len(), 3);
        assert_eq!(j.history().back().unwrap().title, "new");
    }

    #[test]
    fn flash_again_uses_the_new_duration() {
        let mut j = NotificationJournal::new();
        j.flash("msg", 100.0);
        j.flash("msg", 1.0);
        assert_eq!(j.toasts().len(), 1);
        assert_eq!(j.toasts()[0].duration, 1.0);
    }

    #[test]
    fn age_saturates_on_extreme_timestamps() {
        let mut n = Notification::new("app", "t", "body");
        n.timestamp = LocalTime::utc(i64::MIN);
        assert!(n.age_sec_at(0) > 0.0);
        n.timestamp = LocalTime::utc(i64::MAX);
        assert_eq!(n.age_sec_at(0), 0.0);
    }

    #[test]
    fn toast_duration_uses_notification_ttl_or_default() {
        let mut j = NotificationJournal::new();
        j.configure(true, 8.0, 60.0, 10, false);
        j.push(Notification::new("app", "default", "body"));
        j.push(Notification::new("app", "custom", "body").ttl(12.0));
        j.push(Notification::new("app", "clamped", "body").ttl(999.0));
        assert_eq!(j.toasts()[0].duration, 8.0);
        assert_eq!(j.toasts()[1].duration, 12.0);
        assert_eq!(j.toasts()[2].duration, 60.0);
    }

    #[test]
    fn default_journal_is_usable() {
        let mut j = NotificationJournal::default();
        assert!(j.enabled && j.max_history > 0 && j.toast_sec > 0.0);
        assert!(j.push(Notification::new("app", "t", "body")));
        assert_eq!(j.toasts().len(), 1);
        assert_eq!(j.unread, 1);
    }

    #[test]
    fn flash_duration_is_sanitised() {
        let mut j = NotificationJournal::new();
        j.flash("a", f32::NAN);
        j.flash("b", f32::INFINITY);
        j.flash("c", -5.0);
        let d: Vec<f32> = j.toasts().iter().map(|t| t.duration).collect();
        assert_eq!(d, [3.0, 3.0, 0.5]);
    }

    #[test]
    fn test_notification_shows_even_when_disabled() {
        let mut j = NotificationJournal::new();
        j.configure(false, 5.0, 1800.0, 64, false);
        assert!(!j.push(Notification::new("app", "t", "body")), "dropped while off");
        j.test_notification();
        assert_eq!(j.toasts().len(), 1);
    }

    #[test]
    fn expired_push_files_history_without_toast_or_unread() {
        let mut j = NotificationJournal::new();
        let mut n = Notification::new("app", "old", "body");
        n.timestamp = LocalTime::utc(0);
        assert!(!j.push(n));
        assert!(j.toasts().is_empty());
        assert_eq!(j.unread, 0);
        assert_eq!(j.history().len(), 1);
    }
}
