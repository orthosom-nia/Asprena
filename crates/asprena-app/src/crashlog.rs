//! When Asprena crashes (an access violation and the like), writes to the log what
//! happened and where: the exception, the module and offset of the faulting address
//! (or that it is in no loaded module, e.g. a DLL already unloaded), then the call
//! stack with function names and lines. Names come from `asprena.pdb` next to the
//! exe when it matches the exe; without it the stack has addresses only, which the
//! pdb kept for that exe still resolves.
//!
//! Costs nothing until a crash: one filter registered at start.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static PREVIOUS: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();
/// Thread id of the first crash, never cleared: a second exception inside
/// the handler (heap damage, stack overflow while formatting or capturing
/// the backtrace) must not re-enter and loop; the crash is logged once.
static IN_FILTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Registers the crash filter (once). Crashes are written to the day's log in `log_dir`.
pub fn install(log_dir: &Path) {
    if LOG_DIR.set(log_dir.to_path_buf()).is_err() {
        return;
    }
    let prev = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    let _ = PREVIOUS.set(prev);
}

unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
    let tid = GetCurrentThreadId();
    match IN_FILTER.compare_exchange(0, tid, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {}
        Err(owner) if owner == tid => {
            // Re-entry on the crashing thread: EXCEPTION_CONTINUE_SEARCH.
            return 0;
        }
        Err(_) => {
            // Another thread crashed first and is still writing its log;
            // returning at once would let Windows end the process under it.
            // Give it a moment, then let the process end.
            for _ in 0..200 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            return 0;
        }
    }
    write_crash(info);
    match PREVIOUS.get() {
        Some(Some(prev)) => prev(info),
        // EXCEPTION_CONTINUE_SEARCH: Windows ends the process as usual.
        _ => 0,
    }
}

/// "name+0xoffset" of the module holding `addr`, or None when no loaded module does.
fn module_of(addr: usize) -> Option<String> {
    let mut module = HMODULE::default();
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(addr as *const u16),
            &mut module,
        )
        .ok()?;
    }
    let mut buf = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
    let path = String::from_utf16_lossy(&buf[..n]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
    Some(format!("{name}+{:#x}", addr - module.0 as usize))
}

unsafe fn write_crash(info: *const EXCEPTION_POINTERS) {
    let Some(dir) = LOG_DIR.get() else { return };
    let rec = if info.is_null() { None } else { (*info).ExceptionRecord.as_ref() };
    let mut text = String::new();
    let stamp = asprena_core::time::LocalTime::now().format("%Y-%m-%d %H:%M:%S%.3f");
    match rec {
        Some(r) => {
            let addr = r.ExceptionAddress as usize;
            let place = module_of(addr).unwrap_or_else(|| "in no loaded module (an unloaded DLL?)".into());
            text.push_str(&format!(
                "{stamp} [ERROR] crash: exception {:#010x} at {addr:#x} ({place}), thread {}\n",
                r.ExceptionCode.0 as u32,
                GetCurrentThreadId()
            ));
            // Access violation: what was touched.
            if r.ExceptionCode.0 as u32 == 0xC000_0005 && r.NumberParameters >= 2 {
                let kind = match r.ExceptionInformation[0] {
                    0 => "read of",
                    1 => "write to",
                    8 => "execute at",
                    _ => "access to",
                };
                let target = r.ExceptionInformation[1];
                let tplace = module_of(target).unwrap_or_else(|| "in no loaded module".into());
                text.push_str(&format!("  {kind} {target:#x} ({tplace})\n"));
            }
        }
        None => text.push_str(&format!("{stamp} [ERROR] crash: unknown exception\n")),
    }
    // Write what is known before walking the stack, which may fail in a bad crash.
    append(dir, &text);
    let stack = std::backtrace::Backtrace::force_capture();
    append(dir, &format!("  stack (the first frames are this crash handler):\n{stack}\n"));
}

/// Appends to the day's log through a handle of its own: the logger's lock may be
/// held by the crashing thread.
fn append(dir: &Path, text: &str) {
    if crate::logging::writes_file() {
        if let Some(mut f) = crate::logging::log_file(dir) {
            let _ = f.write_all(text.as_bytes());
        }
    }
    // Not eprint!: that takes std stderr's lock, which the crashing thread may
    // hold (a crash inside the logger's own eprint). Write to the handle
    // directly; silently give up when there is none.
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
    let Ok(handle) = (unsafe { GetStdHandle(STD_ERROR_HANDLE) }) else {
        return;
    };
    if handle.is_invalid() {
        return;
    }
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        let mut written = 0u32;
        let ok = unsafe { WriteFile(handle, Some(rest), Some(&mut written), None) };
        if ok.is_err() || written == 0 {
            break;
        }
        rest = &rest[written as usize..];
    }
}
