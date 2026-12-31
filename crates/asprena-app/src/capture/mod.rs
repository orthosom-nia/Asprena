#[cfg(windows)]
mod duplication;
#[cfg(windows)]
mod shared;
mod test_pattern;
#[cfg(windows)]
mod windows;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use asprena_core::config::{CaptureSource, PanelConfig};

#[cfg(windows)]
pub use windows::{enumerate_sources, monitor_at_rect, monitor_devices, monitor_rect, monitor_rects, own_window_title, window_again, window_gone};
#[cfg(windows)]
pub(crate) use windows::process_name;

#[derive(Clone, Debug)]
pub enum CaptureFrame {
    Cpu {
        width: u32,
        height: u32,
        pixels: Arc<Vec<u8>>,
        bgra: bool,
    },
    #[cfg(windows)]
    Gpu {
        texture: ::windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        width: u32,
        height: u32,
        /// All that differs from the picture this texture held before; None: not known.
        changed: Option<asprena_gui::PixelRect>,
    },
}

impl CaptureFrame {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Cpu { width, height, .. } => (*width, *height),
            #[cfg(windows)]
            Self::Gpu { width, height, .. } => (*width, *height),
        }
    }
    pub fn to_render_image(&self) -> super::render::CaptureImage {
        match self {
            Self::Cpu {
                width,
                height,
                pixels,
                bgra,
            } => super::render::CaptureImage::Cpu {
                width: *width,
                height: *height,
                pixels: pixels.clone(),
                bgra: *bgra,
            },
            #[cfg(windows)]
            Self::Gpu {
                texture,
                width,
                height,
                changed,
            } => super::render::CaptureImage::Gpu {
                changed: *changed,
                texture: texture.clone(),
                width: *width,
                height: *height,
            },
        }
    }
}

const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(5);
/// A screen that WGC captures is tried with duplication again after this long …
const AGAIN: Duration = Duration::from_secs(30);
/// … and each time that lasts less than SHORT, after twice as long, up to this: the picture
/// stands still for a moment while it is tried.
const AGAIN_MOST: Duration = Duration::from_secs(480);
const SHORT: Duration = Duration::from_secs(10);

/// Duplication failed for a screen.
struct NotDuplicated {
    tried: Instant,
    /// From `tried` to the next try.
    wait: Duration,
}

impl NotDuplicated {
    fn due(&self) -> bool {
        self.tried.elapsed() >= self.wait
    }
}

pub struct CaptureManager {
    sessions: HashMap<String, Session>,
    sources_by_panel: HashMap<String, CaptureSource>,
    errors: HashMap<String, String>,
    /// When a panel's source last failed to open: tried again only after
    /// RETRY_AFTER, not every frame.
    failed_at: HashMap<String, std::time::Instant>,
    /// The last WGC failure logged per panel (logged again only when it changes).
    wgc_failed: HashMap<String, String>,
    /// Screens whose duplication failed: WGC captures them until it is tried again.
    not_duplicated: HashMap<String, NotDuplicated>,
    test_pattern: bool,
    use_wgc: bool,
    cursor: bool,
    /// How often `poll` is called.
    fps: u32,
    #[cfg(windows)]
    device: Option<::windows::Win32::Graphics::Direct3D11::ID3D11Device>,
    /// One duplicate per screen (by `HMONITOR`), shared by the panels that show it.
    #[cfg(windows)]
    duplicates: shared::Pool<isize, duplication::Duplication>,
}

#[cfg(windows)]
type Duplicate = shared::Reader<isize, duplication::Duplication>;

enum Session {
    Test(test_pattern::TestPattern),
    #[cfg(windows)]
    Duplication(Duplicate),
    #[cfg(windows)]
    Wgc(windows::Wgc),
    #[cfg(windows)]
    Gdi(windows::GdiCapture),
}

impl CaptureManager {
    pub fn new(
        #[cfg(windows)] device: Option<::windows::Win32::Graphics::Direct3D11::ID3D11Device>,
    ) -> Self {
        Self {
            sessions: HashMap::new(),
            sources_by_panel: HashMap::new(),
            errors: HashMap::new(),
            failed_at: HashMap::new(),
            wgc_failed: HashMap::new(),
            not_duplicated: Default::default(),
            test_pattern: false,
            use_wgc: true,
            cursor: false,
            fps: 0,
            #[cfg(windows)]
            device,
            #[cfg(windows)]
            duplicates: shared::Pool::new(),
        }
    }

    /// How often `poll` is going to be called, for WGC (see `make_room`).
    pub fn taken(&mut self, fps: u32) {
        self.fps = fps;
    }

    /// Whether a capture has work between two polls (see `make_room`).
    pub fn between_polls(&self) -> bool {
        #[cfg(windows)]
        return self.sessions.values().any(|s| matches!(s, Session::Wgc(_)));
        #[cfg(not(windows))]
        false
    }

    /// Opens a capture for each panel `keep` takes (by index), and closes the others'.
    pub fn sync(&mut self, panels: &[PanelConfig], keep: impl Fn(usize) -> bool, test_pattern: bool, use_wgc: bool, cursor: bool) {
        if self.test_pattern == test_pattern
            && self.use_wgc == use_wgc
            && self.cursor == cursor
        {
            #[cfg(windows)]
            // Due only where duplicate_again could act now: the entry stays while
            // duplication runs (poll's backoff reads it) and while another panel's
            // WGC blocks the retry (not one of the same screen: it ends with this one), and
            // neither may keep sync off its fast path.
            let dup_due = self.not_duplicated.iter().any(|(id, n)| {
                n.due()
                    && matches!(self.sessions.get(id), Some(Session::Wgc(_) | Session::Gdi(_)))
                    && !self.sessions.iter().any(|(other, s)| {
                        matches!(s, Session::Wgc(_)) && self.sources_by_panel.get(other) != self.sources_by_panel.get(id)
                    })
            });
            #[cfg(not(windows))]
            let dup_due = false;
            #[cfg(windows)]
            let gdi_due = self.sessions.values().any(|s| matches!(s, Session::Gdi(g) if g.wgc_retry_due()));
            #[cfg(not(windows))]
            let gdi_due = false;
            if !dup_due && !gdi_due {
                let mut wanted_count = 0usize;
                let mut unchanged = true;
                for (i, panel) in panels.iter().enumerate() {
                    if !keep(i) {
                        continue;
                    }
                    wanted_count += 1;
                    if self.sources_by_panel.get(&panel.id) != Some(&panel.source) {
                        unchanged = false;
                        break;
                    }
                    if !self.sessions.contains_key(&panel.id)
                        && !self.failed_at.get(&panel.id).is_some_and(|t| t.elapsed() < RETRY_AFTER)
                    {
                        unchanged = false;
                        break;
                    }
                }
                if unchanged
                    && wanted_count == self.sources_by_panel.len()
                    && self.sessions.len() <= wanted_count
                    && self.errors.len() <= wanted_count
                    && self.failed_at.len() <= wanted_count
                    && self.wgc_failed.len() <= wanted_count
                    && self.not_duplicated.len() <= wanted_count
                {
                    return;
                }
            }
        }
        if self.test_pattern != test_pattern || self.use_wgc != use_wgc || self.cursor != cursor {
            self.sessions.clear();
            self.sources_by_panel.clear();
            self.errors.clear();
            self.failed_at.clear();
            self.wgc_failed.clear();
            self.not_duplicated.clear();
        }
        self.test_pattern = test_pattern;
        self.use_wgc = use_wgc;
        self.cursor = cursor;
        let wanted: std::collections::HashSet<&str> =
            panels.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, p)| p.id.as_str()).collect();
        self.sessions.retain(|id, _| wanted.contains(id.as_str()));
        self.sources_by_panel
            .retain(|id, _| wanted.contains(id.as_str()));
        self.errors.retain(|id, _| wanted.contains(id.as_str()));
        self.failed_at.retain(|id, _| wanted.contains(id.as_str()));
        self.wgc_failed.retain(|id, _| wanted.contains(id.as_str()));
        self.not_duplicated.retain(|id, _| wanted.contains(id.as_str()));
        for panel in panels.iter().filter(|p| wanted.contains(p.id.as_str())) {
            if self.sources_by_panel.get(&panel.id) != Some(&panel.source) {
                self.sessions.remove(&panel.id);
                self.failed_at.remove(&panel.id);
                self.errors.remove(&panel.id);
                self.wgc_failed.remove(&panel.id);
                self.not_duplicated.remove(&panel.id);
                self.sources_by_panel
                    .insert(panel.id.clone(), panel.source.clone());
            }
            #[cfg(windows)]
            self.duplicate_again(panel);
            #[cfg(windows)]
            if matches!(self.sessions.get(&panel.id), Some(Session::Gdi(g)) if g.wgc_retry_due()) {
                self.sessions.remove(&panel.id);
            }
            if self.sessions.contains_key(&panel.id) {
                continue;
            }
            if self.failed_at.get(&panel.id).is_some_and(|t| t.elapsed() < RETRY_AFTER) {
                continue;
            }
            let session = if test_pattern || matches!(panel.source, CaptureSource::TestPattern) {
                Session::Test(test_pattern::TestPattern::new())
            } else {
                #[cfg(windows)]
                {
                    if windows::window_gone(&panel.source) {
                        // Closed: neither way can capture it, so neither is tried.
                        self.failed(&panel.id, "the window was closed".into());
                        continue;
                    }
                    if let Some(d) = self.duplicate(panel) {
                        Session::Duplication(d)
                    } else if use_wgc {
                        Session::Wgc(windows::Wgc::open(&panel.source, self.device.as_ref(), cursor))
                    } else {
                        match windows::GdiCapture::new(&panel.source, None) {
                            Ok(g) => Session::Gdi(g),
                            Err(e) => {
                                self.failed(&panel.id, e.to_string());
                                continue;
                            }
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    Session::Test(test_pattern::TestPattern::new())
                }
            };
            self.failed_at.remove(&panel.id);
            self.sessions.insert(panel.id.clone(), session);
        }
    }

    /// The lightest way, for a whole screen. The cursor is not in its picture. A screen that is
    /// duplicated for another panel already is shared, whenever this panel's own try is due.
    #[cfg(windows)]
    fn duplicate(&mut self, panel: &PanelConfig) -> Option<Duplicate> {
        let CaptureSource::Monitor { index, device } = &panel.source else { return None };
        if !self.use_wgc || self.cursor {
            return None;
        }
        let screen = duplication::screen(*index, device);
        if let Some(shared) = screen.as_ref().ok().and_then(|s| self.duplicates.join(s)) {
            if let Some(n) = self.not_duplicated.get_mut(&panel.id) {
                n.tried = Instant::now();
            }
            return Some(shared);
        }
        if self.not_duplicated.get(&panel.id).is_some_and(|n| !n.due()) {
            return None;
        }
        match screen.and_then(|s| Ok((s, duplication::Duplication::new(*index, device, self.device.as_ref())?))) {
            Ok((screen, d)) => {
                if let Some(n) = self.not_duplicated.get_mut(&panel.id) {
                    n.tried = Instant::now();
                }
                Some(self.duplicates.open(screen, d))
            }
            Err(e) => {
                log::info!("{} is captured with WGC, not duplicated: {e}", panel.id);
                // An entry already there keeps its wait: duplicate_again's probe
                // may just have handed over, and the backoff it had reached is
                // not reset by this failure.
                match self.not_duplicated.get_mut(&panel.id) {
                    Some(n) => n.tried = Instant::now(),
                    None => {
                        self.not_duplicated.insert(panel.id.clone(), NotDuplicated { tried: Instant::now(), wait: AGAIN });
                    }
                }
                None
            }
        }
    }

    /// What kept a screen from being duplicated (a UAC prompt, another program capturing) may
    /// be over: closes its other capture, and that of the other panels of the screen, for
    /// `sync` to duplicate it (once, for all of them).
    #[cfg(windows)]
    fn duplicate_again(&mut self, panel: &PanelConfig) {
        let CaptureSource::Monitor { index, device } = &panel.source else { return };
        if !self.not_duplicated.get(&panel.id).is_some_and(NotDuplicated::due) || !matches!(self.sessions.get(&panel.id), Some(Session::Wgc(_) | Session::Gdi(_))) {
            return;
        }
        let Ok(screen) = duplication::screen(*index, device) else { return };
        let on_screen = |id: &String| {
            matches!(self.sources_by_panel.get(id), Some(CaptureSource::Monitor { index, device }) if duplication::screen(*index, device).is_ok_and(|s| s == screen))
        };
        let (mine, others): (Vec<&String>, Vec<&String>) = self
            .sessions
            .iter()
            .filter(|(_, s)| matches!(s, Session::Wgc(_) | Session::Gdi(_)))
            .map(|(id, _)| id)
            .partition(|id| on_screen(id));
        // Any WGC capture, also of a window and without the cursor, has Windows draw the cursor
        // into the duplicate (measured). Those of this screen's panels end with this one.
        if others.iter().any(|id| matches!(self.sessions.get(*id), Some(Session::Wgc(_)))) {
            return;
        }
        let mine: Vec<String> = mine.into_iter().cloned().collect();
        if duplication::Duplication::new(*index, device, self.device.as_ref()).is_ok() {
            // Opened anew once these are closed: the first picture tells of the cursor.
            for id in mine {
                log::info!("{id} is tried with duplication again");
                self.sessions.remove(&id);
            }
        } else if let Some(n) = self.not_duplicated.get_mut(&panel.id) {
            n.tried = Instant::now();
        }
    }

    /// A screen's duplicate failed: WGC takes over for each panel of it at the next `sync`,
    /// and duplication is tried again for all of them at once.
    #[cfg(windows)]
    fn duplication_failed(&mut self, screen: isize, why: &str) {
        let ids: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| matches!(s, Session::Duplication(d) if *d.key() == screen))
            .map(|(id, _)| id.clone())
            .collect();
        // A duplicate that came back and failed again within SHORT waits twice as long.
        let wait = ids
            .iter()
            .filter_map(|id| self.not_duplicated.get(id))
            .filter(|n| n.tried.elapsed() < SHORT)
            .map(|n| (n.wait * 2).min(AGAIN_MOST))
            .max()
            .unwrap_or(AGAIN);
        let tried = Instant::now();
        for id in ids {
            log::info!("{id} is captured with WGC from now on: {why}");
            self.sessions.remove(&id);
            self.not_duplicated.insert(id, NotDuplicated { tried, wait });
        }
    }

    /// WGC cannot capture a panel's source: GDI does, for a while.
    #[cfg(windows)]
    fn gdi_instead(&mut self, id: &str, wgc: String) {
        self.sessions.remove(id);
        let Some(source) = self.sources_by_panel.get(id) else { return };
        match windows::GdiCapture::new(source, Some(AGAIN)) {
            Ok(g) => {
                // Once per reason: a GDI capture that then fails brings this back every
                // RETRY_AFTER.
                if self.wgc_failed.get(id) != Some(&wgc) {
                    log::warn!("WGC failed for {id}: {wgc}; using GDI");
                    self.wgc_failed.insert(id.to_string(), wgc);
                }
                self.sessions.insert(id.to_string(), Session::Gdi(g));
            }
            Err(e) => self.failed(id, format!("{e} (WGC: {wgc})")),
        }
    }

    /// A source that cannot be opened: shown on the panel, logged when the
    /// reason changes, tried again after RETRY_AFTER.
    fn failed(&mut self, id: &str, why: String) {
        if self.errors.get(id) != Some(&why) {
            log::warn!("capture for {id} cannot start: {why}");
        }
        self.errors.insert(id.to_string(), why);
        self.failed_at.insert(id.to_string(), std::time::Instant::now());
    }

    /// The renderer's device was rebuilt (device lost): start every capture
    /// again on the new one.
    #[cfg(windows)]
    pub fn set_device(&mut self, device: Option<::windows::Win32::Graphics::Direct3D11::ID3D11Device>) {
        self.device = device;
        self.sessions.clear();
        self.failed_at.clear();
        self.errors.clear();
        self.wgc_failed.clear();
        self.not_duplicated.clear();
    }

    pub fn poll(&mut self, id: &str) -> Option<CaptureFrame> {
        let result: anyhow::Result<Option<CaptureFrame>> = match self.sessions.get_mut(id)? {
            Session::Test(t) => Ok(t.poll()),
            #[cfg(windows)]
            Session::Duplication(d) => match d.poll(|d| d.poll().map_err(|e| e.to_string()), duplication::Duplication::latest) {
                Ok(frame) => Ok(frame),
                Err(e) => {
                    let screen = *d.key();
                    self.duplication_failed(screen, &e);
                    return None;
                }
            },
            #[cfg(windows)]
            Session::Wgc(w) => match w.get() {
                Ok(Some(w)) => {
                    w.taken(self.fps);
                    w.poll()
                }
                // Until it is open the panel keeps the picture it has.
                Ok(None) => return None,
                Err(e) => {
                    self.gdi_instead(id, e.to_string());
                    return None;
                }
            },
            #[cfg(windows)]
            Session::Gdi(g) => g.poll(),
        };
        match result {
            Ok(frame) => {
                self.errors.remove(id);
                frame
            }
            Err(e) => {
                // A closed window, a lost device: start this capture again
                // later instead of polling a dead one.
                self.sessions.remove(id);
                self.failed(id, e.to_string());
                None
            }
        }
    }

    /// To be called between two polls, with the time `left` to the next one: a picture that is
    /// about to be taken is to be new.
    pub fn make_room(&mut self, id: &str, left: Duration) {
        #[cfg(windows)]
        if let Some(Session::Wgc(windows::Wgc::Open(w))) = self.sessions.get_mut(id) {
            w.make_room(left);
        }
        #[cfg(not(windows))]
        let _ = (id, left);
    }

    pub fn error(&self, id: &str) -> Option<&String> {
        self.errors.get(id)
    }

    pub fn remove(&mut self, id: &str) {
        self.sessions.remove(id);
        self.sources_by_panel.remove(id);
        self.errors.remove(id);
        self.failed_at.remove(id);
        self.wgc_failed.remove(id);
        self.not_duplicated.remove(id);
    }

    pub fn sources(&self, include_own: bool) -> Vec<crate::state::SourceInfo> {
        #[cfg(windows)]
        {
            windows::enumerate_sources(true, include_own)
        }
        #[cfg(not(windows))]
        {
            let _ = include_own;
            Vec::new()
        }
    }

    pub fn is_test_pattern(&self) -> bool {
        self.test_pattern
    }


    /// Active sessions, held GPU textures, and estimated GPU bytes (for `ASPRENA_PROFILE=1`).
    pub fn gpu_usage(&self) -> (usize, usize, u64) {
        let mut count = 0usize;
        let mut bytes = 0u64;
        // A shared duplicate counts once.
        #[cfg(windows)]
        let mut counted = std::collections::HashSet::new();
        #[cfg(windows)]
        for s in self.sessions.values() {
            let (c, b) = match s {
                Session::Duplication(d) if !counted.insert(d.source_id()) => (0, 0),
                Session::Duplication(d) => d.with(duplication::Duplication::gpu_bytes),
                Session::Wgc(w) => w.gpu_bytes(),
                Session::Test(_) | Session::Gdi(_) => (0, 0),
            };
            count += c;
            bytes += b;
        }
        (self.sessions.len(), count, bytes)
    }

    /// What captures a panel now.
    pub fn way(&self, id: &str) -> &'static str {
        match self.sessions.get(id) {
            #[cfg(windows)]
            Some(Session::Duplication(_)) => "duplication",
            #[cfg(windows)]
            Some(Session::Wgc(_)) => "WGC",
            #[cfg(windows)]
            Some(Session::Gdi(_)) => "GDI",
            Some(Session::Test(_)) => "test",
            None => "none",
        }
    }

    #[cfg(windows)]
    pub fn device(&self) -> Option<&::windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        self.device.as_ref()
    }
}

/// The tests that capture take turns: a screen is duplicated once per program, and WGC changes
/// what a duplicate shows.
#[cfg(all(test, windows))]
static SCREEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_closed_window_is_not_tried_again_at_once() {
        let mut m = CaptureManager::new(None);
        let panel = PanelConfig {
            id: "p".into(),
            source: CaptureSource::Window { hwnd: 0x1234_5678, title: "gone".into(), process: String::new() },
            ..Default::default()
        };
        m.sync(std::slice::from_ref(&panel), |_| true, false, true, false);
        assert_eq!(m.error("p").map(String::as_str), Some("the window was closed"));
        let first = m.failed_at["p"];
        // Within RETRY_AFTER nothing is tried (the time it failed stays).
        m.sync(std::slice::from_ref(&panel), |_| true, false, true, false);
        assert_eq!(m.failed_at["p"], first);
        assert!(m.sessions.is_empty());
    }

    pub(super) fn device() -> Option<::windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        use ::windows::Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*};
        let mut device = None;
        unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None) }.unwrap();
        device
    }

    /// Waits until the WGC captures are open.
    fn settle(m: &mut CaptureManager) {
        let opening = |s: &Session| matches!(s, Session::Wgc(windows::Wgc::Opening(_)));
        for _ in 0..500 {
            let ids: Vec<String> = m.sessions.iter().filter(|(_, s)| opening(s)).map(|(id, _)| id.clone()).collect();
            if ids.is_empty() {
                return;
            }
            ids.iter().for_each(|id| drop(m.poll(id)));
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("WGC did not open within 5 s");
    }

    /// WGC opens without holding up the frame loop; where it cannot, GDI captures.
    #[test]
    fn wgc_opens_on_its_own_thread() {
        let _turn = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let screen = PanelConfig { id: "a".into(), source: CaptureSource::Monitor { index: 0, device: String::new() }, ..Default::default() };
        // The cursor in the picture: never duplicated, so WGC.
        let sync = |m: &mut CaptureManager| m.sync(std::slice::from_ref(&screen), |_| true, false, true, true);
        let mut m = CaptureManager::new(device());
        sync(&mut m);
        assert!(matches!(m.sessions["a"], Session::Wgc(windows::Wgc::Opening(_))));
        settle(&mut m);
        assert!(matches!(m.sessions["a"], Session::Wgc(windows::Wgc::Open(_))));
        // Without a device WGC cannot.
        let mut m = CaptureManager::new(None);
        sync(&mut m);
        settle(&mut m);
        assert!(matches!(m.sessions["a"], Session::Gdi(_)) && m.wgc_failed.contains_key("a"));
    }

    /// After WGC took over, duplication comes back when it can, and is not tried while WGC
    /// captures another panel.
    #[test]
    fn a_screen_is_duplicated_again() {
        let _turn = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let screen = PanelConfig { id: "a".into(), source: CaptureSource::Monitor { index: 0, device: String::new() }, ..Default::default() };
        let mut m = CaptureManager::new(device());
        let sync = |m: &mut CaptureManager| m.sync(std::slice::from_ref(&screen), |_| true, false, true, false);
        sync(&mut m);
        m.sessions.clear();
        m.not_duplicated.insert("a".into(), NotDuplicated { tried: Instant::now(), wait: AGAIN });
        sync(&mut m);
        settle(&mut m);
        assert!(matches!(m.sessions["a"], Session::Wgc(_)));
        m.not_duplicated.get_mut("a").unwrap().wait = Duration::ZERO;
        let other = windows::Wgc::Open(windows::WgcCapture::new(&screen.source, m.device.as_ref(), false).unwrap());
        m.sessions.insert("b".into(), Session::Wgc(other));
        m.duplicate_again(&screen);
        assert!(matches!(m.sessions["a"], Session::Wgc(_)));
        m.sessions.remove("b");
        sync(&mut m);
        assert!(matches!(m.sessions["a"], Session::Duplication(_)));
        // It stays, and gives pictures.
        let mut pictures = 0;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(10));
            sync(&mut m);
            pictures += m.poll("a").is_some() as u32;
        }
        assert!(matches!(m.sessions["a"], Session::Duplication(_)) && pictures > 0);
    }

    /// One screen is duplicated once; its second panel shares the duplicate. Both show it.
    #[test]
    fn a_screen_is_duplicated_once() {
        let _turn = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let screen = |id: &str| PanelConfig { id: id.into(), source: CaptureSource::Monitor { index: 0, device: String::new() }, ..Default::default() };
        let (mut m, panels) = (CaptureManager::new(device()), [screen("a"), screen("b")]);
        m.sync(&panels, |_| true, false, true, false);
        let (Session::Duplication(a), Session::Duplication(b)) = (&m.sessions["a"], &m.sessions["b"]) else { panic!("not duplicated") };
        assert_eq!(a.source_id(), b.source_id());
        let mut first = |id: &str| (0..200).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            // Where Windows draws the cursor into the picture, WGC takes over here.
            m.sync(&panels, |_| true, false, true, false);
            m.poll(id)
        });
        let (a, b) = (first("a").expect("duplicated"), first("b").expect("captured"));
        assert_eq!(a.size(), b.size());
        // The cursor in the picture: not for the duplicate.
        m.sync(&panels, |_| true, false, true, true);
        settle(&mut m);
        assert!(matches!(m.sessions["a"], Session::Wgc(_)));
        // Both fall back to WGC together, and come back together.
        m.sync(&panels, |_| true, false, true, false);
        let Session::Duplication(d) = &m.sessions["a"] else { panic!("not duplicated") };
        let screen = *d.key();
        m.duplication_failed(screen, "test");
        m.sync(&panels, |_| true, false, true, false);
        settle(&mut m);
        assert!(m.sessions.len() == 2 && m.sessions.values().all(|s| matches!(s, Session::Wgc(_))));
        m.not_duplicated.values_mut().for_each(|n| n.wait = Duration::ZERO);
        m.sync(&panels, |_| true, false, true, false);
        assert!(m.sessions.len() == 2 && m.sessions.values().all(|s| matches!(s, Session::Duplication(_))));
    }

    /// Windows draws the cursor into the screen while WGC captures anything; the panel is to
    /// be without it.
    #[test]
    fn no_duplicate_with_the_cursor_in_it() {
        use ::windows::Win32::UI::WindowsAndMessaging::{GetCursorInfo, CURSORINFO, CURSOR_SHOWING};
        let mut c = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let on_screen = unsafe { GetCursorInfo(&mut c) }.is_ok() && c.flags == CURSOR_SHOWING && windows::monitor_rect(0, "").is_some_and(|(x, y, w, h)| (x..x + w).contains(&c.ptScreenPos.x) && (y..y + h).contains(&c.ptScreenPos.y));
        if !on_screen {
            return;
        }
        let _turn = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let device = device();
        let screen = PanelConfig { id: "a".into(), source: CaptureSource::Monitor { index: 0, device: String::new() }, ..Default::default() };
        let (mut other, mut m) = (CaptureManager::new(device.clone()), CaptureManager::new(device));
        other.sync(std::slice::from_ref(&screen), |_| true, false, true, true);
        settle(&mut other);
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            other.poll("a");
            m.sync(std::slice::from_ref(&screen), |_| true, false, true, false);
            m.poll("a");
        }
        settle(&mut m);
        assert!(matches!(m.sessions.get("a"), Some(Session::Wgc(_)) | None));
        // Tried again in vain: the next try is later.
        m.not_duplicated.get_mut("a").unwrap().tried -= AGAIN;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(10));
            other.poll("a");
            m.sync(std::slice::from_ref(&screen), |_| true, false, true, false);
            m.poll("a");
        }
        settle(&mut m);
        assert!(matches!(m.sessions.get("a"), Some(Session::Wgc(_))));
        assert_eq!(m.not_duplicated["a"].wait, AGAIN * 2);
    }

    #[test]
    fn a_panel_not_kept_has_its_capture_closed() {
        let mut m = CaptureManager::new(None);
        let panels: Vec<PanelConfig> = ["a", "b"]
            .map(|id| PanelConfig { id: id.into(), source: CaptureSource::TestPattern, ..Default::default() })
            .into();
        m.sync(&panels, |_| true, true, true, false);
        assert_eq!(m.sessions.len(), 2);
        m.sync(&panels, |i| i == 0, true, true, false);
        assert!(m.sessions.contains_key("a") && !m.sessions.contains_key("b"));
        m.sync(&panels, |_| true, true, true, false);
        assert_eq!(m.sessions.len(), 2);
    }

    #[test]
    fn remove_clears_auxiliary_maps() {
        let mut m = CaptureManager::new(None);
        let panel = PanelConfig { id: "a".into(), source: CaptureSource::TestPattern, ..Default::default() };
        m.sync(std::slice::from_ref(&panel), |_| true, true, true, false);
        m.errors.insert("a".into(), "err".into());
        m.failed_at.insert("a".into(), Instant::now());
        m.wgc_failed.insert("a".into(), "wgc".into());
        m.not_duplicated.insert("a".into(), NotDuplicated { tried: Instant::now(), wait: AGAIN });
        m.remove("a");
        assert!(m.sessions.is_empty());
        assert!(m.sources_by_panel.is_empty());
        assert!(m.errors.is_empty());
        assert!(m.failed_at.is_empty());
        assert!(m.wgc_failed.is_empty());
        assert!(m.not_duplicated.is_empty());
    }

    #[test]
    fn sync_fast_path_detects_source_and_keep_changes() {
        let mut m = CaptureManager::new(None);
        let mut panels = vec![
            PanelConfig { id: "a".into(), source: CaptureSource::TestPattern, ..Default::default() },
        ];
        m.sync(&panels, |_| true, true, true, false);
        assert_eq!(m.sessions.len(), 1);
        // Unchanged frame hits fast path and keeps session.
        m.sync(&panels, |_| true, true, true, false);
        assert_eq!(m.sessions.len(), 1);
        // Source change invalidates and re-syncs.
        panels[0].source = CaptureSource::Monitor { index: 0, device: String::new() };
        m.sync(&panels, |_| true, true, true, false);
        assert_eq!(m.sources_by_panel.get("a"), Some(&panels[0].source));
        // Unkept panel is closed and its auxiliary entries are removed.
        m.sync(&panels, |_| false, true, true, false);
        assert!(m.sessions.is_empty() && m.sources_by_panel.is_empty());
    }
}
