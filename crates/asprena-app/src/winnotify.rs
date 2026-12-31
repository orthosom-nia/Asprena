//! Windows notifications (`UserNotificationListener`), shown as Asprena toasts.
//!
//! While the setting is on, a background thread checks once a second whether Windows' store
//! of notifications was written ([`Watch`]). Only then does it read the notification centre
//! and send the toasts that appeared since the last read (those already there when it starts
//! are not shown). The listener's change event needs a packaged app, so it polls.
//! Content stays in memory.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// A toast from Windows.
#[derive(Clone, Debug)]
pub struct WinNote {
    pub app_name: String,
    pub title: String,
    pub body: String,
    /// The app's logo as RGBA (64×64), if it has one.
    pub icon: Option<(Vec<u8>, (u32, u32))>,
}

/// Whether Windows lets Asprena read the notifications (Settings > Privacy >
/// Notifications). Only read; asking is left to the first use with the setting on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Access {
    /// Not read yet, or the listener is not available.
    #[default]
    Unknown,
    Allowed,
    Denied,
    /// Not decided yet: Windows asks when the setting is first turned on.
    NotAsked,
}

impl Access {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Allowed,
            2 => Self::Denied,
            3 => Self::NotAsked,
            _ => Self::Unknown,
        }
    }

    /// The translation key of the words shown for it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Unknown => "notifications.access_unknown",
            Self::Allowed => "notifications.access_allowed",
            Self::Denied => "notifications.access_denied",
            Self::NotAsked => "notifications.access_not_asked",
        }
    }
}

pub struct WinNotifications {
    on: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    access: Arc<AtomicU8>,
    rx: Receiver<WinNote>,
    /// The worker, woken when the setting is turned on or on drop (it sleeps 5 s at a time while off).
    worker: Option<std::thread::Thread>,
}

impl WinNotifications {
    pub fn start(on: bool) -> Self {
        let flag = Arc::new(AtomicBool::new(on));
        let stop = Arc::new(AtomicBool::new(false));
        let access = Arc::new(AtomicU8::new(0));
        let (tx, rx) = channel();
        let (f, s, a) = (flag.clone(), stop.clone(), access.clone());
        let worker = std::thread::Builder::new()
            .name("asprena-winnotify".into())
            .spawn(move || {
                run(&f, &s, &a, |n| tx.send(n).is_ok());
            })
            .ok()
            .map(|h| h.thread().clone());
        Self { on: flag, stop, access, rx, worker }
    }

    /// Windows' answer on access, as last read.
    pub fn access(&self) -> Access {
        Access::from_u8(self.access.load(Ordering::Relaxed))
    }

    /// Follows the setting (off: nothing is read).
    pub fn set_enabled(&self, on: bool) {
        // Called every frame: the worker is woken only when it turns on.
        if !self.on.swap(on, Ordering::Relaxed) && on {
            if let Some(t) = &self.worker {
                t.unpark();
            }
        }
    }

    pub fn take(&self) -> Vec<WinNote> {
        self.rx.try_iter().collect()
    }
}

impl Drop for WinNotifications {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = &self.worker {
            t.unpark();
        }
    }
}

/// The longest time between two reads of the notification centre when its store did not change.
const READ_ANYWAY: Duration = Duration::from_secs(300);

/// Size and time of the last write of the store's files.
type Stamp = [Option<(u64, SystemTime)>; 2];

/// Decides when to read the notification centre. A read makes Windows go through every
/// notification kept there (32 of them: about 50 ms of CPU), so reading every second used
/// more than the rest of Asprena. Windows' store of notifications is a file that is written
/// when one comes or goes; looking at its time costs next to nothing.
///
/// The file is not a documented interface: without it every look reads, as before, and
/// with it a read still happens every [`READ_ANYWAY`].
#[derive(Default)]
struct Watch {
    stamp: Option<Stamp>,
    /// The store changed at the last look: read once more, in case that read came before
    /// the change could be seen.
    again: bool,
    last_read: Option<Instant>,
}

impl Watch {
    /// Whether to read now. `stamp` must be taken before the read.
    fn due(&mut self, stamp: Option<Stamp>, now: Instant) -> bool {
        let changed = stamp.is_none() || stamp != self.stamp;
        let due = changed || self.again || self.last_read.map_or(true, |t| now.duration_since(t) >= READ_ANYWAY);
        self.again = changed;
        self.stamp = stamp;
        if due {
            self.last_read = Some(now);
        }
        due
    }
}

/// The store's stamp; `None` when neither file can be read.
#[cfg(windows)]
fn store_stamp(files: &[std::path::PathBuf; 2]) -> Option<Stamp> {
    let of = |p: &std::path::PathBuf| std::fs::metadata(p).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    let s = [of(&files[0]), of(&files[1])];
    s.iter().any(Option::is_some).then_some(s)
}

#[cfg(windows)]
fn run(on: &AtomicBool, stop: &AtomicBool, access: &AtomicU8, mut send: impl FnMut(WinNote) -> bool) {
    use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
    use windows::UI::Notifications::NotificationKinds;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    // Ids seen so far; None until the first look (what is there then is old news).
    let mut seen: Option<HashSet<u32>> = None;
    let mut denied_logged = false;
    let mut error_logged = false;
    let folder = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_default().join(r"Microsoft\Windows\Notifications");
    let files = [folder.join("wpndatabase.db"), folder.join("wpndatabase.db-wal")];
    let mut watch = Watch::default();
    let store = |status: UserNotificationListenerAccessStatus| {
        let v = match status {
            UserNotificationListenerAccessStatus::Allowed => 1,
            UserNotificationListenerAccessStatus::Denied => 2,
            UserNotificationListenerAccessStatus::Unspecified => 3,
            _ => 0,
        };
        access.store(v, Ordering::Relaxed);
    };
    // With the setting off, access is only read (for the settings) every 5 seconds; the
    // thread sleeps in between and set_enabled wakes it when the setting is turned on.
    while !stop.load(Ordering::Relaxed) {
        if !on.load(Ordering::Relaxed) {
            seen = None;
            watch = Watch::default();
            match UserNotificationListener::Current().and_then(|l| l.GetAccessStatus()) {
                Ok(status) => store(status),
                Err(_) => access.store(0, Ordering::Relaxed),
            }
            std::thread::park_timeout(Duration::from_secs(5));
            continue;
        }
        std::thread::park_timeout(Duration::from_secs(1));
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !watch.due(store_stamp(&files), Instant::now()) {
            continue;
        }
        let Ok(listener) = UserNotificationListener::Current() else {
            access.store(0, Ordering::Relaxed);
            watch = Watch::default();
            // Back off like the access-denied path: a permanent error must
            // not retry (and log) every second. Turning the setting on or
            // dropping still wakes this at once.
            std::thread::park_timeout(Duration::from_secs(9));
            continue;
        };
        let mut status = listener.GetAccessStatus().unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
        if status == UserNotificationListenerAccessStatus::Unspecified {
            // First use: Windows may ask the user.
            status = listener
                .RequestAccessAsync()
                .and_then(|op| op.join())
                .unwrap_or(UserNotificationListenerAccessStatus::Denied);
        }
        store(status);
        if status != UserNotificationListenerAccessStatus::Allowed {
            if !denied_logged {
                log::warn!("Windows notifications: access not allowed ({})", status.0);
                denied_logged = true;
            }
            watch = Watch::default();
            std::thread::park_timeout(Duration::from_secs(9));
            continue;
        }
        denied_logged = false;
        let list = match listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|op| op.join()) {
            Ok(l) => {
                error_logged = false;
                l
            }
            Err(e) => {
                if !error_logged {
                    log::warn!("Windows notifications: {e}");
                    error_logged = true;
                }
                watch = Watch::default();
                std::thread::park_timeout(Duration::from_secs(9));
                continue;
            }
        };
        let mut now = HashSet::new();
        let mut fresh = Vec::new();
        for n in list {
            let Ok(id) = n.Id() else { continue };
            now.insert(id);
            if seen.as_ref().is_some_and(|s| !s.contains(&id)) {
                fresh.push(n);
            }
        }
        seen = Some(now);
        for n in fresh {
            if let Some(note) = read(&n) {
                if !send(note) {
                    return;
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn run(_: &AtomicBool, _: &AtomicBool, _: &AtomicU8, _: impl FnMut(WinNote) -> bool) {}

/// App name, title (first text line), body (the other lines) and logo of one toast.
#[cfg(windows)]
fn read(n: &windows::UI::Notifications::UserNotification) -> Option<WinNote> {
    use windows::UI::Notifications::KnownNotificationBindings;
    let info = n.AppInfo().ok();
    let app_name = info
        .as_ref()
        .and_then(|i| i.DisplayInfo().ok())
        .and_then(|d| d.DisplayName().ok())
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let binding = n
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .ok()?;
    let lines: Vec<String> = binding
        .GetTextElements()
        .ok()?
        .into_iter()
        .filter_map(|t| t.Text().ok().map(|s| s.to_string_lossy()))
        .filter(|s| !s.trim().is_empty())
        .collect();
    let (title, body) = match lines.split_first() {
        Some((t, rest)) => (t.clone(), rest.join("\n")),
        None => return None,
    };
    let icon = info.as_ref().and_then(logo);
    Some(WinNote { app_name, title, body, icon })
}

/// The app's logo, decoded to 64×64 RGBA.
#[cfg(windows)]
fn logo(info: &windows::ApplicationModel::AppInfo) -> Option<(Vec<u8>, (u32, u32))> {
    use windows::Storage::Streams::DataReader;
    let stream = info
        .DisplayInfo()
        .ok()?
        .GetLogo(windows::Foundation::Size { Width: 64.0, Height: 64.0 })
        .ok()?
        .OpenReadAsync()
        .ok()?
        .join()
        .ok()?;
    // Check the u64 size before narrowing: a stream of 4 GiB + a little must
    // not pass as a small one.
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 << 20 {
        return None;
    }
    let len = size as u32;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    // LoadAsync may load less than asked; keep going until the stream ends.
    let mut loaded = 0u32;
    while loaded < len {
        let n = reader.LoadAsync(len - loaded).ok()?.join().ok()?;
        if n == 0 {
            break;
        }
        loaded = loaded.saturating_add(n).min(len);
    }
    if loaded == 0 {
        return None;
    }
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    // Any app can send a notification: keep a small file from expanding
    // into a huge picture.
    let limits = crate::imaging::Limits { max_side: 1024, max_bytes: 64 << 20 };
    let img = crate::imaging::decode_bytes(&bytes, limits, crate::imaging::Fit::Exact(64, 64)).ok()?;
    Some((img.rgba, (64, 64)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(n: u64) -> Option<Stamp> {
        Some([None, Some((n, SystemTime::UNIX_EPOCH))])
    }

    #[test]
    fn reads_only_when_the_store_changed() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut w = Watch::default();
        assert!(w.due(stamp(1), at(0)), "the first look");
        assert!(w.due(stamp(1), at(1)), "once more after a change");
        assert!(!w.due(stamp(1), at(2)));
        assert!(w.due(stamp(2), at(3)), "changed");
        assert!(w.due(stamp(2), at(4)), "once more");
        assert!(!w.due(stamp(2), at(5)));
        assert!(!w.due(stamp(2), at(303)));
        assert!(w.due(stamp(2), at(304)), "5 minutes after the last read");
        assert!(!w.due(stamp(2), at(305)));
    }

    #[test]
    fn reads_every_time_without_the_store() {
        let t = Instant::now();
        let mut w = Watch::default();
        assert!((0..5).all(|s| w.due(None, t + Duration::from_secs(s))));
    }
}
