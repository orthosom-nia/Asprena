//! The Windows service (LocalSystem, session 0). Asprena starts it when it
//! needs it. It only keeps one helper running in the session of the user at
//! the console, and starts it again when it fails or the console user changes.
//! When the helper ends because no Asprena uses it, the service stops
//! too. It does no capture itself.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::Security::{
    CreateRestrictedToken, DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TokenPrimary, TokenSessionId,
    DISABLE_MAX_PRIVILEGE, TOKEN_ACCESS_MASK, TOKEN_ALL_ACCESS,
};
use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::{
    CreateEventW, CreateProcessAsUserW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, OpenProcessToken, SetEvent, TerminateProcess, UpdateProcThreadAttribute,
    WaitForMultipleObjects, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, STARTUPINFOEXW,
    STARTUPINFOW,
};

use crate::log::info;
use crate::sec::wide;

static STATUS: AtomicIsize = AtomicIsize::new(0);
static STOP: AtomicIsize = AtomicIsize::new(0);
static WAKE: AtomicIsize = AtomicIsize::new(0);
/// Serializes terminal SERVICE_STOPPED against SCM STOP/SHUTDOWN callbacks.
static STOPPED: Mutex<bool> = Mutex::new(false);

const NO_SESSION: u32 = 0xFFFF_FFFF;

// PROCESS_CREATION_MITIGATION_POLICY_* (winnt.h) for the helper: no legacy
// extension DLLs (AppInit, global hooks...), no DLLs from the network or of
// low integrity, System32 first when looking for a DLL.
const EXTENSION_POINT_DISABLE_ALWAYS_ON: u64 = 1 << 32;
const IMAGE_LOAD_NO_REMOTE_ALWAYS_ON: u64 = 1 << 52;
const IMAGE_LOAD_NO_LOW_LABEL_ALWAYS_ON: u64 = 1 << 56;
const IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON: u64 = 1 << 60;
/// PROCESS_CREATION_CHILD_PROCESS_RESTRICTED: the helper may not start programs.
const CHILD_PROCESS_RESTRICTED: u32 = 1;

pub fn run() -> i32 {
    let name = wide(asprena_core::uac::SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_ptr() as *mut u16), lpServiceProc: Some(service_main) },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe {
        if StartServiceCtrlDispatcherW(table.as_ptr()).is_err() {
            return 1;
        }
    }
    0
}

fn set_state(state: SERVICE_STATUS_CURRENT_STATE, wait_hint: u32) {
    set_state_code(state, wait_hint, 0);
}

fn set_state_code(state: SERVICE_STATUS_CURRENT_STATE, wait_hint: u32, code: u32) {
    let h = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::SeqCst) as *mut c_void);
    let st = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
        } else {
            0
        },
        dwWin32ExitCode: code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: wait_hint,
    };
    unsafe {
        let _ = SetServiceStatus(h, &st);
    }
}

fn signal_event(slot: &AtomicIsize) {
    let raw = slot.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut c_void));
        }
    }
}

unsafe extern "system" fn handler(ctrl: u32, _t: u32, _d: *mut c_void, _c: *mut c_void) -> u32 {
    match ctrl {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            let stopped = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
            if *stopped {
                return 0;
            }
            set_state(SERVICE_STOP_PENDING, 5000);
            signal_event(&STOP);
        }
        SERVICE_CONTROL_SESSIONCHANGE => {
            signal_event(&WAKE);
        }
        _ => {}
    }
    0
}

struct Helper {
    pi: PROCESS_INFORMATION,
    session: u32,
    started: Instant,
}

impl Helper {
    fn end(self) {
        unsafe {
            if WaitForSingleObject(self.pi.hProcess, 0) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(self.pi.hProcess, 0);
                // Wait briefly so the old helper finishes exiting before a new one starts.
                if WaitForSingleObject(self.pi.hProcess, 5000) != WAIT_OBJECT_0 {
                    info!("helper in session {} did not exit within 5 s after terminate", self.session);
                }
            }
            let _ = CloseHandle(self.pi.hProcess);
            let _ = CloseHandle(self.pi.hThread);
        }
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    crate::log::open("service");
    let Ok(h) = RegisterServiceCtrlHandlerExW(&HSTRING::from(asprena_core::uac::SERVICE_NAME), Some(handler), None)
    else {
        return;
    };
    STATUS.store(h.0 as isize, Ordering::SeqCst);
    let (stop, wake) = match (CreateEventW(None, true, false, None), CreateEventW(None, false, false, None)) {
        (Ok(s), Ok(w)) => (s, w),
        (s, w) => {
            info!("CreateEvent failed; stopping");
            for h in [s, w].into_iter().flatten() {
                let _ = CloseHandle(h);
            }
            let mut stopped = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            // ERROR_NOT_ENOUGH_MEMORY
            set_state_code(SERVICE_STOPPED, 0, 8);
            return;
        }
    };
    STOP.store(stop.0 as isize, Ordering::SeqCst);
    WAKE.store(wake.0 as isize, Ordering::SeqCst);
    set_state(SERVICE_RUNNING, 0);
    info!("service started, version {}", env!("CARGO_PKG_VERSION"));

    let mut helper: Option<Helper> = None;
    let mut next_start = Instant::now();
    let mut backoff = Duration::from_secs(2);
    loop {
        let session = WTSGetActiveConsoleSessionId();
        // The helper ended, or another user took the console.
        if let Some(hl) = helper.take() {
            let exited = WaitForSingleObject(hl.pi.hProcess, 0) == WAIT_OBJECT_0;
            if exited || hl.session != session {
                let mut code = 0u32;
                let _ = GetExitCodeProcess(hl.pi.hProcess, &mut code);
                if exited && code == asprena_core::uac::IDLE_EXIT_CODE {
                    info!("helper in session {} ended: not in use", hl.session);
                    hl.end();
                    break;
                }
                info!("helper in session {} {} (code {code})", hl.session, if exited { "ended" } else { "stopped: console changed" });
                // Ending again and again: wait longer before each new start (at most a minute).
                backoff = if exited && hl.started.elapsed() < Duration::from_secs(30) {
                    (backoff * 2).min(Duration::from_secs(60))
                } else {
                    Duration::from_secs(2)
                };
                next_start = if exited { Instant::now() + backoff } else { Instant::now() };
                hl.end();
            } else {
                helper = Some(hl);
            }
        }
        if helper.is_none() && session != NO_SESSION && session != 0 && Instant::now() >= next_start {
            match launch(session) {
                Ok(pi) => {
                    info!("helper started in session {session}, pid {}", pi.dwProcessId);
                    helper = Some(Helper { pi, session, started: Instant::now() });
                }
                Err(e) => {
                    info!("helper not started in session {session}: {e}");
                    next_start = Instant::now() + Duration::from_secs(10);
                }
            }
        }
        let mut handles = [stop, wake, HANDLE::default()];
        let mut n = 2usize;
        let timeout_ms = if let Some(hl) = &helper {
            handles[n] = hl.pi.hProcess;
            n += 1;
            60_000
        } else if session != NO_SESSION && session != 0 {
            next_start
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 60_000) as u32
        } else {
            60_000
        };
        let r = WaitForMultipleObjects(&handles[..n], false, timeout_ms);
        if r == WAIT_OBJECT_0 {
            break;
        }
        if r == WAIT_FAILED {
            info!("WaitForMultipleObjects: {}", windows::core::Error::from_win32());
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if let Some(hl) = helper.take() {
        hl.end();
    }
    info!("service stopped");
    let mut stopped = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
    *stopped = true;
    set_state(SERVICE_STOPPED, 0);
    STOP.store(0, Ordering::SeqCst);
    WAKE.store(0, Ordering::SeqCst);
    // Intentionally do not CloseHandle(stop/wake): an in-flight SCM handler may
    // still signal a cached handle value, which could hit a reused handle if
    // closed. The OS reclaims both handles when the process exits.
}

/// Starts this exe as `helper`, as SYSTEM, in `session` (on its default
/// desktop), with no privileges (only SeChangeNotify stays) and the
/// mitigations above.
unsafe fn launch(session: u32) -> windows::core::Result<PROCESS_INFORMATION> {
    let mut tok = HANDLE::default();
    OpenProcessToken(GetCurrentProcess(), TOKEN_ACCESS_MASK(0x000F_01FF), &mut tok)?;
    let mut dup = HANDLE::default();
    let r = DuplicateTokenEx(tok, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut dup);
    let _ = CloseHandle(tok);
    r?;
    let mut small = HANDLE::default();
    let result = (|| {
        SetTokenInformation(dup, TokenSessionId, &session as *const u32 as *const c_void, 4)?;
        CreateRestrictedToken(dup, DISABLE_MAX_PRIVILEGE, None, None, None, &mut small)?;
        let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_win32())?;
        let exe_s = exe.display().to_string();
        let mut cmd = wide(&format!("\"{exe_s}\" helper"));
        let mut desk = wide(r"winsta0\default");

        let mut size = 0usize;
        let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST(std::ptr::null_mut()), 2, 0, &mut size);
        let mut buf = vec![0u64; size.div_ceil(8)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr() as *mut c_void);
        InitializeProcThreadAttributeList(list, 2, 0, &mut size)?;
        let policy: u64 = EXTENSION_POINT_DISABLE_ALWAYS_ON
            | IMAGE_LOAD_NO_REMOTE_ALWAYS_ON
            | IMAGE_LOAD_NO_LOW_LABEL_ALWAYS_ON
            | IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON;
        let child: u32 = CHILD_PROCESS_RESTRICTED;
        let made = (|| {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY as usize,
                Some(&policy as *const u64 as *const c_void),
                std::mem::size_of::<u64>(),
                None,
                None,
            )?;
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY as usize,
                Some(&child as *const u32 as *const c_void),
                std::mem::size_of::<u32>(),
                None,
                None,
            )?;
            let si = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
                    lpDesktop: PWSTR(desk.as_mut_ptr()),
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let mut pi = PROCESS_INFORMATION::default();
            let dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
            CreateProcessAsUserW(
                small,
                &HSTRING::from(exe_s.as_str()),
                PWSTR(cmd.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                None,
                &HSTRING::from(dir),
                &si.StartupInfo,
                &mut pi,
            )?;
            Ok(pi)
        })();
        DeleteProcThreadAttributeList(list);
        made
    })();
    let _ = CloseHandle(dup);
    if !small.is_invalid() {
        let _ = CloseHandle(small);
    }
    result
}
