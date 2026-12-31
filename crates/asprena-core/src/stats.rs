use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Rolling {
    values: VecDeque<f32>,
    capacity: usize,
}

impl Default for Rolling {
    fn default() -> Self {
        // As `new(0)`: a window of one. A capacity of 0 would never fill, so
        // nothing would ever be pushed out of it.
        Self::new(1)
    }
}

impl Rolling {
    pub fn new(capacity: usize) -> Self {
        Self {
            values: VecDeque::with_capacity(capacity.max(1)),
            capacity: capacity.max(1),
        }
    }
    pub fn push(&mut self, v: f32) {
        if self.values.len() == self.capacity {
            self.values.pop_front();
        }
        self.values.push_back(v);
    }
    pub fn avg(&self) -> f32 {
        if self.values.is_empty() {
            0.0
        } else {
            self.values.iter().sum::<f32>() / self.values.len() as f32
        }
    }
    pub fn clear(&mut self) {
        self.values.clear();
    }
}

/// A load for display: "42%", or "–" when not measured.
pub fn percent_label(v: Option<f32>) -> String {
    match v {
        Some(p) if p.is_finite() => format!("{:.0}%", p),
        _ => "–".into(),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PerfSnapshot {
    pub fps: f32,
    pub frame_ms_avg: f32,
    pub capture_ms: f32,
    /// Whole GPU / CPU load in percent; `None` when not measured.
    pub gpu_percent: Option<f32>,
    pub cpu_percent: Option<f32>,
    /// The VR game, as SteamVR's compositor sees it.
    pub game: GameFigures,
    /// Dedicated video memory of SteamVR's GPU in bytes: (in use, all of it).
    pub vram: Option<(u64, u64)>,
    pub panels: usize,
    pub dropped: u64,
    /// False while nothing is measured (no SteamVR): the frame figures then
    /// mean nothing and show as "—".
    pub measuring: bool,
}

impl Default for PerfSnapshot {
    fn default() -> Self {
        Self {
            fps: 0.0,
            frame_ms_avg: 0.0,
            capture_ms: 0.0,
            gpu_percent: None,
            cpu_percent: None,
            game: GameFigures::default(),
            vram: None,
            panels: 0,
            dropped: 0,
            measuring: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PerfCounters {
    frame: Rolling,
    capture: Rolling,
    fps_window_start: Instant,
    fps_frames: u32,
    fps: f32,
    pub dropped: u64,
    pub frame_count: u64,
    pub ui_renders: u64,
    /// Set by the app from its background reader; `None` when not measured.
    pub cpu_percent: Option<f32>,
    pub gpu_percent: Option<f32>,
    /// Set by the app while a view shows them.
    pub game: GameFigures,
    pub vram: Option<(u64, u64)>,
    /// Frames are counted only while this is set (see `PerfSnapshot::measuring`).
    pub measuring: bool,
}

impl Default for PerfCounters {
    fn default() -> Self {
        Self::new()
    }
}

impl PerfCounters {
    pub fn new() -> Self {
        Self {
            frame: Rolling::new(240),
            capture: Rolling::new(60),
            fps_window_start: Instant::now(),
            fps_frames: 0,
            fps: 0.0,
            dropped: 0,
            frame_count: 0,
            ui_renders: 0,
            cpu_percent: None,
            gpu_percent: None,
            game: GameFigures::default(),
            vram: None,
            measuring: false,
        }
    }

    pub fn frame(&mut self, dt: f32, target_fps: u32) {
        if !self.measuring {
            return;
        }
        self.frame_count = self.frame_count.wrapping_add(1);
        let ms = dt * 1000.0;
        self.frame.push(ms);
        self.fps_frames += 1;
        let elapsed = self.fps_window_start.elapsed();
        if elapsed >= Duration::from_millis(500) {
            self.fps = self.fps_frames as f32 / elapsed.as_secs_f32();
            self.fps_frames = 0;
            self.fps_window_start = Instant::now();
        }
        let budget = 1000.0 / target_fps.max(1) as f32;
        if ms > budget * 1.25 {
            self.dropped += 1;
        }
    }

    pub fn capture(&mut self, seconds: f32) {
        if self.measuring {
            self.capture.push(seconds * 1000.0);
        }
    }

    pub fn snapshot(&self, panels: usize) -> PerfSnapshot {
        PerfSnapshot {
            fps: self.fps,
            frame_ms_avg: self.frame.avg(),
            capture_ms: self.capture.avg(),
            gpu_percent: self.gpu_percent,
            cpu_percent: self.cpu_percent,
            game: self.game,
            vram: self.vram,
            panels,
            dropped: self.dropped,
            measuring: self.measuring,
        }
    }

    pub fn reset(&mut self) {
        self.frame.clear();
        self.capture.clear();
        self.dropped = 0;
        self.frame_count = 0;
        self.ui_renders = 0;
        self.fps_window_start = Instant::now();
        self.fps_frames = 0;
        self.fps = 0.0;
    }
}

/// How the VR game runs, from SteamVR's compositor. `None` where it can't be told (no
/// game, no SteamVR, or not read yet).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GameFigures {
    /// Frames the game makes a second.
    pub fps: Option<f32>,
    /// The headset's refresh rate: the frame rate to reach.
    pub refresh_hz: Option<f32>,
    /// GPU time of a frame in ms (the game's drawing and the compositor's after it).
    pub gpu_ms: Option<f32>,
}

impl GameFigures {
    /// Time a frame may take at the refresh rate, in ms.
    pub fn budget_ms(&self) -> Option<f32> {
        self.refresh_hz.filter(|&hz| hz.is_finite() && hz > 0.0).map(|hz| 1000.0 / hz)
    }
}

/// One of the game's recent frames as the compositor reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GameFrame {
    /// When it was shown, in seconds (the compositor's own clock).
    pub time_s: f64,
    /// Time between the game's last two frames (its WaitGetPoses calls), ms; 0 when unknown.
    pub interval_ms: f32,
    /// GPU time of the frame, ms; 0 when unknown.
    pub gpu_ms: f32,
}

/// The game's frame rate and GPU time over the frames of the last `window_s` seconds
/// (counted back from the newest). `None` for a figure no frame reports.
pub fn game_rate(frames: &[GameFrame], window_s: f64) -> (Option<f32>, Option<f32>) {
    let Some(newest) = frames.iter().map(|f| f.time_s).reduce(f64::max) else {
        return (None, None);
    };
    let recent = || frames.iter().filter(move |f| f.time_s > newest - window_s);
    let avg = |values: &mut dyn Iterator<Item = f32>| {
        let (sum, n) = values.filter(|v| v.is_finite() && *v > 0.0).fold((0.0f64, 0u32), |(s, n), v| (s + v as f64, n + 1));
        (n > 0).then(|| (sum / n as f64) as f32)
    };
    let interval = avg(&mut recent().map(|f| f.interval_ms));
    let gpu = avg(&mut recent().map(|f| f.gpu_ms));
    (interval.map(|ms| 1000.0 / ms), gpu)
}

/// Turns readings of the compositor, taken about once a second, into [`GameFigures`].
#[derive(Clone, Debug, Default)]
pub struct GameTracker {
    newest: Option<u32>,
}

impl GameTracker {
    /// One reading: the newest frame's index and the recent frames (see [`game_rate`]),
    /// the refresh rate, and whether a game is running at all.
    pub fn update(
        &mut self,
        newest: Option<u32>,
        frames: &[GameFrame],
        refresh_hz: Option<f32>,
        has_game: bool,
    ) -> GameFigures {
        if !has_game {
            self.clear();
            return GameFigures { refresh_hz, ..GameFigures::default() };
        }
        // No new frame since the last reading: the game is not drawing (loading, or
        // stuck), and the frames reported are old.
        let fresh = newest.is_some() && newest != self.newest;
        self.newest = newest;
        let (fps, gpu_ms) = if fresh { game_rate(frames, 1.0) } else { (None, None) };
        GameFigures { fps, refresh_hz, gpu_ms }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// "88/90": the game's frame rate over the refresh rate; "–" when not known.
pub fn fps_label(g: &GameFigures) -> String {
    match (g.fps, g.refresh_hz) {
        (Some(fps), Some(hz)) => format!("{:.0}/{:.0}", fps.min(hz), hz),
        (Some(fps), None) => format!("{:.0}", fps),
        _ => "–".into(),
    }
}

/// "10.2/11.1": the GPU time over the time a frame may take, in ms; "–" when not known.
pub fn gpu_ms_label(g: &GameFigures) -> String {
    match (g.gpu_ms, g.budget_ms()) {
        (Some(ms), Some(budget)) => format!("{:.1}/{:.1}", ms, budget),
        (Some(ms), None) => format!("{:.1}", ms),
        _ => "–".into(),
    }
}

/// "6.1/12.0": video memory in use over all of it, in GB; "–" when not known.
pub fn vram_label(v: Option<(u64, u64)>) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    match v {
        Some((used, total)) if total > 0 => format!("{:.1}/{:.1}", used as f64 / GB, total as f64 / GB),
        _ => "–".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(time_s: f64, interval_ms: f32, gpu_ms: f32) -> GameFrame {
        GameFrame { time_s, interval_ms, gpu_ms }
    }

    #[test]
    fn game_rate_over_the_last_second() {
        // An old slow frame falls outside the window; unknown values (0) are left out.
        let frames = [
            frame(9.0, 50.0, 40.0),
            frame(10.1, 11.0, 9.0),
            frame(10.5, 0.0, 0.0),
            frame(11.0, 12.0, 11.0),
        ];
        let (fps, gpu) = game_rate(&frames, 1.0);
        assert!((fps.unwrap() - 1000.0 / 11.5).abs() < 0.01);
        assert!((gpu.unwrap() - 10.0).abs() < 0.001);
        assert_eq!(game_rate(&[], 1.0), (None, None));
        assert_eq!(game_rate(&[frame(1.0, 0.0, 0.0)], 1.0), (None, None));
    }

    #[test]
    fn tracker_reads_only_new_frames() {
        let mut t = GameTracker::default();
        let frames = [frame(10.0, 11.0, 9.0), frame(10.5, 11.0, 9.0)];
        let first = t.update(Some(5), &frames, Some(90.0), true);
        assert!(first.fps.is_some() && first.gpu_ms.is_some());
        assert_eq!(first.refresh_hz, Some(90.0));
        // The same newest frame again: nothing new is drawn.
        let still = t.update(Some(5), &frames, Some(90.0), true);
        assert_eq!((still.fps, still.gpu_ms), (None, None));
        // No game: only the refresh rate, and the next game starts afresh.
        let none = t.update(Some(6), &frames, Some(90.0), false);
        assert_eq!(none, GameFigures { refresh_hz: Some(90.0), ..Default::default() });
        assert_eq!(t.update(Some(7), &frames, Some(90.0), true).fps, first.fps);
    }

    #[test]
    fn a_default_rolling_window_is_bounded() {
        let mut r = Rolling::default();
        for v in 0..300 {
            r.push(v as f32);
        }
        assert_eq!(r.avg(), 299.0, "only the last value is kept, as with new(0)");
    }

    #[test]
    fn counters_count_only_while_measuring() {
        let mut c = PerfCounters::new();
        c.frame(0.01, 90);
        c.capture(0.005);
        let s = c.snapshot(0);
        assert_eq!((c.frame_count, s.frame_ms_avg, s.capture_ms), (0, 0.0, 0.0));
        c.measuring = true;
        c.frame(0.01, 90);
        c.capture(0.005);
        let s = c.snapshot(0);
        assert_eq!(c.frame_count, 1);
        assert!((s.frame_ms_avg - 10.0).abs() < 0.001 && (s.capture_ms - 5.0).abs() < 0.001);
    }

    #[test]
    fn labels() {
        let g = GameFigures { fps: Some(88.4), refresh_hz: Some(90.0), gpu_ms: Some(10.24) };
        assert_eq!(fps_label(&g), "88/90");
        assert_eq!(gpu_ms_label(&g), "10.2/11.1");
        assert_eq!(fps_label(&GameFigures::default()), "–");
        assert_eq!(gpu_ms_label(&GameFigures { gpu_ms: Some(5.0), ..Default::default() }), "5.0");
        let gb = 1024 * 1024 * 1024;
        assert_eq!(vram_label(Some((6 * gb + gb / 10, 12 * gb))), "6.1/12.0");
        assert_eq!(vram_label(Some((0, 0))), "–");
        assert_eq!(vram_label(None), "–");
    }
}
