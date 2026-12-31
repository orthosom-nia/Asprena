//! The UAC panel: talks to the UAC helper (`asprena-uac.exe`, a Windows
//! service under Program Files, installed with admin mode: uac_setup.rs).
//!
//! While a UAC prompt is up on the secure desktop, Asprena's own capture
//! gets no new pictures and its input does not reach the prompt. The helper
//! (SYSTEM, in this session) captures that monitor into shared memory and
//! replays our pointer and keys there. Only an elevated Asprena (admin
//! mode) may connect; it starts the service when the helper is not there.
//! We find the helper's pipe through its admin-only registry key and only talk to it when the pipe
//! belongs to SYSTEM; the pictures come in a named section that must belong
//! to SYSTEM too. No handle values come from the helper.
//!
//! Nothing here blocks the main thread: pipe I/O is overlapped with short
//! time limits, and the answer to Hello is read on later ticks.
//!
//! The rest of the time this costs nothing (connected and idle), or one try a
//! minute (no helper installed).

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{fence, AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asprena_core::uac::{
    parse_id, pipe_name, pipe_value, section_name, Header, ToClient, ToHelper, EXE_NAME, INSTALL_DIR_NAME,
    MAX_MESSAGE, REG_KEY, VERSION,
};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_IO_PENDING, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL,
    WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows::Win32::Security::{IsWellKnownSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
    OPEN_EXISTING, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::Pipes::{
    GetNamedPipeServerProcessId, PeekNamedPipe, SetNamedPipeHandleState, PIPE_READMODE_MESSAGE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, QueryFullProcessImageNameW, ResetEvent, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_KEYBOARD, INPUT_MOUSE};

use crate::capture::CaptureFrame;

/// The connected pipe (0 when none), and whether a prompt is up. Read by the
/// input code in `platform`, which sends through the helper while active.
static PIPE: AtomicIsize = AtomicIsize::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// One pipe operation at a time, with this event (made once).
static IO: Mutex<isize> = Mutex::new(0);

const RETRY: Duration = Duration::from_secs(5);
/// After starting the service, once: the helper needs about 0.1 s.
const AFTER_START: Duration = Duration::from_millis(500);
/// No helper installed, or its service cannot be started.
const RETRY_MISSING: Duration = Duration::from_secs(60);
/// The longest one pipe write or read may take before it is cancelled.
const IO_TIMEOUT_MS: u32 = 50;
/// READ_CONTROL, to read who owns the section.
const READ_CONTROL: u32 = 0x0002_0000;

/// True while a UAC prompt is up and the helper takes our input.
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst) && PIPE.load(Ordering::SeqCst) != 0
}

/// Runs one overlapped operation on the pipe and waits for it at most
/// [`IO_TIMEOUT_MS`] (cancelling it after that). Returns the bytes moved.
fn pipe_io(f: impl FnOnce(HANDLE, &mut OVERLAPPED) -> windows::core::Result<()>) -> Option<u32> {
    let mut ev = IO.lock().unwrap_or_else(|e| e.into_inner());
    let raw = PIPE.load(Ordering::SeqCst);
    if raw == 0 {
        return None;
    }
    if *ev == 0 {
        *ev = unsafe { CreateEventW(None, true, false, None) }.ok()?.0 as isize;
    }
    let event = HANDLE(*ev as *mut c_void);
    let h = HANDLE(raw as *mut c_void);
    unsafe {
        let _ = ResetEvent(event);
        let mut ov = OVERLAPPED { hEvent: event, ..Default::default() };
        if let Err(e) = f(h, &mut ov) {
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                return None;
            }
            if WaitForSingleObject(event, IO_TIMEOUT_MS) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(h, Some(&ov));
                let mut n = 0u32;
                let _ = GetOverlappedResult(h, &ov, &mut n, true);
                return None;
            }
        }
        let mut n = 0u32;
        GetOverlappedResult(h, &ov, &mut n, true).ok()?;
        Some(n)
    }
}

fn write(msg: &ToHelper) -> bool {
    let b = msg.encode();
    pipe_io(|h, ov| unsafe { WriteFile(h, Some(&b), None, Some(ov)) }) == Some(b.len() as u32)
}

/// Moves the cursor on the secure desktop. False when no prompt is up (the
/// caller moves it as usual).
pub fn route_move(x: i32, y: i32) -> bool {
    is_active() && write(&ToHelper::Move { x, y })
}

/// Sends mouse buttons, wheel and keys to the secure desktop. Returns `false`
/// when no prompt is up, `inputs` is empty, or nothing could be sent. Stops on
/// the first failed chunk and returns `true` once any chunk is sent so the
/// caller never replays the batch onto the normal desktop (losing the tail is
/// safer than duplicating inputs). Only Asprena's own pointer and keyboard come
/// here; keys from plugins are dropped while a prompt is up (see
/// `App::send_plugin_keys`).
pub fn route_inputs(inputs: &[INPUT]) -> bool {
    if !is_active() || inputs.is_empty() {
        return false;
    }
    let mut sent_any = false;
    for chunk in inputs.chunks(asprena_core::uac::MAX_INPUTS as usize) {
        let raw: Vec<u8> = chunk.iter().flat_map(input_bytes).collect();
        if !write(&ToHelper::Inputs { count: chunk.len() as u32, raw }) {
            break;
        }
        sent_any = true;
    }
    sent_any
}

/// One INPUT as the bytes of the Windows struct (x64 layout, 40 bytes), field
/// by field: copying the struct's memory would send its padding and the unused
/// part of the union, which are uninitialized.
fn input_bytes(i: &INPUT) -> [u8; 40] {
    const _: () = assert!(std::mem::size_of::<INPUT>() == 40);
    let mut b = [0u8; 40];
    b[0..4].copy_from_slice(&i.r#type.0.to_le_bytes());
    unsafe {
        if i.r#type == INPUT_KEYBOARD {
            let k = i.Anonymous.ki;
            b[8..10].copy_from_slice(&k.wVk.0.to_le_bytes());
            b[10..12].copy_from_slice(&k.wScan.to_le_bytes());
            b[12..16].copy_from_slice(&k.dwFlags.0.to_le_bytes());
            b[16..20].copy_from_slice(&k.time.to_le_bytes());
            b[24..32].copy_from_slice(&(k.dwExtraInfo as u64).to_le_bytes());
        } else if i.r#type == INPUT_MOUSE {
            let m = i.Anonymous.mi;
            b[8..12].copy_from_slice(&m.dx.to_le_bytes());
            b[12..16].copy_from_slice(&m.dy.to_le_bytes());
            b[16..20].copy_from_slice(&m.mouseData.to_le_bytes());
            b[20..24].copy_from_slice(&m.dwFlags.0.to_le_bytes());
            b[24..28].copy_from_slice(&m.time.to_le_bytes());
            b[32..40].copy_from_slice(&(m.dwExtraInfo as u64).to_le_bytes());
        }
    }
    b
}

/// Whether the kernel object behind `h` belongs to LocalSystem. Only SYSTEM
/// (or an administrator, who could do anything anyway) can make an object
/// that SYSTEM owns, so a program running as the user cannot fake this.
fn owned_by_system(h: HANDLE) -> bool {
    unsafe {
        let mut owner = PSID::default();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let r = GetSecurityInfo(h, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, Some(&mut sd));
        if r != ERROR_SUCCESS {
            return false;
        }
        let ok = !owner.0.is_null() && IsWellKnownSid(owner, WinLocalSystemSid).as_bool();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        ok
    }
}

/// The random part of this session's pipe name, from HKLM.
fn published_id(session: u32) -> Option<u64> {
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(REG_KEY),
            &HSTRING::from(pipe_value(session)),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    parse_id(&String::from_utf16_lossy(&buf[..n]))
}

/// What changed this tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UacEvent {
    /// A prompt is up on the monitor at (left, top, width, height).
    Shown([i32; 4]),
    Hidden,
}

struct View {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    size: u64,
}

impl View {
    /// Opens the helper's section by name (read only) and checks it belongs to SYSTEM.
    fn open(session: u32, id: u64, size: u64) -> Option<Self> {
        // At least the header, and not more than an 8K screen.
        if id == 0 || size < Header::BYTES as u64 || size > Header::section_size(7680, 4320) {
            return None;
        }
        let handle = unsafe {
            OpenFileMappingW(FILE_MAP_READ.0 | READ_CONTROL, false, &HSTRING::from(section_name(session, id)))
        }
        .ok()?;
        let close = || unsafe {
            let _ = CloseHandle(handle);
        };
        if !owned_by_system(handle) {
            log::warn!("uac: the picture's shared memory does not belong to SYSTEM; ignored");
            close();
            return None;
        }
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, size as usize) };
        if view.Value.is_null() {
            close();
            return None;
        }
        Some(Self { handle, view, size })
    }

    /// The picture, if a whole one is there and it is not `last`.
    fn read(&self, last: u64) -> Option<(u64, CaptureFrame)> {
        let base = self.view.Value as *const u8;
        let seq = unsafe { &*(base.add(Header::SEQ) as *const AtomicU64) };
        let s1 = seq.load(Ordering::SeqCst);
        if s1 == 0 || s1 % 2 == 1 || s1 == last {
            return None;
        }
        fence(Ordering::SeqCst);
        let (w, h, stride) = unsafe {
            (
                std::ptr::read_unaligned(base.add(Header::WIDTH) as *const u32),
                std::ptr::read_unaligned(base.add(Header::HEIGHT) as *const u32),
                std::ptr::read_unaligned(base.add(Header::STRIDE) as *const u32),
            )
        };
        // `fits` keeps every side at most MAX_SIDE and the rows inside the
        // section, so the sizes below cannot wrap.
        if !(Header { seq: s1, width: w, height: h, stride }).fits(self.size) {
            return None;
        }
        let (w, h, stride) = (w as usize, h as usize, stride as usize);
        let row_bytes = w.checked_mul(4)?;
        // BGRA in the section, RGBA for the renderer.
        let mut pixels = vec![0u8; row_bytes.checked_mul(h)?];
        unsafe {
            let src = base.add(Header::BYTES);
            for y in 0..h {
                let row = std::slice::from_raw_parts(src.add(y * stride), row_bytes);
                let dst = &mut pixels[y * row_bytes..(y + 1) * row_bytes];
                for (d, s) in dst.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
        }
        fence(Ordering::SeqCst);
        if seq.load(Ordering::SeqCst) != s1 {
            return None; // Written while we read: take the next one.
        }
        Some((s1, CaptureFrame::Cpu { width: w as u32, height: h as u32, pixels: Arc::new(pixels), bgra: false }))
    }
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Where the helper must be installed: `<Program Files>\Asprena UAC\asprena-uac.exe`.
fn helper_path() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const c_void));
        Some(PathBuf::from(s?).join(INSTALL_DIR_NAME).join(EXE_NAME))
    }
}

fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}

fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Where the connection is.
enum Conn {
    None,
    /// Hello sent; Welcome expected before `deadline`.
    Hello { deadline: Instant },
    Ready,
}

pub struct UacClient {
    /// Admin mode is on and SteamVR connected.
    wanted: bool,
    elevated: bool,
    session: u32,
    expected: Option<PathBuf>,
    next_try: Instant,
    conn: Conn,
    /// Starting the service (on a thread: it can take a while).
    starting: Option<std::thread::JoinHandle<anyhow::Result<bool>>>,
    /// The next try after a start comes soon (once for each connection).
    soon: bool,
    view: Option<View>,
    rect: Option<[i32; 4]>,
    last_seq: u64,
    /// Said once in the log why we did not connect.
    told: Option<String>,
    /// The "show the mouse cursor" capture setting, and what the helper was
    /// last told (None: not yet on this connection).
    show_cursor: bool,
    sent_cursor: Option<bool>,
}

impl UacClient {
    /// Used only when Asprena runs elevated.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let elevated = crate::elevation::is_elevated();
        let session = session_of(std::process::id()).unwrap_or(u32::MAX);
        if !elevated {
            log::info!("uac: not running as admin, so no UAC panel (the UAC helper takes only admin mode)");
        }
        Self {
            wanted: false,
            elevated,
            session,
            expected: helper_path(),
            next_try: Instant::now(),
            conn: Conn::None,
            starting: None,
            soon: true,
            view: None,
            rect: None,
            last_seq: 0,
            told: None,
            show_cursor: false,
            sent_cursor: None,
        }
    }

    fn enabled(&self) -> bool {
        self.wanted && self.elevated && self.session != u32::MAX && std::env::var_os("ASPRENA_NO_UAC").is_none()
    }

    /// Turns the UAC panel on or off (admin mode or SteamVR came or went).
    pub fn set_wanted(&mut self, on: bool) -> Vec<UacEvent> {
        let mut out = Vec::new();
        if on == self.wanted {
            return out;
        }
        self.wanted = on;
        if !self.enabled() && self.connected() {
            log::info!("uac: turned off");
            self.disconnect();
            if self.rect.take().is_some() {
                out.push(UacEvent::Hidden);
            }
        }
        self.next_try = Instant::now();
        out
    }

    /// The helper was installed or updated: tries it at once.
    pub fn helper_changed(&mut self) {
        self.next_try = Instant::now();
        self.soon = true;
        self.told = None;
    }

    /// Starts the helper's service; [`Self::tick`] reads how it went. Only for the
    /// user at the console: the service serves nobody else.
    fn start_helper(&mut self) {
        if unsafe { WTSGetActiveConsoleSessionId() } == self.session {
            self.starting = Some(std::thread::spawn(crate::uac_setup::start));
        }
    }

    /// Whether the start of the service is still under way.
    fn still_starting(&mut self) -> bool {
        let Some(job) = self.starting.take_if(|j| j.is_finished()) else { return self.starting.is_some() };
        let wait = match job.join() {
            Ok(Ok(true)) if std::mem::take(&mut self.soon) => AFTER_START,
            Ok(Ok(true)) => RETRY,
            Ok(Ok(false)) => {
                self.tell("the UAC helper is not installed".into());
                RETRY_MISSING
            }
            Ok(Err(e)) => {
                self.tell(format!("the UAC helper could not be started: {e:#}"));
                RETRY_MISSING
            }
            Err(_) => RETRY_MISSING,
        };
        self.next_try = Instant::now() + wait;
        false
    }

    /// Whether the mouse cursor shows in the prompt's pictures (the capture
    /// setting, as for every other panel). Passed on to the helper.
    pub fn set_cursor(&mut self, show: bool) {
        self.show_cursor = show;
    }

    /// The prompt's monitor while one is up.
    pub fn active_rect(&self) -> Option<[i32; 4]> {
        self.rect
    }

    pub fn connected(&self) -> bool {
        PIPE.load(Ordering::SeqCst) != 0
    }

    fn tell(&mut self, why: String) {
        if self.told.as_deref() != Some(why.as_str()) {
            log::info!("uac: {why}");
            self.told = Some(why);
        }
    }

    /// Opens the pipe and sends Hello; the answer is read on later ticks.
    fn connect(&mut self) {
        let Some(id) = published_id(self.session) else {
            self.start_helper();
            return;
        };
        let name = pipe_name(self.session, id);
        let flags = FILE_FLAGS_AND_ATTRIBUTES(SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0 | FILE_FLAG_OVERLAPPED.0);
        let h = match unsafe {
            CreateFileW(
                &HSTRING::from(name.as_str()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => {
                self.start_helper();
                return;
            }
        };
        let close = |h: HANDLE| unsafe {
            let _ = CloseHandle(h);
        };
        // The pipe must belong to SYSTEM; as a second check, its server must
        // be the installed helper in this session.
        let mut pid = 0u32;
        let server = unsafe { GetNamedPipeServerProcessId(h, &mut pid) }.ok().and_then(|_| image_path(pid));
        let ok_path = match (&server, &self.expected) {
            (Some(s), Some(e)) => s.eq_ignore_ascii_case(&e.to_string_lossy()),
            _ => false,
        };
        if !owned_by_system(h) || !ok_path || session_of(pid) != Some(self.session) {
            log::warn!("uac: pipe {name} is served by {server:?} (pid {pid}), not the installed helper; ignored");
            close(h);
            return;
        }
        let mode = PIPE_READMODE_MESSAGE;
        if unsafe { SetNamedPipeHandleState(h, Some(&mode), None, None) }.is_err() {
            close(h);
            return;
        }
        PIPE.store(h.0 as isize, Ordering::SeqCst);
        if !write(&ToHelper::Hello { version: VERSION }) {
            self.disconnect();
            return;
        }
        self.conn = Conn::Hello { deadline: Instant::now() + Duration::from_secs(2) };
    }

    fn disconnect(&mut self) {
        let raw = {
            // Not while a write is under way on another thread.
            let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
            ACTIVE.store(false, Ordering::SeqCst);
            PIPE.swap(0, Ordering::SeqCst)
        };
        if raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(raw as *mut c_void));
            }
        }
        self.conn = Conn::None;
        self.sent_cursor = None;
        self.view = None;
        self.next_try = Instant::now() + RETRY;
    }

    /// One message if there is one. Err when the pipe is gone or garbled.
    fn read_one(&self) -> Result<Option<ToClient>, ()> {
        let raw = PIPE.load(Ordering::SeqCst);
        if raw == 0 {
            return Err(());
        }
        let mut avail = 0u32;
        unsafe { PeekNamedPipe(HANDLE(raw as *mut c_void), None, 0, None, Some(&mut avail), None) }.map_err(|_| ())?;
        if avail == 0 {
            return Ok(None);
        }
        let mut buf = vec![0u8; MAX_MESSAGE];
        let n = pipe_io(|h, ov| unsafe { ReadFile(h, Some(&mut buf), None, Some(ov)) }).ok_or(())?;
        ToClient::decode(&buf[..n as usize]).map(Some).ok_or(())
    }

    /// Call every tick. Connects when due and reads the helper's news.
    pub fn tick(&mut self) -> Vec<UacEvent> {
        let mut out = Vec::new();
        if !self.enabled() {
            return out;
        }
        if !self.connected() {
            if !self.still_starting() && Instant::now() >= self.next_try {
                self.next_try = Instant::now() + RETRY;
                self.connect();
            }
            return out;
        }
        if let Conn::Hello { deadline } = self.conn {
            match self.read_one() {
                Ok(Some(ToClient::Welcome { version })) if version == VERSION => {
                    log::info!("uac: connected to the UAC helper");
                    self.told = None;
                    self.soon = true;
                    self.conn = Conn::Ready;
                }
                Ok(Some(other)) => {
                    self.tell(format!("helper answered {other:?} (want protocol {VERSION}); not used"));
                    self.disconnect();
                    self.next_try = Instant::now() + Duration::from_secs(60);
                }
                Ok(None) if Instant::now() < deadline => {}
                _ => {
                    self.tell("helper did not answer".into());
                    self.disconnect();
                }
            }
            return out;
        }
        if self.sent_cursor != Some(self.show_cursor) && write(&ToHelper::Cursor { show: self.show_cursor }) {
            self.sent_cursor = Some(self.show_cursor);
        }
        for _ in 0..64 {
            match self.read_one() {
                Ok(None) => break,
                Ok(Some(ToClient::Active { rect, section, size })) => {
                    self.view = View::open(self.session, section, size);
                    self.last_seq = 0;
                    if self.view.is_some() {
                        self.rect = Some(rect);
                        ACTIVE.store(true, Ordering::SeqCst);
                        log::info!("uac: prompt up on monitor {rect:?}");
                        out.push(UacEvent::Shown(rect));
                    } else {
                        log::warn!("uac: could not open the helper's picture");
                        ACTIVE.store(false, Ordering::SeqCst);
                        if self.rect.take().is_some() {
                            out.push(UacEvent::Hidden);
                        }
                    }
                }
                Ok(Some(ToClient::Inactive)) => {
                    self.view = None;
                    ACTIVE.store(false, Ordering::SeqCst);
                    if self.rect.take().is_some() {
                        log::info!("uac: prompt closed");
                        out.push(UacEvent::Hidden);
                    }
                }
                Ok(Some(ToClient::Welcome { .. })) => {}
                Err(()) => {
                    log::info!("uac: helper connection closed");
                    self.disconnect();
                    if self.rect.take().is_some() {
                        out.push(UacEvent::Hidden);
                    }
                    break;
                }
            }
        }
        out
    }

    /// The newest picture of the prompt's monitor, when there is a new one.
    pub fn take_frame(&mut self) -> Option<CaptureFrame> {
        let (seq, frame) = self.view.as_ref()?.read(self.last_seq)?;
        self.last_seq = seq;
        Some(frame)
    }
}

impl Drop for UacClient {
    fn drop(&mut self) {
        self.disconnect();
    }
}
