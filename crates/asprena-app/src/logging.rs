use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use asprena_core::time::LocalTime as Local;
use asprena_core::config::{AppPaths, LogLevel};

/// "Write logs" setting: lines go to the log file only while this is on.
static WRITE_FILE: AtomicBool = AtomicBool::new(true);

/// Turns the log file on or off (Settings → General → Write logs).
pub fn set_write_file(on: bool) {
    WRITE_FILE.store(on, Ordering::Relaxed);
}

pub(crate) fn writes_file() -> bool {
    WRITE_FILE.load(Ordering::Relaxed)
}

/// One day's log file is cut off here (a failure repeated every frame for a
/// night must not fill the disk).
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Log files older than this many days are deleted when a new one starts.
const KEEP_DAYS: i64 = 14;
/// The same line again within this time is counted, not written.
const REPEAT_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
/// After the log file fails to open, wait this long before trying again
/// (otherwise every line re-runs the open and the old-log scan).
const OPEN_RETRY: std::time::Duration = std::time::Duration::from_secs(30);

fn open_retry_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.map_or(true, |t| now.saturating_duration_since(t) >= OPEN_RETRY)
}

struct Logger {
    /// Opened on the first line written, so nothing is created while off.
    out: Mutex<Out>,
    dir: PathBuf,
    level: log::LevelFilter,
    /// False in release GUI builds when stderr is not attached/redirected.
    write_stderr: bool,
}

fn has_stderr() -> bool {
    #[cfg(windows)]
    {
        if cfg!(debug_assertions) {
            return true;
        }
        use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
        unsafe { GetStdHandle(STD_ERROR_HANDLE) }.is_ok_and(|h| !h.is_invalid())
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[derive(Default)]
struct Out {
    file: Option<File>,
    /// Calendar day (year, month, day) of the open file; a new day starts a new file.
    day: (i32, u32, u32),
    bytes: u64,
    full: bool,
    /// When opening the file was last tried (throttles retries on failure).
    last_try: Option<std::time::Instant>,
    /// Recent messages: when each was written and how often it came again
    /// since (a few alternating errors are counted too).
    recent: Vec<(String, std::time::Instant, u32)>,
}

impl Out {
    fn write(&mut self, dir: &Path, local: Local, line: &str) {
        let today = (local.year, local.month, local.day);
        if self.file.is_none() && self.day == today && !open_retry_due(self.last_try, std::time::Instant::now()) {
            return;
        }
        if self.file.is_none() || self.day != today {
            self.last_try = Some(std::time::Instant::now());
            self.file = log_file_at(dir, local);
            self.day = today;
            self.bytes = self.file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
            self.full = false;
            remove_old_logs(dir, local);
        }
        if self.full {
            return;
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if self.bytes + line.len() as u64 > MAX_FILE_BYTES {
            self.full = true;
            let _ = writeln!(
                file,
                "{} [WARN] asprena: log file limit reached ({} MB); nothing more is written today",
                local.format("%Y-%m-%d %H:%M:%S%.3f"),
                MAX_FILE_BYTES / 1024 / 1024
            );
            return;
        }
        if file.write_all(line.as_bytes()).is_ok() {
            self.bytes += line.len() as u64;
        }
    }
}

thread_local! {
    /// Set while this thread holds `Logger::out`, so a re-entrant log (for example
    /// from the panic hook after a panic inside the logger) does not deadlock.
    static IN_LOG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct LogGuard;

impl LogGuard {
    fn enter() -> Option<Self> {
        // try_with: after this thread's TLS is destroyed (a log call from
        // another TLS destructor at thread exit), `with` would panic.
        // Treat that as re-entrant and let the caller take its lock-free path.
        IN_LOG
            .try_with(|in_log| {
                if in_log.replace(true) {
                    None
                } else {
                    Some(Self)
                }
            })
            .ok()
            .flatten()
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        let _ = IN_LOG.try_with(|in_log| in_log.set(false));
    }
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level && (self.write_stderr || WRITE_FILE.load(Ordering::Relaxed))
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let write_file = WRITE_FILE.load(Ordering::Relaxed);
        if !write_file && !self.write_stderr {
            return;
        }
        // Format before entering the guard or locking `self.out`, so a panic inside
        // Display/Debug still lets the panic hook log normally to the file.
        let body = format!("[{}] {}: {}", record.level(), record.target(), record.args());
        let Some(_guard) = LogGuard::enter() else {
            // Re-entrant call on the same thread (e.g. panic hook while holding `self.out`):
            // skip the lock to avoid deadlocking, and write directly to stderr even when
            // `write_stderr` is false so panic details are not lost if stderr is attached
            // (in a GUI build with no stderr, writing to stderr is a harmless no-op).
            let stamp = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
            let _ = writeln!(std::io::stderr(), "{stamp} {body}");
            return;
        };
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        if let Some(r) = out.recent.iter_mut().find(|r| r.0 == body && now.duration_since(r.1) < REPEAT_WINDOW) {
            r.2 += 1;
            return;
        }
        let local = Local::now();
        let stamp = local.format("%Y-%m-%d %H:%M:%S%.3f");
        let mut text = String::new();
        out.recent.retain(|r| {
            let keep = now.duration_since(r.1) < REPEAT_WINDOW && r.0 != body;
            if !keep && r.2 > 0 {
                text.push_str(&format!("{stamp} (came {} more time(s) since: {})\n", r.2, r.0));
            }
            keep
        });
        if out.recent.len() >= 8 {
            let (old, _, n) = out.recent.remove(0);
            if n > 0 {
                text.push_str(&format!("{stamp} (came {n} more time(s) since: {old})\n"));
            }
        }
        text.push_str(&format!("{stamp} {body}\n"));
        out.recent.push((body, now, 0));
        if write_file {
            out.write(&self.dir, local, &text);
        }
        if self.write_stderr {
            eprint!("{text}");
        }
    }
    fn flush(&self) {
        let Some(_guard) = LogGuard::enter() else {
            return;
        };
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        // Emit the suppressed-duplicate counts now; otherwise they are
        // lost when logging stops or the process ends. Entries stay, so
        // suppression continues and nothing is emitted twice.
        let local = Local::now();
        let stamp = local.format("%Y-%m-%d %H:%M:%S%.3f");
        let mut text = String::new();
        for r in out.recent.iter_mut() {
            if r.2 > 0 {
                text.push_str(&format!("{stamp} (came {} more time(s) since: {})\n", r.2, r.0));
                r.2 = 0;
            }
        }
        if !text.is_empty() {
            if WRITE_FILE.load(Ordering::Relaxed) {
                out.write(&self.dir, local, &text);
            }
            if self.write_stderr {
                eprint!("{text}");
            }
        }
        if let Some(file) = out.file.as_mut() {
            let _ = file.flush();
        }
    }
}

/// Deletes asprena-yyyymmdd.log files older than KEEP_DAYS.
fn remove_old_logs(dir: &Path, local: Local) {
    let cutoff = Local::at_unix_ms(local.unix_ms - KEEP_DAYS * 86_400_000).format("%Y%m%d").to_string();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(day) = name.strip_prefix("asprena-").and_then(|n| n.strip_suffix(".log")) else {
            continue;
        };
        if day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit()) && day < cutoff.as_str() {
            // Plain files only: never follow a link out of the log folder.
            if e.file_type().is_ok_and(|t| t.is_file()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn init(paths: &AppPaths, level: LogLevel, write_file: bool) {
    set_write_file(write_file);
    let level = match level {
        LogLevel::Error => log::LevelFilter::Error,
        LogLevel::Warn => log::LevelFilter::Warn,
        LogLevel::Info => log::LevelFilter::Info,
        LogLevel::Debug => log::LevelFilter::Debug,
        LogLevel::Trace => log::LevelFilter::Trace,
    };
    let _ = paths.ensure();
    let logger = Logger {
        out: Mutex::new(Out::default()),
        dir: paths.log_dir.clone(),
        level,
        write_stderr: has_stderr(),
    };
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(level);
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let stack = std::backtrace::Backtrace::force_capture();
        log::error!("PANIC at {loc}: {info}\n  stack:\n{stack}");
    }));
    #[cfg(windows)]
    crate::crashlog::install(&paths.log_dir);
}

pub(crate) fn log_file(dir: &Path) -> Option<File> {
    log_file_at(dir, Local::now())
}

enum PlainOpen {
    Opened(File),
    /// Confirmed reparse point, non-regular file, or hard-linked file.
    #[cfg_attr(not(windows), allow(dead_code))]
    NotPlain,
    /// Regular open or metadata query failure (e.g. sharing violation): leave the
    /// existing log file untouched; the open is retried later (throttled
    /// by `OPEN_RETRY` in `Out::write`).
    Error,
}

fn log_file_at(dir: &Path, local: Local) -> Option<File> {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(format!("asprena-{}.log", local.format("%Y%m%d")));
    let open = || OpenOptions::new().create(true).append(true).open_plain(&path);
    match open() {
        PlainOpen::Opened(f) => Some(f),
        PlainOpen::NotPlain => {
            // A link or a hard link at the log's name (planted, so that an elevated
            // Asprena would write through it): remove the name and start a new log.
            // The second open runs the same checks, so a link planted between remove
            // and reopen is not written to either.
            let _ = std::fs::remove_file(&path);
            match open() {
                PlainOpen::Opened(f) => Some(f),
                PlainOpen::NotPlain | PlainOpen::Error => None,
            }
        }
        PlainOpen::Error => None,
    }
}

trait OpenPlain {
    /// Opens without following a link; returns `NotPlain` only when confirmed to be
    /// a link, non-regular file, or hard-linked file, and `Error` on other I/O failures.
    fn open_plain(&mut self, path: &Path) -> PlainOpen;
}

impl OpenPlain for OpenOptions {
    #[cfg(windows)]
    fn open_plain(&mut self, path: &Path) -> PlainOpen {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
        const FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let Ok(f) = self.custom_flags(FLAG_OPEN_REPARSE_POINT).open(path) else {
            return PlainOpen::Error;
        };
        let Ok(meta) = f.metadata() else {
            return PlainOpen::Error;
        };
        if meta.file_attributes() & 0x400 != 0 || !meta.is_file() {
            return PlainOpen::NotPlain;
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let h = windows::Win32::Foundation::HANDLE(f.as_raw_handle());
        if unsafe { GetFileInformationByHandle(h, &mut info) }.is_err() {
            return PlainOpen::Error;
        }
        if info.nNumberOfLinks != 1 {
            return PlainOpen::NotPlain;
        }
        PlainOpen::Opened(f)
    }

    #[cfg(not(windows))]
    fn open_plain(&mut self, path: &Path) -> PlainOpen {
        match self.open(path) {
            Ok(f) => PlainOpen::Opened(f),
            Err(_) => PlainOpen::Error,
        }
    }
}

pub fn log_path(paths: &AppPaths) -> PathBuf {
    paths
        .log_dir
        .join(format!("asprena-{}.log", Local::now().format("%Y%m%d")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_retry_is_throttled() {
        let t = std::time::Instant::now();
        assert!(open_retry_due(None, t));
        assert!(!open_retry_due(Some(t), t + std::time::Duration::from_secs(29)));
        assert!(open_retry_due(Some(t), t + std::time::Duration::from_secs(30)));
    }

    #[test]
    fn flush_emits_suppressed_repeat_counts() {
        use log::Log as _;
        set_write_file(true);
        let dir = std::env::temp_dir().join(format!("asprena-logging-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let logger = Logger {
            out: Mutex::new(Out::default()),
            dir: dir.clone(),
            level: log::LevelFilter::Info,
            write_stderr: false,
        };
        for _ in 0..2 {
            logger.log(
                &log::Record::builder()
                    .args(format_args!("same line"))
                    .level(log::Level::Info)
                    .target("test")
                    .build(),
            );
        }
        logger.flush();
        let text: String = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("(came 1 more time(s) since: [INFO] test: same line)"), "{text}");
    }

    #[test]
    fn log_guard_blocks_reentry_and_recovers_after_unwind() {
        {
            let g1 = LogGuard::enter();
            assert!(g1.is_some());
            assert!(LogGuard::enter().is_none());
        }
        // Dropped cleanly: entering again succeeds.
        assert!(LogGuard::enter().is_some());

        // Panic while holding the guard must still clear IN_LOG on unwind.
        let res = std::panic::catch_unwind(|| {
            let _g = LogGuard::enter().expect("outer guard");
            assert!(LogGuard::enter().is_none());
            panic!("simulated panic inside logger");
        });
        assert!(res.is_err());
        assert!(LogGuard::enter().is_some());
    }
}
