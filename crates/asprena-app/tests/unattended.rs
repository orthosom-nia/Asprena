//! Checks on the real desktop that need nobody at the PC. They show a small window for a few
//! seconds each, so they are ignored by default:
//!   cargo test -p asprena-app --test unattended -- --ignored --test-threads=1 --nocapture
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use asprena_app::capture::{window_again, window_gone, CaptureFrame, CaptureManager};
use asprena_core::config::{CaptureSource, PanelConfig};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CHILD: &str = "ASPRENA_TEST_WINDOW";
const SIZE: (i32, i32) = (400, 300);

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let _ = InvalidateRect(Some(h), None, false);
        }
        WM_PAINT => {
            // Red and green stay, blue changes, so that there is always a new picture.
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut r = Default::default();
            let _ = GetClientRect(h, &mut r);
            static N: AtomicU32 = AtomicU32::new(0);
            let blue = (N.fetch_add(8, Ordering::Relaxed) % 200) << 16;
            let b = CreateSolidBrush(COLORREF(200 | 40 << 8 | blue));
            FillRect(dc, &r, b);
            let _ = DeleteObject(b.into());
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

/// The other program: this test's exe again, showing one window.
#[test]
#[ignore]
fn window_child() {
    let Ok(title) = std::env::var(CHILD) else { return };
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: w!("AsprenaTestWindow"), ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(ex, w!("AsprenaTestWindow"), &HSTRING::from(title), WS_POPUP | WS_MINIMIZEBOX, 60, 60, SIZE.0, SIZE.1, None, None, None, None).unwrap();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        SetTimer(Some(h), 1, 50, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

struct Program {
    child: Child,
    dir: PathBuf,
    hwnd: HWND,
}

impl Program {
    fn start(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("asprena-unattended-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("winapp.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let title = format!("asprena test {name} {}", std::process::id());
        let child = Command::new(&exe)
            .args(["--exact", "window_child", "--ignored", "--test-threads=1"])
            .env(CHILD, &title)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        let hwnd = loop {
            if let Ok(h) = unsafe { FindWindowW(w!("AsprenaTestWindow"), &HSTRING::from(&title)) } {
                break h;
            }
            assert!(Instant::now() < until, "the window did not appear");
            std::thread::sleep(Duration::from_millis(50));
        };
        std::thread::sleep(Duration::from_millis(300));
        Self { child, dir, hwnd }
    }

    fn panel(&self, process: &str) -> PanelConfig {
        let source = CaptureSource::Window { hwnd: self.hwnd.0 as u64, title: "t".into(), process: process.into() };
        PanelConfig { id: "p".into(), source, ..Default::default() }
    }

    fn show(&self, how: SHOW_WINDOW_CMD) {
        unsafe {
            let _ = ShowWindowAsync(self.hwnd, how);
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs the capture as the app does; the pictures it gave in `ms`, and the last one.
fn run(m: &mut CaptureManager, panel: &PanelConfig, wgc: bool, ms: u64) -> (u32, Option<CaptureFrame>) {
    let until = Instant::now() + Duration::from_millis(ms);
    let (mut n, mut last) = (0, None);
    while Instant::now() < until {
        m.sync(std::slice::from_ref(panel), |_| true, false, wgc, false);
        if let Some(f) = m.poll("p") {
            n += 1;
            last = Some(f);
        }
        std::thread::sleep(Duration::from_millis(11));
    }
    (n, last)
}

fn device() -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Device> {
    use windows::Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*};
    let mut device = None;
    unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None) }.unwrap();
    device
}

fn follow(wgc: bool) {
    let p = Program::start(if wgc { "wgc" } else { "gdi" });
    let panel = p.panel("winapp.exe");
    let mut m = CaptureManager::new(device());
    let size = |f: &Option<CaptureFrame>| f.as_ref().map(|f| f.size());

    let (n, f) = run(&mut m, &panel, wgc, 1500);
    println!("{}: start {n} pictures {:?} {:?}", m.way("p"), size(&f), m.error("p"));
    assert_eq!(m.way("p"), if wgc { "WGC" } else { "GDI" });
    assert!(n > 5 && size(&f) == Some((SIZE.0 as u32, SIZE.1 as u32)));

    unsafe { SetWindowPos(p.hwnd, None, 200, 120, SIZE.0 + 100, SIZE.1 + 40, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    let (n, f) = run(&mut m, &panel, wgc, 1500);
    println!("moved and resized: {n} pictures {:?} {:?}", size(&f), m.error("p"));
    assert_eq!(size(&f), Some((SIZE.0 as u32 + 100, SIZE.1 as u32 + 40)));
    if let Some(CaptureFrame::Cpu { width, height, pixels, bgra }) = &f {
        // Its colour at both far corners: the whole window, at its new place.
        for (x, y) in [(5, 5), (width - 6, height - 6)] {
            let i = ((y * width + x) * 4) as usize;
            let (r, g) = if *bgra { (pixels[i + 2], pixels[i + 1]) } else { (pixels[i], pixels[i + 1]) };
            assert_eq!((r, g), (200, 40), "at {x},{y}");
        }
    }

    p.show(SW_SHOWMINNOACTIVE);
    std::thread::sleep(Duration::from_millis(300));
    let _ = run(&mut m, &panel, wgc, 700);
    let (n, f) = run(&mut m, &panel, wgc, 1500);
    println!("minimized: {n} pictures {:?} {:?}", size(&f), m.error("p"));
    assert!(m.error("p").is_none() && m.way("p") != "none");
    assert!(f.as_ref().is_none_or(|f| f.size().0 > 100), "no tiny picture");

    p.show(SW_SHOWNOACTIVATE);
    let (n, f) = run(&mut m, &panel, wgc, 1500);
    println!("restored: {n} pictures {:?} {:?}", size(&f), m.error("p"));
    assert!(n > 5 && size(&f) == Some((SIZE.0 as u32 + 100, SIZE.1 as u32 + 40)));

    // As a program that updates itself does.
    std::fs::rename(p.dir.join("winapp.exe"), p.dir.join("old_winapp.exe")).unwrap();
    let (n, _) = run(&mut m, &panel, wgc, 1500);
    println!("exe renamed: {n} pictures {:?}", m.error("p"));
    assert!(n > 5 && m.error("p").is_none());
    // Also when the panel is opened anew.
    m.remove("p");
    let (n, _) = run(&mut m, &panel, wgc, 1000);
    println!("opened again: {n} pictures {:?}", m.error("p"));
    assert!(n > 5 && m.error("p").is_none());

    unsafe { PostMessageW(Some(p.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    std::thread::sleep(Duration::from_millis(300));
    let _ = run(&mut m, &panel, wgc, 1000);
    println!("closed: {:?}", m.error("p"));
    assert!(m.error("p").is_some_and(|e| e.contains("gone") || e.contains("closed")));
}

#[test]
#[ignore]
fn wgc_follows_a_window() {
    follow(true);
}

#[test]
#[ignore]
fn gdi_follows_a_window() {
    follow(false);
}

/// The handle of another program's window: not captured.
#[test]
#[ignore]
fn another_programs_window_is_refused() {
    let p = Program::start("other");
    let mut m = CaptureManager::new(device());
    let (n, _) = run(&mut m, &p.panel("notepad.exe"), true, 600);
    println!("{n} pictures, {:?}", m.error("p"));
    assert!(n == 0 && m.error("p").is_some_and(|e| e.contains("closed")));
}

/// The desktop window behind another one, then in sight again.
#[test]
#[ignore]
fn the_desktop_window_draws_again_when_uncovered() {
    use asprena_app::render::{d3d11::D3d11Renderer, dwrite::DirectWrite, GuiFrame};
    use asprena_gui::{xy, Color, Corners, DrawList, Rect, Shape, Text};
    let (w, h) = (300u32, 200u32);
    let new = |ex, x, y, w, h| unsafe { CreateWindowExW(ex | WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("STATIC"), w!("asprena test"), WS_POPUP | WS_VISIBLE, x, y, w, h, None, None, None, None).unwrap() };
    let pump = |ms: u64| {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let on_screen = |x: i32, y: i32| unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        (c & 255, c >> 8 & 255, c >> 16 & 255)
    };
    let hwnd = new(WINDOW_EX_STYLE(0), 80, 80, w as i32, h as i32);
    let mut gpu = D3d11Renderer::new(hwnd, w, h).unwrap();
    let mut text = Text::new(Box::new(DirectWrite::new().unwrap()));
    let mut draw = |gpu: &mut D3d11Renderer, c: Color| {
        let mut list = DrawList::default();
        list.push(Rect::ALL, Shape::rect_filled(Rect::new(xy(0.0, 0.0), xy(w as f32, h as f32)), Corners::SQUARE, c));
        let frame = GuiFrame { size: (w, h), pixels_per_point: 1.0, list: &list, changed: None, clear: Color::rgb(0, 0, 0), background: None };
        gpu.render_gui_backbuffer(&frame, &mut text.atlas).unwrap();
    };
    draw(&mut gpu, Color::rgb(250, 0, 0));
    // The first picture may take a moment.
    for _ in 0..20 {
        if on_screen(200, 150) == (250, 0, 0) {
            break;
        }
        pump(100);
    }
    println!("in sight: {:?} occluded {}", on_screen(200, 150), gpu.desktop_occluded());
    assert_eq!(on_screen(200, 150), (250, 0, 0));

    let cover = new(WINDOW_EX_STYLE(0), 60, 60, w as i32 + 60, h as i32 + 60);
    pump(300);
    let mut occluded = 0;
    for _ in 0..10 {
        draw(&mut gpu, Color::rgb(0, 250, 0));
        occluded += gpu.desktop_occluded() as u32;
        pump(50);
    }
    println!("covered: occluded {occluded} of 10");
    unsafe { DestroyWindow(cover).unwrap() };
    pump(300);
    // The app asks again twice a second, for all of it after it was occluded.
    draw(&mut gpu, Color::rgb(0, 250, 0));
    pump(300);
    println!("in sight again: {:?} occluded {}", on_screen(200, 150), gpu.desktop_occluded());
    assert_eq!(on_screen(200, 150), (0, 250, 0));

    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
    pump(300);
    draw(&mut gpu, Color::rgb(0, 0, 250));
    println!("minimized: occluded {}", gpu.desktop_occluded());
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    pump(400);
    draw(&mut gpu, Color::rgb(0, 0, 250));
    pump(300);
    println!("restored: {:?}", on_screen(200, 150));
    assert_eq!(on_screen(200, 150), (0, 0, 250));
}

/// Quits the Asprena running from the folder in ASPRENA_QUIT_DIR (also one with admin rights,
/// asked from without) and waits for it, as the uninstaller does. Start it again after.
#[test]
#[ignore]
fn quits_a_running_asprena() {
    let Ok(dir) = std::env::var("ASPRENA_QUIT_DIR") else { return };
    let t = Instant::now();
    asprena_app::platform::quit_instances_in(Path::new(&dir));
    println!("elevated here: {}, returned after {} ms", asprena_app::elevation::is_elevated(), t.elapsed().as_millis());
    // Nothing holds the exe any more.
    let exe = Path::new(&dir).join("asprena.exe");
    let open = std::fs::OpenOptions::new().append(true).open(&exe);
    println!("exe can be written: {:?}", open.as_ref().map(|_| ()));
    assert!(open.is_ok());
}

/// A program that was closed and started again: its new window is found, and shows.
#[test]
#[ignore]
fn a_window_opened_again_is_found() {
    let p = Program::start("again");
    let mut panel = p.panel("winapp.exe");
    let mut m = CaptureManager::new(device());
    assert!(run(&mut m, &panel, true, 1000).0 > 5);
    drop(p);
    let _ = run(&mut m, &panel, true, 500);
    assert!(m.error("p").is_some() && window_gone(&panel.source));
    assert_eq!(window_again(&panel.source, &[]), None, "not open yet");

    let p = Program::start("again");
    // Longer than a failed capture waits: the old handle never works again.
    let (n, _) = run(&mut m, &panel, true, 5500);
    println!("the old handle: {n} pictures, {:?}", m.error("p"));
    assert!(n == 0 && m.error("p").is_some());
    let new = p.hwnd.0 as u64;
    let t = Instant::now();
    let found = window_again(&panel.source, &[]);
    println!("looked for it in {:?}", t.elapsed());
    assert_eq!(found, Some(new));
    assert_eq!(window_again(&panel.source, &[new]), None, "another panel has it");
    if let CaptureSource::Window { hwnd, .. } = &mut panel.source {
        *hwnd = new;
    }
    let (n, _) = run(&mut m, &panel, true, 1000);
    println!("found: {n} pictures, {:?}", m.error("p"));
    assert!(n > 5 && m.error("p").is_none());
}
