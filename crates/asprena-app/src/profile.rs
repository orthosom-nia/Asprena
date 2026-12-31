//! Where a frame's time goes, for finding what to make lighter. Only with the
//! environment variable `ASPRENA_PROFILE=1`: every 10 seconds one log line gives,
//! per stage, the average and the longest time in a frame. Otherwise every call is a
//! check of one bool.
//!
//! The loop moves from stage to stage with [`Profile::enter`]; the time since the last
//! move goes to the stage that was running. The time between two ticks is `idle`
//! (waiting for the next frame or a message).

use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Between ticks: waiting.
    Idle,
    /// The tick's own bookkeeping not listed below.
    Other,
    /// Reading SteamVR (poses, buttons, events) and keeping the connection.
    VrInput,
    /// Taking the new frames of the captured windows.
    Capture,
    /// Calling the plugins (frame, panels, keys, notifications).
    Plugins,
    /// Laying out the VR surfaces, lasers and pointers; acting on the UI's actions.
    Layout,
    /// Building the GUI of the VR surfaces (what to draw).
    GuiBuild,
    /// Drawing the VR surfaces on the GPU.
    Draw,
    /// Handing pictures and placements to SteamVR (and the plugins' screens).
    Submit,
    /// The desktop window.
    Desktop,
}

const STAGES: [Stage; 10] = [
    Stage::Idle,
    Stage::Other,
    Stage::VrInput,
    Stage::Capture,
    Stage::Plugins,
    Stage::Layout,
    Stage::GuiBuild,
    Stage::Draw,
    Stage::Submit,
    Stage::Desktop,
];
const N: usize = STAGES.len();
const REPORT_EVERY: Duration = Duration::from_secs(10);

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Stage::Idle => "idle",
            Stage::Other => "other",
            Stage::VrInput => "vr_input",
            Stage::Capture => "capture",
            Stage::Plugins => "plugins",
            Stage::Layout => "layout",
            Stage::GuiBuild => "gui_build",
            Stage::Draw => "draw",
            Stage::Submit => "submit",
            Stage::Desktop => "desktop",
        }
    }
}

pub struct Profile {
    on: bool,
    stage: Stage,
    since: Instant,
    /// This frame's time per stage.
    frame: [Duration; N],
    sum: [Duration; N],
    max: [Duration; N],
    frames: u32,
    report_from: Instant,
}

impl Profile {
    pub fn from_env() -> Self {
        let on = std::env::var_os("ASPRENA_PROFILE").is_some_and(|v| v == "1");
        if on {
            log::info!("profile: on (ASPRENA_PROFILE=1), a line every {}s", REPORT_EVERY.as_secs());
        }
        Self::new(on)
    }

    pub fn on(&self) -> bool {
        self.on
    }

    fn new(on: bool) -> Self {
        let now = Instant::now();
        Self {
            on,
            stage: Stage::Idle,
            since: now,
            frame: [Duration::ZERO; N],
            sum: [Duration::ZERO; N],
            max: [Duration::ZERO; N],
            frames: 0,
            report_from: now,
        }
    }

    /// The loop goes on with `stage`.
    #[inline]
    pub fn enter(&mut self, stage: Stage) {
        if self.on {
            self.enter_at(stage, Instant::now());
        }
    }

    fn enter_at(&mut self, stage: Stage, now: Instant) {
        self.frame[self.stage as usize] += now.saturating_duration_since(self.since);
        self.since = now;
        self.stage = stage;
    }

    /// The tick is over: its times are added up (the wait until the next is `idle`, and
    /// counts with the next frame). Every [`REPORT_EVERY`] a line goes to the log, and
    /// true is returned (the caller may log more then).
    #[inline]
    pub fn end_frame(&mut self) -> bool {
        if self.on {
            if let Some(line) = self.end_frame_at(Instant::now()) {
                log::info!("{line}");
                return true;
            }
        }
        false
    }

    fn end_frame_at(&mut self, now: Instant) -> Option<String> {
        self.enter_at(Stage::Idle, now);
        for i in 0..N {
            self.sum[i] += self.frame[i];
            self.max[i] = self.max[i].max(self.frame[i]);
        }
        self.frame = [Duration::ZERO; N];
        self.frames += 1;
        let span = now.saturating_duration_since(self.report_from);
        if span < REPORT_EVERY {
            return None;
        }
        if span > REPORT_EVERY * 3 {
            // The process was paused (sleep, debugger, a long stall): the
            // window is mostly that pause, so its averages say nothing
            // about frames. Discard it and start a fresh window.
            self.sum = [Duration::ZERO; N];
            self.max = [Duration::ZERO; N];
            self.frames = 0;
            self.report_from = now;
            return None;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let mut line = format!("profile {:.1}s {} frames, ms per frame avg/max:", span.as_secs_f64(), self.frames);
        for (i, s) in STAGES.iter().enumerate() {
            line.push_str(&format!(
                " {} {:.3}/{:.2}",
                s.name(),
                ms(self.sum[i]) / self.frames as f64,
                ms(self.max[i])
            ));
        }
        self.sum = [Duration::ZERO; N];
        self.max = [Duration::ZERO; N];
        self.frames = 0;
        self.report_from = now;
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_does_nothing() {
        let mut p = Profile::new(false);
        p.enter(Stage::Draw);
        p.end_frame();
        assert_eq!(p.frames, 0);
        assert_eq!(p.stage, Stage::Idle);
    }

    #[test]
    fn time_goes_to_the_running_stage() {
        let mut p = Profile::new(true);
        let t0 = p.since;
        let ms = Duration::from_millis;
        p.enter_at(Stage::Other, t0 + ms(5)); // 5 ms idle before the tick
        p.enter_at(Stage::Draw, t0 + ms(6));
        p.enter_at(Stage::Other, t0 + ms(9));
        assert!(p.end_frame_at(t0 + ms(10)).is_none());
        assert_eq!(p.sum[Stage::Idle as usize], ms(5));
        assert_eq!(p.sum[Stage::Other as usize], ms(2));
        assert_eq!(p.sum[Stage::Draw as usize], ms(3));
        p.enter_at(Stage::Draw, t0 + ms(11));
        p.enter_at(Stage::Other, t0 + ms(12));
        let line = p.end_frame_at(t0 + REPORT_EVERY + ms(20)).expect("a report");
        // Draw: 3 ms and 1 ms over 2 frames.
        assert!(line.contains(" 2 frames"), "{line}");
        assert!(line.contains(" draw 2.000/3.00"), "{line}");
        assert_eq!(p.frames, 0);
    }

    #[test]
    fn a_long_pause_discards_the_window() {
        let mut p = Profile::new(true);
        let t0 = p.since;
        let ms = Duration::from_millis;
        p.enter_at(Stage::Draw, t0 + ms(5));
        // A minute later (sleep / stall): no report full of idle time.
        assert!(p.end_frame_at(t0 + Duration::from_secs(60)).is_none());
        assert_eq!(p.frames, 0);
        // The next window reports normally.
        p.enter_at(Stage::Draw, t0 + Duration::from_secs(60) + ms(1));
        p.enter_at(Stage::Other, t0 + Duration::from_secs(60) + ms(3));
        let line = p.end_frame_at(t0 + Duration::from_secs(60) + REPORT_EVERY + ms(10)).expect("a report");
        assert!(line.contains(" 1 frames"), "{line}");
    }
}
