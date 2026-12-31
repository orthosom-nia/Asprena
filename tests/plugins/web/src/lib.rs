//! Test plugin (tools/smoke-isolated.ps1, tools/vrtest), not shipped: one web page on a VR panel.
//!
//! The page lives in a WebView2 inside a window off every monitor. The host shows that
//! window as a desktop panel (captured on the GPU, like any window), opened with
//! `open_window_input_panel`: the controller ray on it never moves the desktop cursor,
//! it comes to `panel_pointer`, and the page gets it as mouse events through the
//! DevTools protocol. Keyboard input is not handled (yet).
//!
//! WebView2 needs a single-threaded COM apartment, and the host thread's apartment is the
//! host's business (the old app's is multithreaded). So WebView2, its window and its
//! message pump live on a thread of the plugin's own ("the page thread"); the host thread
//! only sends it commands and takes its news in `frame`, where every host function is
//! called.
//!
//! Settings: `url`, `open_at_start`. Action `asprena.web/toggle` opens and closes it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;

use asprena_plugin::{Action, Anchor, Host, Placement, Plugin, PointerEvent, PointerKind, Pose, Quat, Vec3};
use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
};
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::System::WinRT::EventRegistrationToken;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Page size in CSS pixels, and pixels per CSS pixel (sharp text in VR).
const PAGE: (i32, i32) = (1024, 640);
const SCALE: f64 = 1.5;
/// Off every monitor: the window is only ever seen through the panel.
const OFFSCREEN: (i32, i32) = (-20000, -20000);
const WIDTH_M: f32 = 1.0;

/// Host thread → page thread.
enum Cmd {
    Open { url: String },
    Close,
    /// A DevTools protocol call (method, params).
    Call(&'static str, serde_json::Value),
    Quit,
}

/// Page thread → host thread.
enum News {
    /// The page is loading in this window: show it.
    Ready(isize),
    Title(String),
    Error(String),
}

/// Set with each command: the page thread sleeps until a window message or this.
struct Wake(HANDLE);

// An event handle may be used and closed from any thread.
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct Web {
    host: Host,
    toggle: Option<Action>,
    want_open: bool,
    /// What the page thread was last told.
    told_open: bool,
    panel: Option<u32>,
    /// The page's window, waiting for the head's position to open its panel in front of it.
    waiting: Option<isize>,
    /// The left button is down on the page (moves become drags).
    held: bool,
    tx: Sender<Cmd>,
    wake: Arc<Wake>,
    rx: Receiver<News>,
    thread: Option<JoinHandle<()>>,
}

impl Plugin for Web {
    fn start(host: Host) -> Result<Self, String> {
        let (tx, cmds) = channel();
        let (news, rx) = channel();
        // Auto-reset: one wait takes it, however many commands came.
        let wake = Arc::new(Wake(unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map_err(|e| format!("CreateEventW: {e}"))?));
        let woken = wake.clone();
        let thread = std::thread::Builder::new()
            .name("asprena-web page".into())
            .spawn(move || page_thread(cmds, news, woken))
            .map_err(|e| format!("starting the page thread: {e}"))?;
        let toggle = host.register_action("toggle", "開く・閉じる", "");
        let want_open = host.setting("open_at_start").as_deref() == Some("true");
        Ok(Self { host, toggle, want_open, told_open: false, panel: None, waiting: None, held: false, tx, wake, rx, thread: Some(thread) })
    }

    fn stop(&mut self) {
        self.close_panel();
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn action(&mut self, action: Action, pressed: bool) {
        if pressed && Some(action) == self.toggle {
            self.want_open = !self.want_open;
        }
    }

    fn frame(&mut self, _dt: f64) {
        loop {
            match self.rx.try_recv() {
                Ok(News::Title(t)) => self.host.info(&format!("title: {t}")),
                Ok(News::Error(e)) => {
                    self.host.error(&e);
                    self.waiting = None;
                    self.want_open = false;
                    self.told_open = false;
                    self.close_panel();
                }
                Ok(News::Ready(hwnd)) => self.show(hwnd),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if let Some(t) = self.thread.take() {
                        self.host.error("the page thread ended");
                        // Ending already: joined, so it is gone before the DLL may be unloaded.
                        let _ = t.join();
                        self.close_panel();
                    }
                    return;
                }
            }
        }
        if let Some(hwnd) = self.waiting {
            self.show(hwnd);
        }
        if self.want_open != self.told_open {
            self.told_open = self.want_open;
            if self.want_open {
                let url = self.host.setting("url").unwrap_or_else(|| "https://www.wikipedia.org/".into());
                self.send(Cmd::Open { url });
            } else {
                self.close_panel();
                self.waiting = None;
                self.send(Cmd::Close);
                self.host.info("page closed");
            }
        }
    }

    fn panel_pointer(&mut self, panel: u32, e: &PointerEvent) {
        if self.panel != Some(panel) {
            return;
        }
        let (x, y) = ((e.u.clamp(0.0, 1.0) * PAGE.0 as f32).round(), (e.v.clamp(0.0, 1.0) * PAGE.1 as f32).round());
        let button = |b: u32| match b {
            1 => "right",
            2 => "middle",
            _ => "left",
        };
        let params = match e.kind {
            PointerKind::Enter | PointerKind::Move => {
                json!({"type": "mouseMoved", "x": x, "y": y, "button": if self.held { "left" } else { "none" }, "buttons": self.held as u8})
            }
            PointerKind::Leave => return,
            PointerKind::Down(b) => {
                self.held |= b == 0;
                json!({"type": "mousePressed", "x": x, "y": y, "button": button(b), "clickCount": 1})
            }
            PointerKind::Up(b) => {
                if b == 0 {
                    self.held = false;
                }
                json!({"type": "mouseReleased", "x": x, "y": y, "button": button(b), "clickCount": 1})
            }
            // A wheel notch is about 100 CSS pixels; up (positive) scrolls towards the top.
            PointerKind::Scroll(sx, sy) => json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": sx * 100.0, "deltaY": -sy * 100.0}),
        };
        self.send(Cmd::Call("Input.dispatchMouseEvent", params));
    }
}

impl Web {
    /// The page thread has the page in `hwnd`: open the panel on it.
    fn show(&mut self, hwnd: isize) {
        if !self.want_open {
            self.waiting = None;
            return;
        }
        // In front of the head, level, 0.9 m out.
        let placement = Placement { anchor: Anchor::Head, offset: Pose::new(Vec3::new(0.0, 0.0, -0.9), Quat::IDENTITY), width_m: WIDTH_M };
        match self.host.open_window_input_panel(hwnd as u64, placement) {
            Ok(p) => {
                self.waiting = None;
                self.host.info(&format!("page open on panel {p}"));
                self.panel = Some(p);
                self.held = false;
            }
            // The head is not tracked yet (or VR is not running): try again next frame.
            Err(err) if err.0 == asprena_plugin::abi::ASP_ERR_UNAVAILABLE => {
                if self.waiting.is_none() {
                    self.host.info("page ready; waiting for the head's position to show it");
                }
                self.waiting = Some(hwnd);
            }
            Err(err) => {
                self.waiting = None;
                self.host.error(&format!("opening the page: panel: {err}"));
                self.want_open = false;
                self.told_open = false;
                self.send(Cmd::Close);
            }
        }
    }

    /// To the page thread, woken for it.
    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
        unsafe {
            let _ = SetEvent(self.wake.0);
        }
    }

    fn close_panel(&mut self) {
        if let Some(p) = self.panel.take() {
            let _ = self.host.close_desktop_panel(p);
        }
    }
}

// ---- the page thread ----

/// What WebView2's callbacks leave for the page thread's loop.
#[derive(Default)]
struct Inbox {
    env: Option<Result<ICoreWebView2Environment, String>>,
    controller: Option<Result<ICoreWebView2Controller, String>>,
    titles: Vec<String>,
}

impl Inbox {
    /// Something for `step`.
    fn any(&self) -> bool {
        self.env.is_some() || self.controller.is_some() || !self.titles.is_empty()
    }
}

struct View {
    hwnd: HWND,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

struct Page {
    news: Sender<News>,
    inbox: Rc<RefCell<Inbox>>,
    env: Option<ICoreWebView2Environment>,
    env_pending: bool,
    /// The page to show, while it should be open.
    want: Option<String>,
    /// The window a controller is on its way for.
    pending: Option<HWND>,
    view: Option<View>,
}

fn page_thread(cmds: Receiver<Cmd>, news: Sender<News>, wake: Arc<Wake>) {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() {
        let _ = news.send(News::Error(format!("CoInitializeEx: {hr:?}")));
        return;
    }
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance(),
            lpszClassName: w!("AsprenaExampleWeb"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
    let mut page = Page { news, inbox: Default::default(), env: None, env_pending: false, want: None, pending: None, view: None };
    'run: loop {
        // Window messages (WebView2's callbacks run from here).
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        loop {
            match cmds.try_recv() {
                Ok(Cmd::Open { url }) => page.want = Some(url),
                Ok(Cmd::Close) => {
                    page.want = None;
                    page.close();
                }
                Ok(Cmd::Call(method, params)) => {
                    if let Some(v) = &page.view {
                        cdp(&v.webview, method, params);
                    }
                }
                Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => break 'run,
                Err(TryRecvError::Empty) => break,
            }
        }
        page.step();
        // Until a window message (WebView2's callbacks come so) or a command. Nothing else
        // needs the thread, so it sleeps while the page is closed. `step` may have left news
        // in the inbox itself (a call that failed at once): then it does not wait. Input that
        // something in `step` already looked at but left in the queue also wakes it
        // (MWMO_INPUTAVAILABLE).
        let wait = if page.inbox.borrow().any() { 0 } else { INFINITE };
        unsafe {
            MsgWaitForMultipleObjectsEx(Some(&[wake.0]), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
    page.want = None;
    page.close();
    if let Some(h) = page.pending.take() {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    drop(page);
    unsafe {
        let _ = UnregisterClassW(w!("AsprenaExampleWeb"), instance());
        CoUninitialize();
    }
}

impl Page {
    fn fail(&mut self, e: String) {
        let _ = self.news.send(News::Error(e));
        self.want = None;
        self.close();
    }

    fn step(&mut self) {
        for t in std::mem::take(&mut self.inbox.borrow_mut().titles) {
            let _ = self.news.send(News::Title(t));
        }
        let env = self.inbox.borrow_mut().env.take();
        match env {
            Some(Ok(env)) => {
                self.env_pending = false;
                self.env = Some(env);
            }
            Some(Err(e)) => {
                self.env_pending = false;
                self.fail(format!("WebView2: {e} (is the WebView2 runtime installed?)"));
            }
            None => {}
        }
        let controller = self.inbox.borrow_mut().controller.take();
        match controller {
            Some(Ok(c)) => {
                let hwnd = self.pending.take();
                match (hwnd, self.want.clone()) {
                    (Some(hwnd), Some(url)) => {
                        if let Err(e) = self.show(hwnd, c, &url) {
                            self.fail(format!("opening the page: {e}"));
                        }
                    }
                    // Closed while it was on its way.
                    (hwnd, _) => unsafe {
                        let _ = c.Close();
                        if let Some(h) = hwnd {
                            let _ = DestroyWindow(h);
                        }
                    },
                }
            }
            Some(Err(e)) => {
                if let Some(h) = self.pending.take() {
                    unsafe {
                        let _ = DestroyWindow(h);
                    }
                }
                self.fail(format!("WebView2 controller: {e}"));
            }
            None => {}
        }
        if self.want.is_some() && self.view.is_none() && self.pending.is_none() {
            if self.env.is_none() {
                if !self.env_pending {
                    self.create_env();
                }
            } else {
                self.create_controller();
            }
        }
    }

    fn create_env(&mut self) {
        let data = std::env::var("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("Asprena")
            .join("example-web");
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // Keep painting although the window is off screen and covered.
            options.set_additional_browser_arguments(
                "--disable-features=CalculateNativeWinOcclusion --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows".into(),
            );
        }
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let inbox = self.inbox.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            inbox.borrow_mut().env = Some(match (hr, env) {
                (Ok(()), Some(env)) => Ok(env),
                (r, _) => Err(format!("{r:?}")),
            });
            Ok(())
        }));
        self.env_pending = true;
        let r = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(data.as_os_str()), &options, &handler) };
        if let Err(e) = r {
            self.inbox.borrow_mut().env = Some(Err(e.to_string()));
        }
    }

    fn create_controller(&mut self) {
        let Some(env) = self.env.clone() else { return };
        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("AsprenaExampleWeb"),
                w!("Asprena web example"),
                WS_POPUP,
                OFFSCREEN.0,
                OFFSCREEN.1,
                px(PAGE.0),
                px(PAGE.1),
                None,
                None,
                instance(),
                None,
            )
        } {
            Ok(h) => h,
            Err(e) => {
                self.fail(format!("WebView2 controller: window: {e}"));
                return;
            }
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.pending = Some(hwnd);
        let inbox = self.inbox.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
            inbox.borrow_mut().controller = Some(match (hr, c) {
                (Ok(()), Some(c)) => Ok(c),
                (r, _) => Err(format!("{r:?}")),
            });
            Ok(())
        }));
        if let Err(e) = unsafe { env.CreateCoreWebView2Controller(hwnd, &handler) } {
            self.inbox.borrow_mut().controller = Some(Err(e.to_string()));
        }
    }

    /// The controller is ready: size it, load the page, tell the host thread.
    fn show(&mut self, hwnd: HWND, controller: ICoreWebView2Controller, url: &str) -> Result<(), String> {
        let e = |e: windows::core::Error| e.to_string();
        let setup = || -> Result<ICoreWebView2, String> {
            unsafe {
                let webview = controller.CoreWebView2().map_err(e)?;
                if let Ok(c3) = controller.cast::<ICoreWebView2Controller3>() {
                    c3.SetShouldDetectMonitorScaleChanges(false).map_err(e)?;
                    c3.SetRasterizationScale(SCALE).map_err(e)?;
                }
                controller.SetBounds(RECT { left: 0, top: 0, right: px(PAGE.0), bottom: px(PAGE.1) }).map_err(e)?;
                controller.SetIsVisible(true).map_err(e)?;
                let settings = webview.Settings().map_err(e)?;
                settings.SetAreDefaultContextMenusEnabled(false).map_err(e)?;
                settings.SetIsStatusBarEnabled(false).map_err(e)?;
                settings.SetAreDefaultScriptDialogsEnabled(false).map_err(e)?;
                let inbox = self.inbox.clone();
                let mut token = EventRegistrationToken::default();
                webview
                    .add_DocumentTitleChanged(
                        &DocumentTitleChangedEventHandler::create(Box::new(move |w, _| {
                            if let Some(w) = w {
                                let mut t = PWSTR::null();
                                if w.DocumentTitle(&mut t).is_ok() {
                                    inbox.borrow_mut().titles.push(take_pwstr(t));
                                }
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(e)?;
                // Pages think they have the focus (they never get it: the window does not activate).
                cdp(&webview, "Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
                webview.Navigate(&HSTRING::from(url)).map_err(e)?;
                Ok(webview)
            }
        };
        match setup() {
            Ok(webview) => {
                self.view = Some(View { hwnd, controller, webview });
                let _ = self.news.send(News::Ready(hwnd.0 as isize));
                Ok(())
            }
            Err(err) => {
                unsafe {
                    let _ = controller.Close();
                    let _ = DestroyWindow(hwnd);
                }
                Err(err)
            }
        }
    }

    fn close(&mut self) {
        if let Some(v) = self.view.take() {
            unsafe {
                let _ = v.controller.Close();
                let _ = DestroyWindow(v.hwnd);
            }
        }
        // A controller on its way is closed in `step` when it arrives (with its window).
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // Never take activation from the game.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn px(css: i32) -> i32 {
    (css as f64 * SCALE).round() as i32
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

/// Fire-and-forget DevTools protocol call.
fn cdp(webview: &ICoreWebView2, method: &str, params: serde_json::Value) {
    unsafe {
        let _ = webview.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params.to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

asprena_plugin::export_plugin!(Web);

fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default() }
}
