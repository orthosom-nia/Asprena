use std::ffi::{c_void, OsStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::App;
use asprena_core::config::CaptureSource;

static APP_PTR: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());
/// "TaskbarCreated": Explorer restarted, so the tray icon has to be added again.
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

const WM_TRAY: u32 = WM_APP + 1;
/// Timer that keeps the app running while Windows moves or resizes the
/// window: that drag runs its own message loop, so `run_message_loop` stops
/// and, with it, VR input, so the injected mouse button is never released.
const TICK_TIMER: usize = 1;
/// `dwExtraInfo` on the mouse input Asprena injects, so the window can tell a
/// click that came from VR from one made with the real mouse.
const INJECTED_MARK: usize = 0x4153_5052; // "ASPR"

/// A window message for the app, kept for later when the app is in use further up the
/// stack (a Win32 call inside `tick` or a handler sends this window a message, or a
/// menu runs its own message loop): the app is only ever used through one `&mut`.
enum Event {
    Paint,
    Minimize,
    Resize(u32, u32),
    MouseMove(i32, i32),
    MouseButton(u8, bool),
    Scroll(f32),
    Key(u16, bool),
    Char(char),
    Close,
    Tray(usize),
    /// Explorer restarted: the tray icon is added again.
    TrayLost,
}

fn apply(app: &mut App, ev: Event) {
    match ev {
        Event::Paint => app.on_paint(),
        Event::Minimize => app.on_minimize(),
        Event::Resize(w, h) => app.on_resize(w, h),
        Event::MouseMove(x, y) => app.on_mouse_move(x, y),
        Event::MouseButton(b, down) => app.on_mouse_button(b, down),
        Event::Scroll(d) => app.on_scroll(d),
        Event::Key(vk, down) => app.on_key(vk, down),
        Event::Char(c) => app.on_char(c),
        Event::Close => app.on_close(),
        Event::Tray(cmd) => app.on_tray_command(cmd),
        Event::TrayLost => {
            let tray = &mut app.platform_mut().tray;
            tray.present = false;
            let tip = tray.tip.clone();
            if let Err(e) = tray.add(&tip) {
                log::warn!("tray icon: {e:#}");
            }
        }
    }
}

/// Runs `f` with the app, unless it is already in use on this thread (then None).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let ptr = APP_PTR.load(Ordering::SeqCst);
    if ptr.is_null() || APP_BUSY.with(|b| b.replace(true)) {
        return None;
    }
    struct Free;
    impl Drop for Free {
        fn drop(&mut self) {
            APP_BUSY.with(|b| b.set(false));
        }
    }
    let _free = Free;
    // The only `&mut App` while it lives (APP_BUSY).
    Some(f(unsafe { &mut *ptr }))
}

/// Messages that came while the app was in use.
fn apply_queued(app: &mut App) {
    while let Some(ev) = QUEUED.with(|q| q.borrow_mut().pop_front()) {
        apply(app, ev);
    }
}

/// Handles `ev` now, or once the app is no longer in use.
fn deliver(ev: Event) {
    if APP_PTR.load(Ordering::SeqCst).is_null() {
        return;
    }
    if APP_BUSY.with(|b| b.get()) {
        QUEUED.with(|q| q.borrow_mut().push_back(ev));
        return;
    }
    with_app(|app| {
        apply(app, ev);
        apply_queued(app);
    });
}

/// One app frame (skipped when the app is in use further up the stack).
fn tick_now() {
    with_app(|app| {
        apply_queued(app);
        app.tick();
        apply_queued(app);
    });
}
/// The tray menu's "Open Asprena" (and a double click on the icon).
const MENU_SHOW: usize = 100;
/// Opens the window too. Not in the menu any more, but a second copy of
/// Asprena posts it to the running one (`show_running_instance`): keep it.
const MENU_SETTINGS: usize = 101;
/// The tray menu's "Quit"; other copies (install, update) post it too.
const MENU_QUIT: usize = 107;

thread_local! {
    /// Last left click on the tray icon (double click detection).
    static LAST_TRAY_CLICK: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// The app is in use (`with_app`).
    static APP_BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Caption button (minimize / maximize / close) pressed by an injected
    /// click on this window, waiting for the button to come up over it.
    static CAPTION_PRESS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// An injected right button is down on this window's frame.
    static FRAME_RIGHT_PRESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The high half of a surrogate pair from WM_CHAR, waiting for its low
    /// half in the next message (non-BMP characters arrive as two WM_CHARs).
    static HIGH_SURROGATE: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
    /// Messages for the app that came while it was in use.
    static QUEUED: std::cell::RefCell<std::collections::VecDeque<Event>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

pub struct Platform {
    hwnd: HWND,
    width: u32,
    height: u32,
    visible: bool,
    pub clipboard: Option<String>,
    tray: Tray,
    audio: Audio,
}

/// An icon and whether Asprena owns it: LoadImageW icons are destroyed on
/// drop, the shared LoadIconW fallback must not be.
struct OwnedIcon {
    handle: HICON,
    owned: bool,
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if self.owned {
            unsafe {
                let _ = DestroyIcon(self.handle);
            }
        }
    }
}

struct Tray {
    hwnd: HWND,
    /// Hidden window that owns the tray menu. The menu's owner has to be
    /// the foreground window, and using the main window for that brought it
    /// to the front on every right click.
    menu_owner: HWND,
    /// Drawn for the size the tray shows, not the window's icon scaled down.
    icon: OwnedIcon,
    /// The window's large icon, kept only so its drop frees it with the tray.
    #[allow(dead_code)]
    big: OwnedIcon,
    present: bool,
    tip: String,
}

impl Tray {
    fn new(hwnd: HWND, tooltip: &str, assets: &Path) -> Result<Self> {
        let path = assets.join("icons").join("asprena.ico");
        let load = |size| -> Result<OwnedIcon> {
            if let Some(handle) = load_icon(&path, unsafe { GetSystemMetrics(size) }) {
                return Ok(OwnedIcon { handle, owned: true });
            }
            let handle =
                unsafe { LoadIconW(None, IDI_APPLICATION).ok() }.ok_or_else(|| anyhow!("no icon"))?;
            Ok(OwnedIcon { handle, owned: false })
        };
        // One at a time: if the second load fails, the first icon's drop frees it.
        let icon = load(SM_CXSMICON)?;
        let big = load(SM_CXICON)?;
        for (which, icon) in [(ICON_SMALL, icon.handle), (ICON_BIG, big.handle)] {
            unsafe {
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
        let menu_owner = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Asprena tray menu"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap_or(hwnd)
        };
        let mut tray = Self {
            hwnd,
            menu_owner,
            icon,
            big,
            present: false,
            tip: tooltip.to_string(),
        };
        tray.add(tooltip)?;
        Ok(tray)
    }

    fn add(&mut self, tooltip: &str) -> Result<()> {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.icon.handle;
        set_tip(&mut nid, tooltip);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if !ok.as_bool() {
            return Err(anyhow!("Shell_NotifyIconW(NIM_ADD) failed"));
        }
        self.present = true;
        Ok(())
    }

    fn set_tooltip(&mut self, text: &str) {
        // Asked for often; Windows only needs to hear of a change.
        if self.tip == text {
            return;
        }
        self.tip = text.to_string();
        if !self.present {
            return;
        }
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_TIP;
        set_tip(&mut nid, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// `labels`: "Open Asprena" and "Quit", in the UI language (built on
    /// each right click, so a language change shows at once).
    fn menu(menu_owner: HWND, labels: [&str; 2]) -> Option<usize> {
        let [open, quit] = labels.map(|s| windows::core::HSTRING::from(s));
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, PCWSTR(open.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, PCWSTR(quit.as_ptr()));
            // Bold: what a double click on the icon does.
            let _ = SetMenuDefaultItem(menu, MENU_SHOW as u32, 0);
            let mut pt = windows::Win32::Foundation::POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(menu_owner);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                Some(0),
                menu_owner,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(menu_owner), WM_NULL, WPARAM(0), LPARAM(0));
            if cmd.0 == 0 {
                None
            } else {
                Some(cmd.0 as usize)
            }
        }
    }

    fn remove(&mut self) {
        if !self.present {
            return;
        }
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.present = false;
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        // The menu owner is a hidden top-level window of its own, unless
        // creating it failed and the main window stands in for it.
        if self.menu_owner != self.hwnd && !self.menu_owner.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.menu_owner);
            }
        }
        // The icons are freed by their own drops, after this.
    }
}

fn load_icon(path: &Path, size: i32) -> Option<HICON> {
    if !path.exists() {
        return None;
    }
    let w = to_wide(path.as_os_str()).ok()?;
    unsafe {
        LoadImageW(
            None,
            PCWSTR(w.as_ptr()),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        )
        .ok()
        .map(|h| HICON(h.0))
    }
}

/// The first `max` UTF-16 units of `text`, without leaving half of a
/// surrogate pair at the cut.
fn tip_units(text: &str, max: usize) -> Vec<u16> {
    let mut wide: Vec<u16> = text.encode_utf16().take(max).collect();
    if wide.last().is_some_and(|&u| (0xD800..=0xDBFF).contains(&u)) {
        wide.pop();
    }
    wide
}

fn set_tip(nid: &mut NOTIFYICONDATAW, text: &str) {
    let wide = tip_units(text, nid.szTip.len() - 1);
    nid.szTip[..wide.len()].copy_from_slice(&wide);
    nid.szTip[wide.len()] = 0;
}

/// Short UI sounds through a small pool of waveOut voices, so sounds overlap
/// instead of cutting each other off (PlaySound stops the previous sound,
/// which swallowed key clicks when typing fast).
struct Audio {
    assets: PathBuf,
    clips: std::cell::RefCell<std::collections::HashMap<String, Option<std::rc::Rc<Clip>>>>,
    voices: std::cell::RefCell<Vec<Voice>>,
}

struct Clip {
    format: windows::Win32::Media::Audio::WAVEFORMATEX,
    /// 16-bit PCM samples.
    samples: Vec<i16>,
}

struct Voice {
    handle: windows::Win32::Media::Audio::HWAVEOUT,
    rate: u32,
    channels: u16,
    // Boxed: waveOut keeps pointers to the header and buffer while playing.
    hdr: Box<windows::Win32::Media::Audio::WAVEHDR>,
    buf: Vec<i16>,
    started: Instant,
}

const MAX_VOICES: usize = 8;

impl Voice {
    fn flags(&self) -> u32 {
        // waveOut sets WHDR_DONE from its own thread: read the flags fresh each time.
        // WAVEHDR is packed, so the field may be unaligned: read it as bytes.
        let bytes = unsafe {
            std::ptr::read_volatile(std::ptr::addr_of!(self.hdr.dwFlags).cast::<[u8; 4]>())
        };
        u32::from_ne_bytes(bytes)
    }

    fn busy(&self) -> bool {
        use windows::Win32::Media::Audio::{WHDR_DONE, WHDR_PREPARED};
        let flags = self.flags();
        flags & WHDR_PREPARED != 0 && flags & WHDR_DONE == 0
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        use windows::Win32::Media::Audio::*;
        unsafe {
            waveOutReset(self.handle);
            waveOutUnprepareHeader(
                self.handle,
                &mut *self.hdr,
                std::mem::size_of::<WAVEHDR>() as u32,
            );
            waveOutClose(self.handle);
        }
    }
}

/// Reads a PCM 16-bit WAV file.
fn load_wav(path: &Path) -> Option<Clip> {
    use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
    // Effect sounds are short; a huge file is not read whole into memory.
    if std::fs::metadata(path).ok()?.len() > 10 * 1024 * 1024 {
        log::warn!("sound file too large (over 10 MB): {}", path.display());
        return None;
    }
    let data = std::fs::read(path).ok()?;
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let mut fmt: Option<(u16, u32)> = None;
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let len = u32_at(pos + 4) as usize;
        let body = pos + 8;
        let end = (body + len).min(data.len());
        // A cut-off file: the fmt fields must be inside it.
        if id == b"fmt " && len >= 16 && body + 16 <= data.len() {
            if u16_at(body) != WAVE_FORMAT_PCM as u16 || u16_at(body + 14) != 16 {
                return None;
            }
            fmt = Some((u16_at(body + 2), u32_at(body + 4)));
        } else if id == b"data" {
            let (channels, rate) = fmt?;
            // A damaged header must not overflow the format fields below
            // (the caller falls back to PlaySoundW on None).
            if channels == 0 || rate == 0 {
                return None;
            }
            let block_align = channels.checked_mul(2)?;
            let avg_bytes_per_sec = rate.checked_mul(block_align as u32)?;
            let samples = data[body..end]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: avg_bytes_per_sec,
                nBlockAlign: block_align,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            return Some(Clip { format, samples });
        }
        pos = body + len + (len & 1);
    }
    None
}

impl Audio {
    fn new(assets: &Path) -> Self {
        Self {
            assets: assets.to_path_buf(),
            clips: Default::default(),
            voices: Default::default(),
        }
    }

    fn clip(&self, path: &Path) -> Option<std::rc::Rc<Clip>> {
        let key = path.to_string_lossy().to_string();
        self.clips
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| load_wav(path).map(std::rc::Rc::new))
            .clone()
    }

    /// Plays on a free voice (opening one if needed, or reusing the oldest).
    fn mix(&self, clip: &Clip, volume: f32) -> bool {
        use windows::Win32::Media::Audio::*;
        let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
        let f = &clip.format;
        let mut voices = self.voices.borrow_mut();
        let same = |v: &Voice| v.rate == f.nSamplesPerSec && v.channels == f.nChannels;
        let idx = match voices.iter().position(|v| same(v) && !v.busy()) {
            Some(i) => i,
            None => {
                if voices.len() >= MAX_VOICES {
                    // Drop the oldest voice to make room.
                    let oldest = (0..voices.len())
                        .min_by_key(|&i| voices[i].started)
                        .unwrap_or(0);
                    voices.remove(oldest);
                }
                let mut handle = HWAVEOUT::default();
                let r = unsafe { waveOutOpen(Some(&mut handle), WAVE_MAPPER, f, None, None, CALLBACK_NULL) };
                if r != 0 {
                    return false;
                }
                voices.push(Voice {
                    handle,
                    rate: f.nSamplesPerSec,
                    channels: f.nChannels,
                    hdr: Box::new(WAVEHDR::default()),
                    buf: Vec::new(),
                    started: Instant::now(),
                });
                voices.len() - 1
            }
        };
        let v = &mut voices[idx];
        if v.flags() & WHDR_PREPARED != 0 {
            unsafe {
                waveOutUnprepareHeader(v.handle, &mut *v.hdr, hdr_size);
            }
        }
        let gain = volume.clamp(0.0, 1.0);
        v.buf.clear();
        v.buf
            .extend(clip.samples.iter().map(|&s| (s as f32 * gain) as i16));
        *v.hdr = WAVEHDR {
            lpData: windows::core::PSTR(v.buf.as_mut_ptr() as *mut u8),
            dwBufferLength: (v.buf.len() * 2) as u32,
            ..Default::default()
        };
        v.started = Instant::now();
        let failed_unprepare = unsafe {
            if waveOutPrepareHeader(v.handle, &mut *v.hdr, hdr_size) != 0 {
                return false;
            }
            if waveOutWrite(v.handle, &mut *v.hdr, hdr_size) == 0 {
                return true;
            }
            // Release the prepared header so the voice does not stay permanently busy.
            waveOutUnprepareHeader(v.handle, &mut *v.hdr, hdr_size) != 0
        };
        if failed_unprepare {
            // Drop resets, unprepares, and closes the voice so the slot is not stuck.
            voices.remove(idx);
        }
        false
    }

    fn play_path(&self, path: &Path, volume: f32) -> bool {
        if let Some(clip) = self.clip(path) {
            if self.mix(&clip, volume) {
                return true;
            }
        }
        // Not a 16-bit PCM WAV: let Windows play it (one at a time).
        if path.exists() {
            if let Ok(wide) = to_wide(path.as_os_str()) {
                unsafe {
                    let _ = PlaySoundW(
                        PCWSTR(wide.as_ptr()),
                        None,
                        SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                    );
                }
                return true;
            }
        }
        false
    }

    fn play(&self, name: &str, volume: f32) {
        let path = self.assets.join("sounds").join(format!("{name}.wav"));
        if !self.play_path(&path, volume) {
            unsafe {
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            }
        }
    }
}

impl Platform {
    /// `show`: open the window now. Without it Asprena starts with only the
    /// tray icon (asprena_core::startup); the tray opens the window.
    pub fn new(title: &str, width: u32, height: u32, assets: &Path, show: bool) -> Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let instance = GetModuleHandleW(None)?;
            let hinstance = HINSTANCE(instance.0);
            let class_name = w!("AsprenaWindowClass");
            let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut c_void),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
            let style = WS_OVERLAPPEDWINDOW;
            let mut rect = windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            let _ = AdjustWindowRect(&mut rect, style, false);
            // Fit the window into the work area (small screens such as
            // 1360×768 cannot hold 840 px) and centre it.
            let mut work = windows::Win32::Foundation::RECT::default();
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut work as *mut _ as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            let mut ow = rect.right - rect.left;
            let mut oh = rect.bottom - rect.top;
            let (mut x, mut y) = (CW_USEDEFAULT, CW_USEDEFAULT);
            let (ww, wh) = (work.right - work.left, work.bottom - work.top);
            if ww > 200 && wh > 200 {
                ow = ow.min(ww);
                oh = oh.min(wh);
                x = work.left + (ww - ow) / 2;
                y = work.top + (wh - oh) / 2;
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                PCWSTR(title_w.as_ptr()),
                style,
                x,
                y,
                ow,
                oh,
                None,
                None,
                Some(hinstance),
                None,
            )?;
            // In admin mode, a normal second start still has to open this
            // window (show_running_instance posts WM_COMMAND).
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COMMAND, MSGFLT_ALLOW, None);
            // Explorer's broadcast after it restarts (it is a normal-integrity
            // sender, so admin mode has to let it through too).
            let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
            TASKBAR_CREATED.store(taskbar, Ordering::Relaxed);
            if taskbar != 0 {
                let _ = ChangeWindowMessageFilterEx(hwnd, taskbar, MSGFLT_ALLOW, None);
            }
            // The real client size: WM_SIZE during creation arrives before
            // the app is attached, so read it here.
            let mut client = windows::Win32::Foundation::RECT::default();
            let (width, height) = if GetClientRect(hwnd, &mut client).is_ok()
                && client.right > 0
                && client.bottom > 0
            {
                (client.right as u32, client.bottom as u32)
            } else {
                (width, height)
            };
            let tray = match Tray::new(hwnd, "Asprena is running", assets) {
                Ok(tray) => tray,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(e);
                }
            };
            let audio = Audio::new(assets);
            let mut platform = Self {
                hwnd,
                width,
                height,
                visible: false,
                clipboard: None,
                tray,
                audio,
            };
            if show {
                platform.show();
            }
            Ok(platform)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn client_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn show(&mut self) {
        unsafe {
            // Hidden while minimized (minimize to tray): restore it too.
            let cmd = if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindow(self.hwnd, cmd);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.visible = true;
    }
    pub fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// When the screens last took a new picture (their vertical blank, as DWM tells it), and
    /// when they take the next one. None: DWM does not say.
    pub fn refresh(&self) -> Option<(Instant, Instant)> {
        use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
        use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
        let mut info = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        let (mut ticks, mut freq) = (0i64, 0i64);
        unsafe {
            DwmGetCompositionTimingInfo(HWND::default(), &mut info).ok()?;
            QueryPerformanceCounter(&mut ticks).ok()?;
            QueryPerformanceFrequency(&mut freq).ok()?;
        }
        let now = Instant::now();
        let period = info.qpcRefreshPeriod as i64;
        let since = since_refresh(ticks, info.qpcVBlank as i64, period)?;
        let time = |ticks: i64| Duration::from_secs_f64(ticks as f64 / freq as f64);
        Some((now.checked_sub(time(since))?, now + time(period - since)))
    }

    pub fn clipboard_set(&mut self, text: &str) {
        let mut stored = false;
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return;
            }
            let _ = EmptyClipboard();
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * 2;
            if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
                let ptr = GlobalLock(mem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
                    let _ = GlobalUnlock(mem);
                    // On success the clipboard owns the memory.
                    stored = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).is_ok();
                }
                if !stored {
                    let _ = windows::Win32::Foundation::GlobalFree(Some(mem));
                }
            }
            let _ = CloseClipboard();
        }
        // The cache is only a fallback for when the clipboard cannot be
        // opened: keep it in step with what actually got stored (the
        // clipboard was emptied above, so a failure leaves no text).
        self.clipboard = stored.then(|| text.to_string());
    }

    pub fn clipboard_get(&mut self) -> Option<String> {
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return self.clipboard.clone();
            }
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok();
            let mut out = None;
            if let Some(handle) = handle {
                let ptr = GlobalLock(HGLOBAL(handle.0));
                if !ptr.is_null() {
                    // Another program may put text with no ending 0 there: never
                    // read past the memory block.
                    let max = windows::Win32::System::Memory::GlobalSize(HGLOBAL(handle.0)) / 2;
                    let mut len = 0usize;
                    let p = ptr as *const u16;
                    while len < max && *p.add(len) != 0 {
                        len += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                    let _ = GlobalUnlock(HGLOBAL(handle.0));
                }
            }
            let _ = CloseClipboard();
            if handle.is_none() {
                // Opened fine but holds no text (an image, a file, or
                // emptied): the cached text is no longer what's copied.
                self.clipboard = None;
                return None;
            }
            // Text is there but could not be read: fall back to the cache.
            out.or_else(|| self.clipboard.clone())
        }
    }

    /// Types text into the focused app in one SendInput batch. Newlines and
    /// tabs become real Enter/Tab presses.
    pub fn send_text(&self, text: &str) {
        let mut inputs = Vec::with_capacity(text.len() * 2);
        for c in text.chars() {
            match c {
                '\r' => {}
                '\n' => {
                    inputs.push(key_input(0x0d, 0, false));
                    inputs.push(key_input(0x0d, 0, true));
                }
                '\t' => {
                    inputs.push(key_input(0x09, 0, false));
                    inputs.push(key_input(0x09, 0, true));
                }
                _ => {
                    let mut buf = [0u16; 2];
                    for unit in c.encode_utf16(&mut buf) {
                        inputs.push(key_input(0, *unit, false));
                        inputs.push(key_input(0, *unit, true));
                    }
                }
            }
        }
        send_inputs(&inputs);
    }

    /// Presses one physical key by scan code with modifiers held around it,
    /// like a hardware keyboard (the active layout and IME interpret it).
    pub fn send_scan(&self, scan: u16, extended: bool, mods: &[(u16, bool)]) {
        let mut inputs = Vec::new();
        for (s, e) in mods {
            inputs.push(scan_input(*s, *e, false));
        }
        inputs.push(scan_input(scan, extended, false));
        inputs.push(scan_input(scan, extended, true));
        for (s, e) in mods.iter().rev() {
            inputs.push(scan_input(*s, *e, true));
        }
        send_inputs(&inputs);
    }

    /// One physical key down or up by scan code (a plugin holds keys itself).
    pub fn send_scan_one(&self, scan: u16, extended: bool, down: bool) {
        send_inputs(&[scan_input(scan, extended, !down)]);
    }

    pub fn send_key(&self, vk: u16, down: bool) {
        send_inputs(&[key_input(vk, 0, !down)]);
    }

    /// Presses and releases a key, optionally with Ctrl held.
    pub fn send_combo(&self, ctrl: bool, vk: u16) {
        let mut inputs = Vec::new();
        if ctrl {
            inputs.push(key_input(0x11, 0, false));
        }
        inputs.push(key_input(vk, 0, false));
        inputs.push(key_input(vk, 0, true));
        if ctrl {
            inputs.push(key_input(0x11, 0, true));
        }
        send_inputs(&inputs);
    }

    /// Brings the main window of a process (the VR game) to the front, so the
    /// next key presses reach it. The change of window takes a moment even when
    /// Windows allows it, and keys sent in that moment go to the old one: waits for
    /// it, a little. Does nothing when it is already in front.
    pub fn focus_process(&self, pid: u32) {
        let in_front = || {
            let mut front = 0u32;
            unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
            front == pid
        };
        if in_front() {
            return;
        }
        match main_window_of(pid) {
            Some(h) => {
                if self.bring_to_front(h) {
                    log::info!("focus: the game came to the front");
                    return;
                }
                // Only looks at which window is in front; the game is not waited for
                // longer than this, whatever it does.
                let start = std::time::Instant::now();
                while !in_front() {
                    if start.elapsed() > std::time::Duration::from_millis(150) {
                        log::warn!("focus: the game did not come to the front; the keys may go elsewhere");
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                log::info!("focus: the game came to the front after {} ms", start.elapsed().as_millis());
            }
            None => log::warn!("focus: no window found for process {pid}"),
        }
    }

    /// Brings a captured window to the front before clicking into it.
    ///
    /// Runs on Asprena's own thread, so nothing here may wait for the other
    /// app: `ShowWindow` and `BringWindowToTop` on another program's window
    /// send it messages and wait for the answer. When that program has
    /// stopped responding the wait never ended, and all of Asprena (VR, the
    /// panels, the click itself) stood still with it.
    pub fn focus_window(&self, hwnd: isize) {
        if !self.bring_to_front(hwnd) {
            log::warn!("focus: Windows did not bring window {hwnd:#x} to the front");
        }
    }

    /// False when the window is not in front yet (Windows refused, or it is on its way).
    fn bring_to_front(&self, hwnd: isize) -> bool {
        if crate::uac::is_active() {
            // The prompt has the screen; windows behind it can wait.
            return true;
        }
        unsafe {
            let h = HWND(hwnd as *mut c_void);
            if GetForegroundWindow() == h {
                return true;
            }
            if IsHungAppWindow(h).as_bool() {
                // "Not responding": it cannot take the front anyway. Windows
                // has put a stand-in window over it (same place, title with
                // "Not Responding") that still moves, minimizes and closes,
                // and the click, sent to that spot on the screen, reaches it.
                return true;
            }
            if IsIconic(h).as_bool() {
                // Asks without waiting: the app may stop responding at any moment.
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            // Windows only lets the process that sent the last input take the
            // foreground. Send an empty mouse input from this process itself
            // (not through the UAC helper), synchronously and without side
            // effects.
            let dummy = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: MOUSEINPUT::default() },
            };
            let _ = SendInput(&[dummy], std::mem::size_of::<INPUT>() as i32);
            if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
                return true;
            }
            // Refused (the keys would go to the old front window): join the front
            // window's input queue for a moment, which lifts the rule, and try again.
            use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
            // Never join the queue of a window that is not responding: Asprena's
            // own input would wait behind the input it does not take.
            let front_window = GetForegroundWindow();
            let front = GetWindowThreadProcessId(front_window, None);
            let me = GetCurrentThreadId();
            let joined = front != 0
                && front != me
                && !IsHungAppWindow(front_window).as_bool()
                && AttachThreadInput(me, front, true).as_bool();
            // To the top without waiting for the app (BringWindowToTop waits).
            let _ = SetWindowPos(
                h,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
            );
            let _ = SetForegroundWindow(h);
            if joined {
                let _ = AttachThreadInput(me, front, false);
            }
            GetForegroundWindow() == h
        }
    }

    /// The minimize, maximize or close button of Windows' stand-in for a
    /// window that stopped responding, under this screen point.
    ///
    /// When a program stops responding, Windows covers its window with a
    /// stand-in (class "Ghost", owned by dwm.exe) that still minimizes,
    /// maximizes and closes. dwm.exe runs above even an administrator, so
    /// Windows drops the clicks Asprena makes on it; the stand-in does take
    /// those commands as window messages, so [`Self::press_ghost_button`]
    /// sends them that way.
    pub fn ghost_caption_button(&self, x: i32, y: i32) -> Option<(isize, u32)> {
        if crate::uac::is_active() {
            // The press is for the prompt, not for a window behind it.
            return None;
        }
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CAPTION_BUTTON_BOUNDS};
        unsafe {
            let under = WindowFromPoint(POINT { x, y });
            if under.0.is_null() {
                return None;
            }
            let root = GetAncestor(under, GA_ROOT);
            let mut class = [0u16; 16];
            let n = GetClassNameW(root, &mut class).max(0) as usize;
            if String::from_utf16_lossy(&class[..n]) != "Ghost" {
                return None;
            }
            let mut win = RECT::default();
            GetWindowRect(root, &mut win).ok()?;
            // The buttons' box, relative to the window's top left corner.
            let mut b = RECT::default();
            DwmGetWindowAttribute(
                root,
                DWMWA_CAPTION_BUTTON_BOUNDS,
                &mut b as *mut _ as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
            .ok()?;
            let (rx, ry) = (x - win.left, y - win.top);
            if b.right <= b.left || rx < b.left || rx >= b.right || ry < b.top || ry >= b.bottom {
                return None;
            }
            // A window with neither a minimize nor a maximize box shows close
            // alone; otherwise all three, in this order.
            let style = GetWindowLongW(root, GWL_STYLE) as u32;
            let three = style & (WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) != 0;
            let hit = if !three {
                HTCLOSE
            } else {
                match (rx - b.left) * 3 / (b.right - b.left) {
                    0 => HTMINBUTTON,
                    1 => HTMAXBUTTON,
                    _ => HTCLOSE,
                }
            };
            Some((root.0 as isize, hit))
        }
    }

    /// Does what the stand-in's button does (see [`Self::ghost_caption_button`]).
    /// Close brings up Windows' own question: close the program, or wait.
    pub fn press_ghost_button(&self, (ghost, hit): (isize, u32)) {
        unsafe {
            let h = HWND(ghost as *mut c_void);
            // The stand-in may be gone and its HWND recycled by another
            // window since the press started: only press a Ghost.
            let mut class = [0u16; 16];
            let n = if IsWindow(Some(h)).as_bool() {
                GetClassNameW(h, &mut class).max(0) as usize
            } else {
                0
            };
            if String::from_utf16_lossy(&class[..n]) != "Ghost" {
                log::warn!("ghost: handle {ghost:#x} is no longer a Ghost window");
                return;
            }
            let cmd = match hit {
                HTMINBUTTON => SC_MINIMIZE,
                HTMAXBUTTON if IsZoomed(h).as_bool() => SC_RESTORE,
                HTMAXBUTTON => SC_MAXIMIZE,
                _ => SC_CLOSE,
            };
            if PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0)).is_err() {
                log::warn!("ghost: Windows did not take the button press on {ghost:#x}");
            }
        }
    }

    pub fn mouse_move(&self, x: i32, y: i32) {
        set_cursor(x, y);
    }

    /// How soon after the first press the second one of a double click has to come.
    pub fn double_click_time(&self) -> Duration {
        Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
    }

    /// `mods` are held around the button: down before it, up after it.
    pub fn mouse_button(&self, button: u8, mods: asprena_core::pc_keyboard::PcModifiers, down: bool) {
        let flag = match (button, down) {
            (0, true) => MOUSEEVENTF_LEFTDOWN,
            (0, false) => MOUSEEVENTF_LEFTUP,
            (1, true) => MOUSEEVENTF_RIGHTDOWN,
            (1, false) => MOUSEEVENTF_RIGHTUP,
            (2, true) => MOUSEEVENTF_MIDDLEDOWN,
            (2, false) => MOUSEEVENTF_MIDDLEUP,
            _ => return,
        };
        let mut inputs: Vec<_> = mods.scans().into_iter().map(|(scan, extended)| scan_input(scan, extended, !down)).collect();
        inputs.push(mouse_input(flag, 0));
        if !down {
            inputs.reverse();
        }
        send_inputs(&inputs);
    }

    pub fn mouse_scroll(&self, delta: f32) {
        let amount = (delta * WHEEL_DELTA as f32).round() as i32;
        if amount != 0 {
            send_inputs(&[mouse_input(MOUSEEVENTF_WHEEL, amount as u32)]);
        }
    }

    pub fn play(&self, name: &str) {
        self.audio.play(name, 1.0);
    }
    pub fn play_volume(&self, name: &str, volume: f32) {
        self.audio.play(name, volume);
    }
    pub fn play_file(&self, path: &Path, volume: f32) {
        self.audio.play_path(path, volume);
    }
    pub fn beep(&self) {
        unsafe {
            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
        }
    }

    pub fn open_url(&self, url: &str) {
        open_shell(url, None);
    }
    pub fn open_folder(&self, path: &Path) {
        open_shell(&path.to_string_lossy(), None);
    }

    pub fn set_tray_tooltip(&mut self, text: &str) {
        self.tray.set_tooltip(text);
    }

    /// Whether Windows starts a look for an update at sign-in (update.rs).
    pub fn set_sign_in_check(&self, enabled: bool) {
        use windows::Win32::System::Registry::*;
        unsafe {
            let mut key = HKEY::default();
            let path = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
            let opened = RegOpenKeyExW(HKEY_CURRENT_USER, path, Some(0), KEY_SET_VALUE, &mut key);
            if opened.is_err() {
                log::warn!("sign-in check: cannot open the Run key: error {}", opened.0);
                return;
            }
            let name = windows::core::w!("Asprena");
            if enabled {
                match std::env::current_exe() {
                    Ok(exe) => {
                        // Quote the path as an OsString, not through
                        // display(): a path that is not valid UTF-8 would
                        // come back with replacement characters and the
                        // registered command would not start anything.
                        let mut entry = std::ffi::OsString::from("\"");
                        entry.push(exe.as_os_str());
                        entry.push("\" ");
                        entry.push(asprena_core::startup::SIGN_IN_ARG);
                        if let Ok(w) = to_wide(&entry) {
                            let bytes =
                                std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
                            let written = RegSetValueExW(key, name, Some(0), REG_SZ, Some(bytes));
                            if written.is_err() {
                                log::warn!(
                                    "sign-in check: cannot write the Run value: error {}",
                                    written.0
                                );
                            }
                        }
                    }
                    Err(e) => log::warn!("sign-in check: cannot find the exe path: {e}"),
                }
            } else {
                let deleted = RegDeleteValueW(key, name);
                if deleted.is_err() {
                    // Absent is the normal case when it was never enabled.
                    log::debug!(
                        "sign-in check: cannot delete the Run value: error {}",
                        deleted.0
                    );
                }
            }
            let _ = RegCloseKey(key);
        }
    }

    pub fn screen_point(&self, source: &CaptureSource, uv: (f32, f32)) -> Option<(i32, i32)> {
        unsafe {
            let (left, top, w, h) = match source {
                CaptureSource::Monitor { index, device } => crate::capture::monitor_rect(*index, device)?,
                CaptureSource::Window { hwnd, .. } => {
                    // The visible frame (what the capture shows), without the
                    // invisible resize borders GetWindowRect includes.
                    let h = HWND(*hwnd as *mut c_void);
                    let mut r = windows::Win32::Foundation::RECT::default();
                    let dwm = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                        h,
                        windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS,
                        &mut r as *mut _ as *mut c_void,
                        std::mem::size_of::<windows::Win32::Foundation::RECT>() as u32,
                    );
                    if dwm.is_err() && GetWindowRect(h, &mut r).is_err() {
                        return None;
                    }
                    (r.left, r.top, r.right - r.left, r.bottom - r.top)
                }
                CaptureSource::TestPattern => return None,
            };
            Some((
                left + (uv.0 * w as f32) as i32,
                top + (uv.1 * h as f32) as i32,
            ))
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        // Tray first (its delete message names this window), then the window
        // itself; WM_DESTROY posts WM_QUIT. The tray's own drop then frees
        // the menu owner and the icons the window was showing.
        self.tray.remove();
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Handles every waiting message. False when WM_QUIT came.
fn pump_messages() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// How often the loop runs without SteamVR when nothing else wakes it.
const DESKTOP_ONLY_TICK: Duration = Duration::from_millis(100);
/// The same with the desktop window hidden (only the tray icon).
const TRAY_ONLY_TICK: Duration = Duration::from_secs(2);
/// How often the loop runs while SteamVR is connected and the HMD is in standby (4 Hz).
const HMD_STANDBY_TICK: Duration = Duration::from_millis(250);

/// True when input to the desktop window is waiting to be drawn (or the app is exiting).
fn desktop_input_waiting() -> bool {
    with_app(|app| !app.running || (app.desktop_dirty && app.desktop_drawable())).unwrap_or(true)
}

/// Waits `dur` while still handling window messages. A plain sleep made
/// Windows mark every window of this thread "not responding" after 5 s with
/// no incoming messages (an empty PeekMessage does not count as reading the
/// queue). The high-resolution timer keeps the frame pacing a sleep had.
/// False when WM_QUIT came.
fn wait_with_messages(timer: Option<HANDLE>, dur: Duration, wake_on_input: bool) -> bool {
    use windows::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{SetWaitableTimer, INFINITE};
    let deadline = Instant::now() + dur;
    unsafe {
        if let Some(t) = timer {
            // Relative due time, in 100 ns units (negative = relative).
            let due = -((dur.as_nanos() / 100).max(1) as i64);
            if SetWaitableTimer(t, &due, 0, None, None, false).is_ok() {
                loop {
                    let r = MsgWaitForMultipleObjectsEx(
                        Some(&[t]),
                        INFINITE,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    if r == WAIT_OBJECT_0 {
                        return true;
                    }
                    if r == WAIT_FAILED {
                        // Waiting again would spin at 100% CPU: fall back to
                        // the deadline loop below.
                        log::warn!("wait_with_messages: MsgWaitForMultipleObjectsEx failed");
                        break;
                    }
                    if !pump_messages() {
                        return false;
                    }
                    if wake_on_input && desktop_input_waiting() {
                        return true;
                    }
                }
            }
        }
        // No timer: millisecond waits.
        loop {
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let ms = (deadline - now).as_millis().max(1) as u32;
            let r = MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if !pump_messages() {
                return false;
            }
            if wake_on_input && desktop_input_waiting() {
                return true;
            }
            if r == WAIT_FAILED {
                // A failing wait returns at once; do not spin until the deadline.
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Advances the VR frame deadline by one `interval`, resyncing to `now` if it
/// fell far behind (a hitch) or clamping to `now + interval` if it was left
/// far ahead (returning from an idle/standby wait that woke early).
fn next_frame_deadline(next: Instant, now: Instant, interval: Duration) -> Instant {
    let next = next + interval;
    if next > now + interval {
        now + interval
    } else if now.saturating_duration_since(next) > interval * 4 {
        now
    } else {
        next
    }
}

pub fn run_message_loop(app: &mut App) -> Result<()> {
    use windows::Win32::System::Threading::{
        CreateWaitableTimerExW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
    };
    APP_PTR.store(app as *mut App, Ordering::SeqCst);
    let timer = unsafe {
        CreateWaitableTimerExW(
            None,
            PCWSTR::null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS.0,
        )
        .ok()
    };
    let mut next = Instant::now();
    loop {
        if !pump_messages() {
            break;
        }
        if !with_app(|app| app.running).unwrap_or(false) {
            break;
        }
        tick_now();
        // What the wait needs, read with the app; the wait itself handles messages.
        let plan = with_app(|app| {
            if !app.headset_paced() {
                // Without SteamVR (or while the HMD is in standby) nothing needs
                // the frame rate: wake for input to the desktop window, for its
                // animations, and otherwise a few times a second.
                let now = Instant::now();
                let idle = if app.desktop_drawable() {
                    DESKTOP_ONLY_TICK
                } else if app.desktop_only() {
                    TRAY_ONLY_TICK
                } else {
                    HMD_STANDBY_TICK
                };
                let mut wake = now + idle;
                if let Some(t) = app.desktop_repaint_at.filter(|_| app.desktop_drawable()) {
                    wake = wake.min(t.max(now + Duration::from_millis(4)));
                }
                Err(wake)
            } else {
                Ok(app.loop_fps() as f32)
            }
        });
        let Some(plan) = plan else { break };
        let fps = match plan {
            Err(wake) => {
                next = wake;
                let now = Instant::now();
                if wake > now && !wait_with_messages(timer, wake - now, true) {
                    break;
                }
                continue;
            }
            Ok(fps) => fps,
        };
        let interval = Duration::from_secs_f32(1.0 / fps);
        let now = Instant::now();
        next = next_frame_deadline(next, now, interval);
        if next > now && !wait_with_messages(timer, next - now, false) {
            break;
        }
    }
    if let Some(t) = timer {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(t);
        }
    }
    APP_PTR.store(std::ptr::null_mut(), Ordering::SeqCst);
    Ok(())
}

/// Ticks since the last refresh. The one DWM tells of (`known`) may be some back, or yet to come.
fn since_refresh(now: i64, known: i64, period: i64) -> Option<i64> {
    (period > 0).then(|| (now - known).rem_euclid(period))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_refresh_is_found_whichever_one_dwm_tells_of() {
        let since = [990, 1000, 1006, 1038, 926].map(|known| since_refresh(1000, known, 16));
        assert_eq!(since, [10, 0, 10, 10, 10].map(Some));
        assert_eq!(since_refresh(1000, 990, 0), None);
    }

    #[test]
    fn deadline_keeps_phase_resyncs_hitch_and_clamps_after_idle() {
        let t0 = Instant::now();
        let interval = Duration::from_millis(10);

        // Steady state: keeps phase without resetting.
        let now = t0 + Duration::from_millis(3);
        assert_eq!(next_frame_deadline(t0, now, interval), t0 + interval);

        // Small hitch (<= 4 intervals behind): keeps phase to catch up.
        let now = t0 + Duration::from_millis(30);
        assert_eq!(next_frame_deadline(t0, now, interval), t0 + interval);

        // Large hitch (> 4 intervals behind): resyncs to now.
        let now = t0 + Duration::from_millis(60);
        assert_eq!(next_frame_deadline(t0, now, interval), now);

        // Returning from a 2 s tray-only idle wake that ended early: clamped to one interval.
        let idle_wake = t0 + TRAY_ONLY_TICK;
        let now = t0 + Duration::from_millis(50);
        assert_eq!(next_frame_deadline(idle_wake, now, interval), now + interval);

        // Returning from a 4 ms desktop-repaint wake at 144 Hz: never waits more than one frame.
        let fast = Duration::from_secs_f32(1.0 / 144.0);
        let repaint_wake = t0 + Duration::from_millis(4);
        let now = t0 + Duration::from_millis(1);
        assert_eq!(next_frame_deadline(repaint_wake, now, fast), now + fast);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if APP_PTR.load(Ordering::SeqCst).is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let fps = || with_app(|app| app.state.cfg.performance.target_fps.clamp(30, 144)).unwrap_or(60);
    match msg {
        WM_PAINT => {
            deliver(Event::Paint);
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_ENTERSIZEMOVE => {
            unsafe {
                SetTimer(Some(hwnd), TICK_TIMER, 1000 / fps(), None);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TICK_TIMER);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        // The system menu (right click on the title bar, the window icon,
        // Alt+Space) runs its own message loop too: keep ticking, or a menu
        // opened from a panel in VR froze VR and could not be closed.
        WM_ENTERMENULOOP => {
            unsafe {
                SetTimer(Some(hwnd), TICK_TIMER, 1000 / fps(), None);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITMENULOOP => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TICK_TIMER);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        // A press on the minimize, maximize or close button makes Windows
        // wait in its own loop, which only takes mouse messages, until the
        // button comes up. When the press came from VR (a panel showing this
        // very window), the release is sent by Asprena's next frame, which
        // never ran: VR froze for good. So such a press is not handed to
        // Windows; the button acts when it comes up over the same button.
        WM_NCLBUTTONDOWN => {
            let hit = wparam.0 as u32;
            let caption_button = matches!(hit, HTMINBUTTON | HTMAXBUTTON | HTCLOSE);
            if caption_button && unsafe { GetMessageExtraInfo() }.0 as usize == INJECTED_MARK {
                CAPTION_PRESS.with(|p| p.set(Some(hit)));
                return LRESULT(0);
            }
            CAPTION_PRESS.with(|p| p.set(None));
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCLBUTTONUP => {
            let hit = wparam.0 as u32;
            // Always clear the press (a release outside the title bar never
            // arrives here, so it may be stale), but only an injected
            // release acts on it: a real mouse letting go must not close
            // the window for a press from VR that was let go elsewhere.
            let pressed = CAPTION_PRESS.with(|p| p.take());
            if unsafe { GetMessageExtraInfo() }.0 as usize == INJECTED_MARK {
                if let Some(pressed) = pressed {
                    if pressed == hit {
                        let cmd = match hit {
                            HTMINBUTTON => SC_MINIMIZE,
                            HTMAXBUTTON if unsafe { IsZoomed(hwnd) }.as_bool() => SC_RESTORE,
                            HTMAXBUTTON => SC_MAXIMIZE,
                            _ => SC_CLOSE,
                        };
                        unsafe {
                            let _ =
                                PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
                        }
                    }
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        // The right button on the title bar or its buttons waits the same way. The
        // system menu, which Windows opens at the end of that wait, is asked for when
        // the button comes up.
        WM_NCRBUTTONDOWN => {
            let injected = unsafe { GetMessageExtraInfo() }.0 as usize == INJECTED_MARK;
            FRAME_RIGHT_PRESS.with(|p| p.set(injected));
            if injected {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCRBUTTONUP => {
            let pressed = FRAME_RIGHT_PRESS.with(|p| p.take());
            if pressed && unsafe { GetMessageExtraInfo() }.0 as usize == INJECTED_MARK {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CONTEXTMENU, WPARAM(hwnd.0 as usize), lparam);
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER if wparam.0 == TICK_TIMER => {
            tick_now();
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 as u32 == SIZE_MINIMIZED {
                deliver(Event::Minimize);
                return LRESULT(0);
            }
            let w = (lparam.0 & 0xffff) as u32;
            let h = ((lparam.0 >> 16) & 0xffff) as u32;
            deliver(Event::Resize(w, h));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            deliver(Event::MouseMove(x, y));
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP => {
            // A release in the client area also ends a frame press whose
            // release on the frame itself was missed.
            if msg == WM_LBUTTONUP {
                CAPTION_PRESS.with(|p| p.set(None));
            } else if msg == WM_RBUTTONUP {
                FRAME_RIGHT_PRESS.with(|p| p.set(false));
            }
            let button = if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP {
                0
            } else if msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP {
                1
            } else {
                2
            };
            let down = msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN;
            deliver(Event::MouseButton(button, down));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xffff) as i16 as f32 / WHEEL_DELTA as f32;
            deliver(Event::Scroll(delta));
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            deliver(Event::Key(vk, true));
            // Alt+F4 and Alt+Space are Windows' own (close, system menu);
            // other Alt+key presses stay Asprena's, so they do not beep.
            if msg == WM_SYSKEYDOWN && (vk == VK_F4.0 || vk == VK_SPACE.0) {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = wparam.0 as u16;
            deliver(Event::Key(vk, false));
            if msg == WM_SYSKEYUP && (vk == VK_F4.0 || vk == VK_SPACE.0) {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let unit = wparam.0 as u32;
            if (0xD800..=0xDBFF).contains(&unit) {
                HIGH_SURROGATE.with(|s| s.set(Some(unit as u16)));
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                if let Some(high) = HIGH_SURROGATE.with(|s| s.take()) {
                    let cp = 0x10000 + (((high as u32 - 0xD800) << 10) | (unit - 0xDC00));
                    if let Some(c) = char::from_u32(cp) {
                        deliver(Event::Char(c));
                    }
                }
            } else {
                HIGH_SURROGATE.with(|s| s.set(None));
                if let Some(c) = char::from_u32(unit) {
                    deliver(Event::Char(c));
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            deliver(Event::Close);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = &*(lparam.0 as *const windows::Win32::Foundation::RECT);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            deliver(Event::Tray(wparam.0 & 0xffff));
            LRESULT(0)
        }
        x if x == WM_TRAY => {
            match lparam.0 as u32 {
                // The shell sends WM_LBUTTONDBLCLK only to windows whose
                // class asks for double clicks, so they are counted here.
                WM_LBUTTONUP => {
                    let now = Instant::now();
                    let window = Duration::from_millis(GetDoubleClickTime() as u64);
                    let last = LAST_TRAY_CLICK.with(|c| c.replace(Some(now)));
                    if last.map(|t| now.duration_since(t) <= window).unwrap_or(false) {
                        LAST_TRAY_CLICK.with(|c| c.set(None));
                        deliver(Event::Tray(MENU_SHOW));
                    }
                }
                WM_LBUTTONDBLCLK => {
                    LAST_TRAY_CLICK.with(|c| c.set(None));
                    deliver(Event::Tray(MENU_SHOW));
                }
                WM_RBUTTONUP => {
                    // The menu runs its own message loop until it closes.
                    // Keep Asprena ticking meanwhile: otherwise VR froze,
                    // and a menu opened from a panel in VR could not even
                    // be closed. The app is not held while the menu is open.
                    let Some((owner, labels)) = with_app(|app| (app.platform_mut().tray.menu_owner, app.tray_menu_labels())) else {
                        return LRESULT(0);
                    };
                    unsafe {
                        SetTimer(Some(hwnd), TICK_TIMER, 1000 / fps(), None);
                    }
                    let cmd = Tray::menu(owner, labels);
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TICK_TIMER);
                    }
                    if let Some(cmd) = cmd {
                        deliver(Event::Tray(cmd));
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        x if x != 0 && x == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            deliver(Event::TrayLost);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn to_wide(s: &OsStr) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut v: Vec<u16> = s.encode_wide().collect();
    v.push(0);
    Ok(v)
}

/// The largest visible top-level window of a process.
fn main_window_of(pid: u32) -> Option<isize> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{RECT, TRUE};
    struct Find {
        pid: u32,
        best: Option<(isize, i64)>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let f = &mut *(lparam.0 as *mut Find);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != f.pid || !IsWindowVisible(hwnd).as_bool() {
            return TRUE;
        }
        if GetWindow(hwnd, GW_OWNER).map(|o| !o.0.is_null()).unwrap_or(false) {
            return TRUE;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return TRUE;
        }
        let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
        if f.best.map(|(_, a)| area > a).unwrap_or(true) {
            f.best = Some((hwnd.0 as isize, area));
        }
        TRUE
    }
    let mut f = Find { pid, best: None };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut Find as isize));
    }
    f.best.map(|(h, _)| h)
}

fn scan_input(scan: u16, extended: bool, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Windows Caps Lock state (the toggle bit of VK_CAPITAL).
pub fn caps_lock() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

/// The Windows accent colour (Settings → Personalization → Colors), from
/// HKCU\Software\Microsoft\Windows\DWM\AccentColor (0xAABBGGRR).
pub fn system_accent() -> Option<asprena_core::theme::Accent> {
    use windows::Win32::System::Registry::*;
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if ok.is_err() {
        return None;
    }
    Some(asprena_core::theme::Accent::new(
        (value & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        ((value >> 16) & 0xFF) as u8,
    ))
}

/// The Windows app theme choice: Some(true) for dark, Some(false) for
/// light, from HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\
/// Personalize\AppsUseLightTheme (1 = light, 0 = dark).
pub fn system_dark() -> Option<bool> {
    use windows::Win32::System::Registry::*;
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if ok.is_err() {
        return None;
    }
    Some(value == 0)
}

/// Windows is shutting down or signing out.
pub fn session_ending() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// The language to start with: Japanese on a Japanese Windows, otherwise English.
pub fn windows_language() -> asprena_core::config::Language {
    use asprena_core::config::Language;
    // The low 10 bits are the language without the region: 0x11 is Japanese.
    match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
        0x11 => Language::Ja,
        _ => Language::En,
    }
}

/// True when Windows reports a Japanese (JIS) keyboard.
pub fn japanese_keyboard() -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardType(0) == 7 }
}

fn key_input(vk: u16, unicode: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if vk == 0 {
        flags |= KEYEVENTF_UNICODE;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    // Navigation keys are "extended"; without the flag some apps read them as
    // numpad keys.
    if matches!(vk, 0x21..=0x28 | 0x2d | 0x2e) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: unicode,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn set_cursor(x: i32, y: i32) {
    // A UAC prompt is up: the helper moves the cursor on the secure desktop.
    if crate::uac::route_move(x, y) {
        return;
    }
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

fn send_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() || crate::uac::route_inputs(inputs) {
        return;
    }
    unsafe {
        let _ = SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn mouse_input(flag: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flag, time: 0, dwExtraInfo: INJECTED_MARK },
        },
    }
}

/// Opens a link or a path as the user, never elevated (shellexec.rs).
fn open_shell(target: &str, args: Option<&str>) {
    crate::shellexec::open(target, args);
}

/// True if a process with this executable name (e.g. "vrserver.exe") runs.
pub fn process_running(name: &str) -> bool {
    process_id(name).is_some()
}

/// The id of the first running process with this exe name, if any.
pub fn process_id(name: &str) -> Option<u32> {
    find_process(name, |_| true)
}

/// The id of the first running process with this exe name that `is_it` takes.
fn find_process(name: &str, mut is_it: impl FnMut(u32) -> bool) -> Option<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            // A name filling the whole buffer has no ending 0: it is the
            // full buffer, not an empty name.
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = &entry.szExeFile[..len];
            let same = exe.len() == name.encode_utf16().count()
                && exe.iter().zip(name.encode_utf16()).all(|(&a, b)| {
                    a == b || (a < 128 && b < 128 && (a as u8).eq_ignore_ascii_case(&(b as u8)))
                });
            if same && is_it(entry.th32ProcessID) {
                found = Some(entry.th32ProcessID);
                break;
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        found
    }
}

/// A handle on one running process, to notice cheaply when it ends (used for
/// vrserver.exe, so a SteamVR that crashes without sending Quit is noticed).
pub struct ProcessWatch(windows::Win32::Foundation::HANDLE);

impl ProcessWatch {
    /// The first running process with this exe name, if any.
    pub fn find(name: &str) -> Option<Self> {
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        };
        let pid = process_id(name)?;
        // Ask for the query right too, but a more privileged process may
        // refuse it while still allowing the watch itself: fall back to
        // the plain watch (the name check below then simply cannot run).
        let h = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
            .or_else(|_| OpenProcess(PROCESS_SYNCHRONIZE, false, pid))
        }
        .ok()?;
        // The process may have ended and its id been reused between the
        // snapshot and the open: if the image name can be read and is a
        // different exe, this is not the process that was found. When it
        // cannot be read (a more privileged process), keep the watch as
        // before rather than losing it.
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let image = unsafe {
            QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()
        .map(|_| String::from_utf16_lossy(&buf[..len as usize]).to_string());
        if let Some(image) = image {
            let base = image.rsplit(['\\', '/']).next().unwrap_or(&image);
            if !base.eq_ignore_ascii_case(name) {
                unsafe {
                    let _ = windows::Win32::Foundation::CloseHandle(h);
                }
                return None;
            }
        }
        Some(Self(h))
    }

    /// False once the process has ended. Does not block.
    pub fn alive(&self) -> bool {
        use windows::Win32::Foundation::WAIT_TIMEOUT;
        use windows::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }

    /// The exit code, waiting up to `wait` for the process to end. None while it still
    /// runs, or when the code cannot be read (a more privileged process).
    pub fn exit_code(&self, wait: Duration) -> Option<u32> {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        let mut code = 0u32;
        unsafe {
            if WaitForSingleObject(self.0, wait.as_millis() as u32) != WAIT_OBJECT_0 {
                return None;
            }
            GetExitCodeProcess(self.0, &mut code).ok()?;
        }
        Some(code)
    }
}

impl Drop for ProcessWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Held for the app's lifetime; a second Asprena using the same config
/// folder sees the mutex and exits.
pub struct InstanceGuard(windows::Win32::Foundation::HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// None if another Asprena already runs with this config folder.
pub fn single_instance(config_dir: &std::path::Path) -> Option<InstanceGuard> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    config_dir
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut h);
    let name = windows::core::HSTRING::from(format!(r"Local\Asprena-{:016x}", h.finish()));
    unsafe {
        let handle = windows::Win32::System::Threading::CreateMutexW(None, true, &name).ok()?;
        if windows::Win32::Foundation::GetLastError()
            == windows::Win32::Foundation::ERROR_ALREADY_EXISTS
        {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(InstanceGuard(handle))
    }
}

/// Opens the running Asprena's window (as its tray "Settings" item does).
pub fn show_running_instance() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("AsprenaWindowClass"), None) {
            let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(MENU_SETTINGS), LPARAM(0));
        }
    }
}

/// A Windows notification, which stays in the notification centre after this process has ended.
/// Pressed, it opens `url`. `title` and `body` hold nothing XML needs escaped.
pub fn notify(title: &str, body: &str, url: &str) -> Result<()> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    // Windows shows it only for a name it knows (taken out by the uninstaller).
    let name = to_wide("Asprena".as_ref())?;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, NOTIFIER_KEY, w!("DisplayName"), REG_SZ.0, Some(name.as_ptr().cast()), (name.len() * 2) as u32).ok()? };
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        "<toast activationType=\"protocol\" launch=\"{url}\"><visual><binding template=\"ToastGeneric\"><text>{title}</text><text>{body}</text></binding></visual></toast>"
    )))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("Asprena"))?.Show(&ToastNotification::CreateToastNotification(&xml)?)?;
    Ok(())
}
pub const NOTIFIER_KEY: PCWSTR = w!("Software\\Classes\\AppUserModelId\\Asprena");

/// Asks every other running Asprena to quit (as its tray "Quit" item does),
/// whichever folder it runs from: the one holding this settings folder is
/// among them. The caller then waits for the settings folder to come free.
pub fn quit_running_instances() {
    unsafe {
        // Collect first: a window that quits mid-enumeration changes the
        // Z-order the enumeration walks, and the rest would be missed.
        let mut targets = Vec::new();
        let mut after = HWND::default();
        while let Ok(hwnd) = FindWindowExW(None, Some(after), w!("AsprenaWindowClass"), None) {
            after = hwnd;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 && pid != std::process::id() {
                targets.push(hwnd);
            }
        }
        for hwnd in targets {
            let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(MENU_QUIT), LPARAM(0));
        }
    }
}

/// Asks every running Asprena whose exe is in `dir` to quit (as its tray
/// "Quit" item does) and waits a few seconds for them to end. Used by the
/// installer and the uninstaller before they move those files.
pub fn quit_instances_in(dir: &Path) {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    const STILL_ACTIVE: u32 = 259;
    let mut waiting = Vec::new();
    let mut polling = Vec::new();
    unsafe {
        for (hwnd, pid, query) in instances_in(dir) {
            let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(MENU_QUIT), LPARAM(0));
            if let Ok(sync) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let _ = CloseHandle(query);
                waiting.push(sync);
            } else {
                // Elevated target: keep the query handle open (pinning the
                // process object against PID reuse) and poll its exit code.
                polling.push(query);
            }
        }
        let until = Instant::now() + Duration::from_secs(10);
        for process in waiting {
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            let _ = WaitForSingleObject(process, left) == WAIT_OBJECT_0;
            let _ = CloseHandle(process);
        }
        while !polling.is_empty() && Instant::now() < until {
            polling.retain(|&process| {
                let mut code = 0u32;
                let running =
                    GetExitCodeProcess(process, &mut code).is_ok() && code == STILL_ACTIVE;
                if !running {
                    let _ = CloseHandle(process);
                }
                running
            });
            if !polling.is_empty() {
                let left = until.saturating_duration_since(Instant::now());
                std::thread::sleep(left.min(Duration::from_millis(50)));
            }
        }
        for process in polling {
            let _ = CloseHandle(process);
        }
    }
}

/// The other running copies whose exe is in `dir`: the window, the process and
/// a query handle on it (the caller closes it).
fn instances_in(dir: &Path) -> Vec<(HWND, u32, windows::Win32::Foundation::HANDLE)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut targets = Vec::new();
    unsafe {
        // Collect first, as in quit_running_instances: posting MENU_QUIT
        // while enumerating can make the enumeration skip a window.
        let mut after = HWND::default();
        while let Ok(hwnd) = FindWindowExW(None, Some(after), w!("AsprenaWindowClass"), None) {
            after = hwnd;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 && pid != std::process::id() {
                targets.push((hwnd, pid));
            }
        }
        targets
            .into_iter()
            .filter_map(|(hwnd, pid)| {
                // Query-only: a non-elevated installer cannot open an elevated
                // Asprena with PROCESS_SYNCHRONIZE, but this still succeeds for the
                // same user, so its exe folder can be checked before it is sent
                // MENU_QUIT (which the elevated window allows through UIPI).
                let query = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
                if runs_from(query, dir) {
                    return Some((hwnd, pid, query));
                }
                let _ = CloseHandle(query);
                None
            })
            .collect()
    }
}

/// Whether the exe of `process` (a query handle) is in `dir`.
fn runs_from(process: windows::Win32::Foundation::HANDLE, dir: &Path) -> bool {
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok()
        && Path::new(&String::from_utf16_lossy(&buf[..len as usize])).parent().is_some_and(|p| asprena_core::install::same_dir(p, dir))
}

/// Whether an Asprena in `dir` runs and answers.
pub fn instance_answers(dir: &Path) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NULL};
    let mut answers = false;
    for (hwnd, _, query) in instances_in(dir) {
        unsafe {
            answers |= SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None).0 != 0;
            let _ = windows::Win32::Foundation::CloseHandle(query);
        }
    }
    answers
}

/// Ends every other Asprena in `dir` without asking (an update that does not come up). Found by
/// process: one that hangs before it has a window would keep the old version from starting.
pub fn end_instances_in(dir: &Path) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    find_process("asprena.exe", |pid| {
        if pid != std::process::id() {
            unsafe {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                    if runs_from(p, dir) {
                        let _ = TerminateProcess(p, 1);
                        WaitForSingleObject(p, 5000);
                    }
                    let _ = CloseHandle(p);
                }
            }
        }
        false
    });
}

#[cfg(test)]
mod ending_tests {
    /// A program without a window, named as Asprena: only the one in the folder is ended.
    #[test]
    fn one_without_a_window_is_ended() {
        let root = std::env::temp_dir().join(format!("asprena-end-{}", std::process::id()));
        let ping = std::path::Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("ping.exe");
        let [mut inside, mut outside] = ["in", "out"].map(|name| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("asprena.exe");
            std::fs::copy(&ping, &exe).unwrap();
            std::process::Command::new(exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        });
        super::end_instances_in(&root.join("in"));
        let (ended, running) = (inside.try_wait().unwrap(), outside.try_wait().unwrap());
        for child in [&mut inside, &mut outside] {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&root);
        // 1: the code it was ended with. (A copied ping that cannot run ends by itself.)
        assert_eq!(ended.and_then(|s| s.code()), Some(1));
        assert!(running.is_none());
    }
}

#[cfg(test)]
mod tip_tests {
    use super::tip_units;

    #[test]
    fn tip_units_keeps_short_text() {
        let units = tip_units("Asprena is running", 127);
        assert_eq!(String::from_utf16(&units).unwrap(), "Asprena is running");
    }

    #[test]
    fn tip_units_exact_limit() {
        let text = "a".repeat(127);
        assert_eq!(tip_units(&text, 127).len(), 127);
        // A surrogate pair that fits whole is kept whole.
        let with_emoji = format!("{}\u{1F600}", "a".repeat(125));
        let units = tip_units(&with_emoji, 127);
        assert_eq!(String::from_utf16(&units).unwrap(), with_emoji);
    }

    #[test]
    fn tip_units_drops_a_split_surrogate() {
        // 126 BMP units and an emoji: the cut would leave a lone high half.
        let text = format!("{}\u{1F600}", "a".repeat(126));
        let units = tip_units(&text, 127);
        assert_eq!(String::from_utf16(&units).unwrap(), "a".repeat(126));
    }
}
