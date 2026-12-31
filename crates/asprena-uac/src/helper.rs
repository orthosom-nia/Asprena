//! The SYSTEM process in the user's session.
//!
//! It owns one pipe whose name has a random part, published in HKLM (see
//! `asprena_core::uac`). Only SYSTEM and administrators can open it, it
//! belongs to SYSTEM, and it serves one Asprena at a time, which must be
//! elevated. It holds no GPU device while it waits. When none has been
//! connected for a while it ends, and the service with it.
//!
//! A prompt is up when the input desktop is "Winlogon" and the real
//! consent.exe (System32, as SYSTEM) runs in this session. Then a worker
//! thread attaches to that desktop, makes a D3D device, finds the window of
//! consent.exe and captures its monitor into a named section, and replays
//! Asprena's pointer and keys there, only while a window of consent.exe is
//! in front. When the prompt is gone the worker ends and drops everything.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use asprena_core::uac::{pipe_name, ToClient, ToHelper, IDLE_EXIT_CODE, IDLE_EXIT_MS, MAX_MESSAGE, VERSION};
use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, HANDLE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, RECT, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Security::{RevertToSelf, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, ImpersonateNamedPipeClient,
    PeekNamedPipe, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, EnumDesktopWindows, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
    SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, HDESK, UOI_NAME,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, OpenProcess, OpenThreadToken,
    ResetEvent, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSE_EVENT_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SetCursorPos,
};

use crate::capture::{rect_eq, Capture, Devices};
use crate::log::info;
use crate::sec::{self, Sa};

/// Owned by SYSTEM. Only SYSTEM (full) and administrators (read/write) may
/// open it. A non-elevated process of an admin user has the administrators
/// group as deny-only, so it cannot open it either.
const PIPE_SDDL: &str = "O:SYG:SYD:P(A;;GA;;;SY)(A;;GRGW;;;BA)";
/// Desktop access that lets a thread attach and enumerate windows.
const DESKTOP_ALL: u32 = 0x1000_0000;
/// The longest a write or read to Asprena may take before we give up on it.
const IO_TIMEOUT_MS: u32 = 500;
/// Idle polling interval while no UAC prompt is active (ms).
const IDLE_POLL_MS: u64 = 100;
const BACKGROUND_CLASS: &str = "$$$Secure UAP Background Window Class";

pub fn run() -> i32 {
    crate::log::open("helper");
    // Physical pixels everywhere, like Asprena (it is per-monitor aware too).
    unsafe {
        if let Err(e) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
            info!("SetProcessDpiAwarenessContext: {e}");
        }
    }
    if !sec::running_as_system() {
        info!("not running as SYSTEM; stopping");
        return 3;
    }
    let pid = unsafe { GetCurrentProcessId() };
    let Some(session) = sec::session_of(pid) else {
        info!("no session");
        return 4;
    };
    info!("helper {} started in session {session}", env!("CARGO_PKG_VERSION"));
    let sa = match Sa::new(PIPE_SDDL) {
        Ok(s) => s,
        Err(e) => {
            info!("security descriptor: {e}");
            return 5;
        }
    };
    let Some(id) = sec::random_id() else {
        info!("no random numbers");
        return 5;
    };
    let pipe = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(pipe_name(session, id)),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            MAX_MESSAGE as u32,
            MAX_MESSAGE as u32,
            0,
            Some(&sa.sa),
        )
    };
    if pipe == INVALID_HANDLE_VALUE || pipe.is_invalid() {
        info!("CreateNamedPipe: {}", windows::core::Error::from_thread());
        return 6;
    }
    if let Err(e) = sec::publish_pipe(session, id) {
        info!("could not publish the pipe name in HKLM (was the helper installed by Asprena?): {e}");
        return 7;
    }
    let Some(io) = Io::new(pipe) else {
        info!("CreateEvent failed");
        return 8;
    };
    loop {
        match io.connect() {
            Client::Here => {}
            Client::NoneCame => {
                info!("no Asprena for {} s; ending", IDLE_EXIT_MS / 1000);
                return IDLE_EXIT_CODE as i32;
            }
            Client::Failed => {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        }
        serve(&io, session);
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
        }
    }
}

/// The pipe with one event for its overlapped I/O. Every operation waits for
/// its own end (or cancels it) before returning, so the OVERLAPPED never
/// outlives the call.
struct Io {
    pipe: HANDLE,
    event: HANDLE,
}

enum Client {
    Here,
    /// Nobody connected for [`IDLE_EXIT_MS`].
    NoneCame,
    Failed,
}

enum Got {
    Nothing,
    Msg(ToHelper),
    Bad,
    Gone,
}

impl Io {
    fn new(pipe: HANDLE) -> Option<Self> {
        let event = unsafe { CreateEventW(None, true, false, None) }.ok()?;
        Some(Self { pipe, event })
    }

    fn overlapped(&self) -> OVERLAPPED {
        unsafe {
            let _ = ResetEvent(self.event);
        }
        OVERLAPPED { hEvent: self.event, ..Default::default() }
    }

    /// Waits for the operation started with `ov` (which returned `started`).
    /// On timeout it is cancelled. Returns the bytes moved.
    fn finish(&self, ov: &mut OVERLAPPED, started: windows::core::Result<()>, timeout: u32) -> windows::core::Result<u32> {
        if let Err(e) = started {
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(e);
            }
            if unsafe { WaitForSingleObject(self.event, timeout) } != WAIT_OBJECT_0 {
                unsafe {
                    let _ = CancelIoEx(self.pipe, Some(ov));
                }
                let mut n = 0u32;
                let _ = unsafe { GetOverlappedResult(self.pipe, ov, &mut n, true) };
                return Err(windows::core::Error::from(windows::Win32::Foundation::ERROR_TIMEOUT.to_hresult()));
            }
        }
        let mut n = 0u32;
        unsafe { GetOverlappedResult(self.pipe, ov, &mut n, true) }?;
        Ok(n)
    }

    /// Waits for the next Asprena, for at most [`IDLE_EXIT_MS`].
    fn connect(&self) -> Client {
        let mut ov = self.overlapped();
        let r = unsafe { ConnectNamedPipe(self.pipe, Some(&mut ov)) };
        if let Err(e) = &r {
            if e.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                return Client::Here;
            }
        }
        match self.finish(&mut ov, r, IDLE_EXIT_MS) {
            Ok(_) => Client::Here,
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_TIMEOUT.to_hresult() => Client::NoneCame,
            Err(e) => {
                info!("ConnectNamedPipe: {e}");
                Client::Failed
            }
        }
    }

    fn send(&self, m: &ToClient) -> bool {
        let b = m.encode();
        let mut ov = self.overlapped();
        let r = unsafe { WriteFile(self.pipe, Some(&b), None, Some(&mut ov)) };
        match self.finish(&mut ov, r, IO_TIMEOUT_MS) {
            Ok(n) => n as usize == b.len(),
            Err(e) => {
                info!("write to Asprena: {e}");
                false
            }
        }
    }

    fn poll(&self) -> Got {
        let mut avail = 0u32;
        if let Err(e) = unsafe { PeekNamedPipe(self.pipe, None, 0, None, Some(&mut avail), None) } {
            if e.code() != ERROR_BROKEN_PIPE.to_hresult() {
                info!("PeekNamedPipe: {e}");
            }
            return Got::Gone;
        }
        if avail == 0 {
            return Got::Nothing;
        }
        let mut buf = vec![0u8; MAX_MESSAGE];
        let mut ov = self.overlapped();
        let r = unsafe { ReadFile(self.pipe, Some(&mut buf), None, Some(&mut ov)) };
        match self.finish(&mut ov, r, IO_TIMEOUT_MS) {
            Ok(n) => match ToHelper::decode(&buf[..n as usize], std::mem::size_of::<INPUT>()) {
                Some(m) => Got::Msg(m),
                None => Got::Bad,
            },
            Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() => Got::Bad,
            Err(_) => Got::Gone,
        }
    }
}

impl Drop for Io {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

/// The identity of the pipe's caller (its impersonation token, which is the
/// connecting thread's own identity), if it is elevated at high integrity.
fn caller_sid_if_elevated(pipe: HANDLE) -> Option<String> {
    unsafe {
        ImpersonateNamedPipeClient(pipe).ok()?;
        let mut t = HANDLE::default();
        let ok = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut t).is_ok();
        if RevertToSelf().is_err() {
            // Never go on as someone else.
            info!("RevertToSelf failed; stopping");
            std::process::exit(9);
        }
        if !ok {
            return None;
        }
        let f = sec::token_facts(t);
        let _ = CloseHandle(t);
        f.may_drive().then_some(f.sid)
    }
}

/// Serves one connected Asprena until it leaves.
fn serve(io: &Io, session: u32) {
    let mut pid = 0u32;
    if unsafe { GetNamedPipeClientProcessId(io.pipe, &mut pid) }.is_err() {
        info!("client pid unknown");
        return;
    }
    if sec::session_of(pid) != Some(session) {
        info!("client {pid} is in another session; refused");
        return;
    }
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(p) => p,
        Err(e) => {
            info!("OpenProcess({pid}): {e}");
            return;
        }
    };
    let path = sec::image_path(process);
    let proc_facts = sec::process_token_facts(process);
    unsafe {
        let _ = CloseHandle(process);
    }
    let caller = caller_sid_if_elevated(io.pipe);
    // Only the elevated Asprena may drive the helper, and only it reads the
    // picture section (administrators only; see capture.rs).
    let elevated = matches!((caller, proc_facts), (Some(sid), Some(f)) if f.may_drive() && f.sid == sid);
    if !elevated {
        info!("client {pid} ({path}) is not elevated; refused");
        return;
    }
    // Hello within 3 s.
    let t = Instant::now();
    let hello = loop {
        match io.poll() {
            Got::Msg(m) => break Some(m),
            Got::Nothing if t.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(10)),
            _ => break None,
        }
    };
    match hello {
        Some(ToHelper::Hello { version }) if version == VERSION => {}
        other => {
            info!("client {pid}: bad hello {other:?}");
            let _ = io.send(&ToClient::Welcome { version: VERSION });
            return;
        }
    }
    if !io.send(&ToClient::Welcome { version: VERSION }) {
        return;
    }
    info!("client {pid} connected ({path})");

    let mut watch = Watch::new(session);
    let mut worker: Option<Worker> = None;
    let mut retry_at: Option<Instant> = None;
    // Whether Asprena was last told a prompt is up.
    let mut told_active = false;
    // Asprena's cursor setting (shown until it says otherwise).
    let mut show_cursor = true;
    'outer: loop {
        // Asprena's messages (bounded per tick so prompt detection cannot starve).
        for _ in 0..64 {
            match io.poll() {
                Got::Nothing => break,
                Got::Msg(ToHelper::Hello { .. }) => {}
                Got::Msg(ToHelper::Cursor { show }) => {
                    show_cursor = show;
                    if let Some(w) = &worker {
                        let _ = w.cmd.send(Cmd::Cursor(show));
                    }
                }
                Got::Msg(ToHelper::Move { x, y }) => {
                    if let Some(w) = &worker {
                        let _ = w.cmd.send(Cmd::Move(x, y));
                    }
                }
                Got::Msg(ToHelper::Inputs { count, raw }) => {
                    if let Some(w) = &worker {
                        if let Some(v) = checked_inputs(count, &raw) {
                            let _ = w.cmd.send(Cmd::Inputs(v));
                        }
                    }
                }
                Got::Bad => {
                    info!("client {pid}: malformed message; closing");
                    break 'outer;
                }
                Got::Gone => break 'outer,
            }
        }

        let up = watch.prompt_up();
        match (&worker, up) {
            (None, true) if retry_at.map(|t| Instant::now() >= t).unwrap_or(true) => {
                let w = Worker::start(session);
                let _ = w.cmd.send(Cmd::Cursor(show_cursor));
                worker = Some(w);
            }
            (Some(_), false) => {
                worker.take().unwrap().stop();
                retry_at = None;
                if told_active {
                    told_active = false;
                    if !io.send(&ToClient::Inactive) {
                        break;
                    }
                }
                info!("prompt closed");
            }
            _ => {}
        }

        // The worker's news.
        if let Some(w) = &mut worker {
            let mut ended = false;
            loop {
                match w.ev.try_recv() {
                    Ok(Ev::Active { rect, section, size }) => {
                        told_active = true;
                        if !io.send(&ToClient::Active { rect, section, size }) {
                            break 'outer;
                        }
                    }
                    Ok(Ev::Hidden) => {
                        if told_active {
                            told_active = false;
                            if !io.send(&ToClient::Inactive) {
                                break 'outer;
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                }
            }
            if ended {
                // Failed to attach or capture: tell Asprena and try again shortly.
                worker.take().unwrap().stop();
                if told_active {
                    told_active = false;
                    if !io.send(&ToClient::Inactive) {
                        break;
                    }
                }
                retry_at = Some(Instant::now() + Duration::from_secs(1));
            }
        }

        std::thread::sleep(if worker.is_some() { Duration::from_millis(4) } else { Duration::from_millis(IDLE_POLL_MS) });
    }
    if let Some(w) = worker.take() {
        w.stop();
    }
    info!("client {pid} left");
}

/// Mouse buttons and wheels, keys. Moves go through `Move` (clamped to the
/// prompt's monitor), so move and absolute flags are dropped here.
fn checked_inputs(count: u32, raw: &[u8]) -> Option<Vec<INPUT>> {
    let size = std::mem::size_of::<INPUT>();
    if raw.len() != count as usize * size {
        return None;
    }
    let allowed = MOUSEEVENTF_LEFTDOWN
        | MOUSEEVENTF_LEFTUP
        | MOUSEEVENTF_RIGHTDOWN
        | MOUSEEVENTF_RIGHTUP
        | MOUSEEVENTF_MIDDLEDOWN
        | MOUSEEVENTF_MIDDLEUP
        | MOUSEEVENTF_WHEEL
        | MOUSEEVENTF_HWHEEL;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let mut input: INPUT = unsafe { std::ptr::read_unaligned(raw[i * size..].as_ptr() as *const INPUT) };
        if input.r#type == INPUT_MOUSE {
            unsafe {
                let mi = &mut input.Anonymous.mi;
                mi.dwFlags = MOUSE_EVENT_FLAGS(mi.dwFlags.0 & allowed.0);
                mi.dx = 0;
                mi.dy = 0;
                mi.dwExtraInfo = 0;
                if mi.dwFlags.0 == 0 {
                    continue;
                }
            }
        } else if input.r#type == INPUT_KEYBOARD {
            input.Anonymous.ki.dwExtraInfo = 0;
        } else {
            return None;
        }
        out.push(input);
    }
    Some(out)
}

/// Is a UAC prompt up? The input desktop is "Winlogon" (the secure desktop)
/// and the real consent.exe runs in this session. Brief failures to read the
/// input desktop keep the last answer, then fail closed after 5 s.
struct Watch {
    session: u32,
    since: Option<Instant>,
    checked: Option<Instant>,
    unknown_since: Option<Instant>,
    up: bool,
}

impl Watch {
    fn new(session: u32) -> Self {
        Self { session, since: None, checked: None, unknown_since: None, up: false }
    }

    fn prompt_up(&mut self) -> bool {
        match input_desktop_is_winlogon() {
            None => {
                let first = *self.unknown_since.get_or_insert_with(Instant::now);
                if first.elapsed() > Duration::from_secs(5) {
                    // Fail closed (stop sending input) on sustained read failure;
                    // if reading recovers, the next check will detect the prompt
                    // and restart the worker.
                    self.since = None;
                    self.checked = None;
                    self.up = false;
                    return false;
                }
                return self.up;
            }
            Some(false) => {
                self.unknown_since = None;
                self.since = None;
                self.checked = None;
                self.up = false;
                return false;
            }
            Some(true) => {
                self.unknown_since = None;
            }
        }
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        // Often at first (consent.exe may start just after the switch), then calmly.
        let gap = if now - since < Duration::from_secs(2) { 50 } else { 250 };
        if self.checked.map(|t| now - t >= Duration::from_millis(gap)).unwrap_or(true) {
            self.checked = Some(now);
            self.up = !sec::consent_pids(self.session).is_empty();
        }
        self.up
    }
}

fn desktop_name(h: HDESK) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut need = 0u32;
    unsafe {
        GetUserObjectInformationW(
            HANDLE(h.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut _),
            (buf.len() * 2) as u32,
            Some(&mut need),
        )
        .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn is_winlogon_utf16(name: &[u16]) -> bool {
    const WANT: &[u8] = b"Winlogon";
    name.len() == WANT.len()
        && name
            .iter()
            .zip(WANT.iter())
            .all(|(&c, &w)| u8::try_from(c).is_ok_and(|b| b.eq_ignore_ascii_case(&w)))
}

fn input_desktop_is_winlogon() -> Option<bool> {
    unsafe {
        let h = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS).ok()?;
        let mut buf = [0u16; 128];
        let mut need = 0u32;
        let ok = GetUserObjectInformationW(
            HANDLE(h.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut _),
            (buf.len() * 2) as u32,
            Some(&mut need),
        )
        .is_ok();
        let _ = CloseDesktop(h);
        if !ok {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(is_winlogon_utf16(&buf[..n]))
    }
}

enum Cmd {
    /// Whether the cursor may be in the pictures.
    Cursor(bool),
    Move(i32, i32),
    Inputs(Vec<INPUT>),
    Stop,
}

enum Ev {
    Active { rect: [i32; 4], section: u64, size: u64 },
    /// Something other than the prompt is in front (lock screen,
    /// Ctrl+Alt+Del): no picture and no input until the prompt is back.
    Hidden,
}

/// The thread that sits on the secure desktop while a prompt is up. A new
/// thread each time: SetThreadDesktop needs a thread with no windows, and a
/// fresh one is the simplest way to be sure.
struct Worker {
    cmd: Sender<Cmd>,
    ev: Receiver<Ev>,
    join: JoinHandle<()>,
}

impl Worker {
    fn start(session: u32) -> Self {
        // Not bounded: a full queue would have to drop moves (the next click then lands at
        // an older place, on a UAC prompt) or releases, or stop this loop. Only the checked
        // Asprena can send here.
        let (cmd, cmd_rx) = mpsc::channel();
        let (ev_tx, ev) = mpsc::channel();
        let join = std::thread::spawn(move || work(session, cmd_rx, ev_tx));
        Self { cmd, ev, join }
    }

    fn stop(self) {
        let _ = self.cmd.send(Cmd::Stop);
        drop(self.ev);
        let _ = self.join.join();
    }
}

/// Attaches this thread to the input desktop, if it is the secure desktop.
/// Returns the desktop handle to close later (after moving off it).
fn attach() -> Option<HDESK> {
    unsafe {
        let h = match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_ACCESS_FLAGS(DESKTOP_ALL)) {
            Ok(h) => h,
            Err(e) => {
                info!("OpenInputDesktop: {e}");
                return None;
            }
        };
        let name = desktop_name(h);
        if !name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("Winlogon")) {
            info!("input desktop is {name:?}, not the secure desktop; not attaching");
            let _ = CloseDesktop(h);
            return None;
        }
        if let Err(e) = SetThreadDesktop(h) {
            info!("SetThreadDesktop: {e}");
            let _ = CloseDesktop(h);
            return None;
        }
        Some(h)
    }
}

struct Find<'a> {
    pids: &'a [u32],
    found: Option<RECT>,
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

unsafe extern "system" fn find_dialog(h: HWND, l: LPARAM) -> BOOL {
    let f = &mut *(l.0 as *mut Find);
    if !IsWindowVisible(h).as_bool() || !f.pids.contains(&pid_of(h)) {
        return true.into();
    }
    let mut buf = [0u16; 128];
    let n = GetClassNameW(h, &mut buf);
    if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == BACKGROUND_CLASS {
        return true.into();
    }
    let mut rc = RECT::default();
    if GetWindowRect(h, &mut rc).is_err() || rc.right - rc.left < 100 || rc.bottom - rc.top < 100 {
        return true.into();
    }
    // The full-screen dimmed background is consent.exe's too; the dialog is
    // the window that does not cover its whole monitor.
    let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(mon, &mut mi).as_bool() && !rect_eq(&rc, &mi.rcMonitor) {
        f.found = Some(mi.rcMonitor);
        return false.into();
    }
    true.into()
}

/// The monitor of consent.exe's dialog, once the dialog is there.
fn dialog_monitor(desk: HDESK, pids: &[u32]) -> Option<RECT> {
    let mut f = Find { pids, found: None };
    unsafe {
        let _ = EnumDesktopWindows(Some(desk), Some(find_dialog), LPARAM(&mut f as *mut _ as isize));
    }
    f.found
}

/// Whether the window in front belongs to consent.exe. No foreground window
/// (NULL) counts as no, so capture and input wait until consent.exe is in front.
fn prompt_in_front(pids: &[u32]) -> bool {
    let h = unsafe { GetForegroundWindow() };
    !h.0.is_null() && pids.contains(&pid_of(h))
}

fn work(session: u32, cmd: Receiver<Cmd>, ev: Sender<Ev>) {
    let original = unsafe { GetThreadDesktop(GetCurrentThreadId()) }.ok();
    let t0 = Instant::now();
    let Some(mut desk) = attach() else {
        return;
    };
    let mut devices = Devices::default();
    let mut cap: Option<Capture> = None;
    let mut pids: Vec<u32> = Vec::new();
    let mut want: Option<RECT> = None;
    let mut looked = Instant::now() - Duration::from_secs(1);
    let mut found_dialog = false;
    let mut in_front = false;
    let mut was_front = false;
    let mut prepared = false;
    let mut restarts = 0u32;
    let mut show_cursor = true;
    'run: loop {
        // Find consent.exe and its dialog's monitor: often until the prompt has come to
        // the front (nothing is for up to 0.3 s), then now and then (it may move to
        // another monitor).
        let gap = if found_dialog && was_front { 200 } else { 30 };
        if looked.elapsed() >= Duration::from_millis(gap) {
            looked = Instant::now();
            pids = sec::consent_pids(session);
            if pids.is_empty() {
                break;
            }
            if let Some(r) = dialog_monitor(desk, &pids) {
                if !found_dialog {
                    info!("dialog seen after {} ms", t0.elapsed().as_millis());
                }
                found_dialog = true;
                if cap.as_ref().is_some_and(|c| !rect_eq(&c.rect, &r)) {
                    info!("prompt is on another monitor; switching");
                    cap = None;
                }
                want = Some(r);
            }
            let front = prompt_in_front(&pids);
            was_front |= front;
            if front != in_front {
                in_front = front;
                if !front {
                    info!("something else is in front of the prompt; pausing");
                    cap = None;
                    if ev.send(Ev::Hidden).is_err() {
                        break;
                    }
                }
            }
        }
        // The dialog not found yet: after a while, show the primary monitor
        // (still only while consent.exe is in front).
        let ready = found_dialog || t0.elapsed() >= Duration::from_millis(1500);
        if ready && !in_front && !prepared {
            // The GPU gets ready while the prompt comes to the front; pictures wait for that.
            prepared = true;
            devices.prepare(want.as_ref());
        }
        if cap.is_none() && ready && in_front {
            match Capture::start(&mut devices, want.as_ref(), session) {
                Ok(mut c) => {
                    c.hide_cursor = !show_cursor;
                    let r = c.rect;
                    let (section, size) = c.section();
                    info!(
                        "capturing {}x{} at {},{} ({} ms after start)",
                        r.right - r.left,
                        r.bottom - r.top,
                        r.left,
                        r.top,
                        t0.elapsed().as_millis()
                    );
                    if ev.send(Ev::Active { rect: [r.left, r.top, r.right - r.left, r.bottom - r.top], section, size }).is_err() {
                        break;
                    }
                    cap = Some(c);
                }
                Err((e, lost)) => {
                    info!("capture start: {e}");
                    if lost.device {
                        devices = Devices::default();
                    }
                    restarts += 1;
                    if restarts > 5 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }

        loop {
            match cmd.try_recv() {
                Ok(Cmd::Cursor(show)) => {
                    show_cursor = show;
                    if let Some(c) = cap.as_mut() {
                        c.hide_cursor = !show;
                    }
                }
                Ok(Cmd::Move(x, y)) => {
                    // Only while the prompt itself is in front, checked just now.
                    if let Some(c) = cap.as_ref().filter(|_| prompt_in_front(&pids)) {
                        let r = c.rect;
                        let x = x.clamp(r.left, r.right - 1);
                        let y = y.clamp(r.top, r.bottom - 1);
                        unsafe {
                            let _ = SetCursorPos(x, y);
                        }
                    }
                }
                Ok(Cmd::Inputs(v)) => {
                    // Only to the prompt itself, checked just now.
                    if cap.is_some() && prompt_in_front(&pids) {
                        unsafe {
                            SendInput(&v, std::mem::size_of::<INPUT>() as i32);
                        }
                    }
                }
                Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => break 'run,
                Err(TryRecvError::Empty) => break,
            }
        }

        let Some(c) = cap.as_mut() else {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        };
        if c.lost() {
            // The desktop may have switched under us: attach to the input one
            // again, only if it is still the secure desktop.
            match attach() {
                Some(d) => unsafe {
                    let _ = CloseDesktop(desk);
                    desk = d;
                },
                None => break,
            }
        }
        if let Err(lost) = c.pump(Duration::from_millis(8)) {
            info!("capture ended: {} frames, {} errors; starting again", c.stats.0, c.stats.1);
            cap = None;
            if lost.device {
                devices = Devices::default();
            }
            restarts += 1;
            if restarts > 5 {
                break;
            }
        }
    }
    if let Some(c) = &cap {
        info!("capture ended: {} frames, {} errors", c.stats.0, c.stats.1);
    }
    drop(cap);
    drop(devices);
    unsafe {
        if let Some(o) = original {
            let _ = SetThreadDesktop(o);
        }
        let _ = CloseDesktop(desk);
    }
}

#[cfg(test)]
mod tests {
    use super::is_winlogon_utf16;

    #[test]
    fn winlogon_utf16_matches_ascii_case_insensitively() {
        let u16s = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert!(is_winlogon_utf16(&u16s("Winlogon")));
        assert!(is_winlogon_utf16(&u16s("winlogon")));
        assert!(is_winlogon_utf16(&u16s("WINLOGON")));
        assert!(!is_winlogon_utf16(&u16s("Default")));
        assert!(!is_winlogon_utf16(&u16s("Winlogon2")));
        assert!(!is_winlogon_utf16(&[]));
    }
}
