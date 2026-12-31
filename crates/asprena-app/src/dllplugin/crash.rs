//! Plugins that bring Asprena down, or keep panicking, are turned off.
//!
//! A plugin is a DLL inside Asprena, so a crash in it closes Asprena. When that
//! happens, the crash handler notes which plugin it was in `plugin-crashes.txt` (in
//! the config folder): the plugin whose DLL the crash was in, the plugin Asprena was
//! calling (or loading/unloading) on the main thread, or the plugin whose DLL owns
//! the crashing worker thread's Win32 start address. At the next start a plugin with
//! [`CRASH_LIMIT`] crashes within [`CRASH_WINDOW`] is turned off (the user can turn it
//! on again in the settings).
//!
//! Panics a Rust plugin catches itself (the SDK logs "panic in ...") do not close
//! Asprena; [`PANIC_LIMIT`] of them in one run turn the plugin off at once.
//!
//! Costs nothing while all is well: one atomic store per call into a plugin.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HMODULE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    OPEN_ALWAYS,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Wdk::System::Threading::{NtQueryInformationThread, ThreadQuerySetWin32StartAddress};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId};

/// Crashes within [`CRASH_WINDOW`] that turn a plugin off.
pub const CRASH_LIMIT: usize = 2;
pub const CRASH_WINDOW: Duration = Duration::from_secs(24 * 3600);
/// Caught panics in one run that turn a plugin off.
pub const PANIC_LIMIT: u32 = 3;

const FILE_NAME: &str = "plugin-crashes.txt";

/// Loaded plugin DLLs: (module handle, plugin id).
static MODULES: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
/// The plugin id the main thread is calling into (a leaked `Handle::id`), or null.
static CALLING: AtomicPtr<String> = AtomicPtr::new(std::ptr::null_mut());
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
/// `plugin-crashes.txt`, wide and NUL-terminated (made before any crash).
static FILE: OnceLock<Vec<u16>> = OnceLock::new();
static PREVIOUS: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

fn path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE_NAME)
}

/// Installs the crash handler (once, on the main thread).
pub fn install(config_dir: &Path) {
    if FILE.get().is_some() {
        return;
    }
    let wide: Vec<u16> = path_in(config_dir).as_os_str().encode_wide_nul();
    let _ = FILE.set(wide);
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    let prev = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    let _ = PREVIOUS.set(prev);
    // A panic in Asprena's own code while a plugin is being called (a host function
    // it called with bad data) closes Asprena too: note that plugin.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if on_main_thread() {
            if let Some(id) = calling() {
                record(id);
            }
        }
        hook(info);
    }));
}

trait EncodeWideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}
impl EncodeWideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

fn on_main_thread() -> bool {
    MAIN_THREAD.load(Ordering::SeqCst) == unsafe { GetCurrentThreadId() }
}

/// The plugin being called on the main thread, if any.
fn calling() -> Option<&'static str> {
    let p = CALLING.load(Ordering::SeqCst);
    // A leaked Handle's id: lives for the whole run.
    (!p.is_null()).then(|| unsafe { (*p).as_str() })
}

/// A plugin's DLL was loaded (before its entry point runs).
pub fn add_module(module: usize, id: &str) {
    let mut m = MODULES.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|(h, _)| *h != module);
    m.push((module, id.to_string()));
}

/// A plugin's DLL was unloaded.
pub fn remove_module(module: usize) {
    MODULES.lock().unwrap_or_else(|e| e.into_inner()).retain(|(h, _)| *h != module);
}

/// Marks the main thread as calling into the plugin `id` (a leaked string) until the
/// guard is dropped.
pub struct Calling(*mut String);

impl Calling {
    pub fn enter(id: &'static String) -> Self {
        Self(CALLING.swap(id as *const String as *mut String, Ordering::SeqCst))
    }
}

impl Drop for Calling {
    fn drop(&mut self) {
        CALLING.store(self.0, Ordering::SeqCst);
    }
}

unsafe fn module_for_addr(addr: usize) -> Option<usize> {
    if addr == 0 {
        return None;
    }
    let mut module = HMODULE::default();
    GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        PCWSTR(addr as *const u16),
        &mut module,
    )
    .ok()?;
    Some(module.0 as usize)
}

unsafe fn current_thread_start_addr() -> usize {
    let mut start: usize = 0;
    let mut ret = 0u32;
    let status = NtQueryInformationThread(
        GetCurrentThread(),
        ThreadQuerySetWin32StartAddress,
        &mut start as *mut usize as *mut std::ffi::c_void,
        std::mem::size_of::<usize>() as u32,
        &mut ret,
    );
    if status.0 >= 0 { start } else { 0 }
}

fn note_module(module: usize) -> bool {
    // try_lock: the crash may have happened with the lock held.
    let Ok(m) = MODULES.try_lock() else {
        return false;
    };
    if let Some((_, id)) = m.iter().find(|(h, _)| *h == module) {
        record(id);
        return true;
    }
    false
}

unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
    let addr = if info.is_null() || (*info).ExceptionRecord.is_null() {
        0
    } else {
        (*(*info).ExceptionRecord).ExceptionAddress as usize
    };
    let mut noted = module_for_addr(addr).is_some_and(note_module);
    if !noted && on_main_thread() {
        if let Some(id) = calling() {
            record(id);
            noted = true;
        }
    }
    if !noted {
        // Fallback for a plugin's worker thread crashing inside a system DLL
        // (ucrtbase, d3d11, ntdll, ...): threads started via CreateThread or the
        // plugin's own std::thread have their Win32 start address in the plugin DLL
        // (Asprena's own threads point to the exe; CRT _beginthreadex / threadpool
        // threads point to system DLLs and stay unattributed rather than misattributed).
        // Residual risk: if a plugin is unloaded while leaving a stray thread running
        // and another plugin later loads at the same base address, that address could
        // match the new plugin.
        if let Some(module) = module_for_addr(current_thread_start_addr()) {
            note_module(module);
        }
    }
    match PREVIOUS.get() {
        Some(Some(prev)) => prev(info),
        // EXCEPTION_CONTINUE_SEARCH: Windows ends the process as usual.
        _ => 0,
    }
}

/// Appends "<unix seconds> <id>" to the crash file. Called while crashing: no
/// allocation, plain Win32 calls.
fn record(id: &str) {
    let Some(path) = FILE.get() else { return };
    let mut buf = [0u8; 160];
    let mut n = 0;
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut digits = [0u8; 20];
    let mut d = 0;
    let mut v = secs;
    loop {
        digits[d] = b'0' + (v % 10) as u8;
        d += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while d > 0 {
        d -= 1;
        buf[n] = digits[d];
        n += 1;
    }
    buf[n] = b' ';
    n += 1;
    for &b in id.as_bytes().iter().take(buf.len() - n - 1) {
        // Ids are plain names; keep the line one line.
        buf[n] = if b == b'\n' || b == b'\r' { b'_' } else { b };
        n += 1;
    }
    buf[n] = b'\n';
    n += 1;
    unsafe {
        let Ok(h) = CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_APPEND_DATA.0,
            FILE_SHARE_READ,
            None,
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        ) else {
            return;
        };
        let _ = WriteFile(h, Some(&buf[..n]), None, None);
        let _ = CloseHandle(h);
    }
}

/// At start: the plugins that crashed Asprena [`CRASH_LIMIT`] times within
/// [`CRASH_WINDOW`]. Their lines are removed (turning one on again starts its count
/// anew); older lines are dropped.
pub fn take_offenders(config_dir: &Path) -> Vec<String> {
    let path = path_in(config_dir);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let lines: Vec<(u64, String)> = text
        .lines()
        .filter_map(|l| {
            let (t, id) = l.split_once(' ')?;
            let t: u64 = t.parse().ok()?;
            (now.saturating_sub(t) <= CRASH_WINDOW.as_secs() && !id.is_empty()).then(|| (t, id.to_string()))
        })
        .collect();
    let mut offenders: Vec<String> = Vec::new();
    for (_, id) in &lines {
        if !offenders.contains(id) && lines.iter().filter(|(_, x)| x == id).count() >= CRASH_LIMIT {
            offenders.push(id.clone());
        }
    }
    let kept: String = lines
        .iter()
        .filter(|(_, id)| !offenders.contains(id))
        .map(|(t, id)| format!("{t} {id}\n"))
        .collect();
    if kept != text {
        if kept.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else {
            // As record() and save_settings: never write through a link or reparse
            // point someone put here, and never leave a torn file.
            let _ = asprena_core::safefs::write_replace_guarded(&path, kept.as_bytes(), crate::elevation::is_elevated());
        }
    }
    for id in &offenders {
        log::warn!("plugin {id} closed Asprena {CRASH_LIMIT} times; turned off");
    }
    offenders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offenders_need_two_recent_crashes() {
        let dir = std::env::temp_dir().join(format!("ld-crash-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let old = now - CRASH_WINDOW.as_secs() - 10;
        std::fs::write(path_in(&dir), format!("{now} a\n{now} a\n{now} b\n{old} b\nbad line\n")).unwrap();
        assert_eq!(take_offenders(&dir), vec!["a".to_string()]);
        // b's recent crash stays, the old one and the bad line go.
        assert_eq!(std::fs::read_to_string(path_in(&dir)).unwrap(), format!("{now} b\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
