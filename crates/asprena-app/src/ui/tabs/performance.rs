use asprena_core::config::Config;
use asprena_core::stats::{fps_label, gpu_ms_label, percent_label, vram_label};
use asprena_core::theme::Theme;
use asprena_gui::{button, table, xy, Part, Style};

use crate::state::{AppState, UiAction};
use crate::ui::parts::{self, combo, section};

/// The settings that weigh looks against load, all at once. They are only written: what is in
/// use is told from the values.
struct Preset {
    name: &'static str,
    capture_fps: u32,
    render_scale: f32,
    fps: u32,
}

/// The second one is as Asprena comes.
const PRESETS: [Preset; 2] = [
    Preset { name: "general.mode_light", capture_fps: 15, render_scale: 1.0, fps: 45 },
    Preset { name: "general.mode_standard", capture_fps: 30, render_scale: 1.15, fps: 90 },
];

impl Preset {
    fn is_in(&self, c: &Config) -> bool {
        (c.capture.target_fps, c.performance.target_fps) == (self.capture_fps, self.fps)
            && !parts::moved(c.appearance.render_scale, self.render_scale)
    }
    fn put_in(&self, c: &mut Config) {
        (c.capture.target_fps, c.performance.target_fps) = (self.capture_fps, self.fps);
        c.appearance.render_scale = self.render_scale;
    }
}

/// The list of the presets, for the General tab.
pub fn mode(p: &mut Part, state: &mut AppState, theme: &Theme) {
    let mut now = PRESETS.iter().position(|preset| preset.is_in(&state.cfg));
    let mut options: Vec<_> = PRESETS.iter().enumerate().map(|(i, preset)| (Some(i), state.t(preset.name))).collect();
    if now.is_none() {
        options.push((None, state.t("general.mode_custom")));
    }
    // No button to put it back: that would overwrite three settings at one press.
    let usual = now;
    if combo(p, theme, state.t("general.mode"), &mut now, usual, &options) {
        if let Some(i) = now {
            PRESETS[i].put_in(&mut state.cfg);
            state.mark_dirty();
        }
    }
}

/// What was measured, for the About tab.
pub fn measured(p: &mut Part, state: &mut AppState, theme: &Theme) {
    section(p, theme, state.t("performance.measured"), |p| {
        let perf = &state.perf;
        // Without SteamVR nothing is measured: the frame figures show "—".
        let measured = |v: String| if perf.measuring { v } else { "—".to_string() };
        let rows = [
            ("performance.game_fps", fps_label(&perf.game)),
            ("performance.game_gpu_ms", gpu_ms_label(&perf.game)),
            ("performance.vram", vram_label(perf.vram)),
            ("performance.fps", measured(format!("{:.1}", perf.fps))),
            ("performance.frame_ms", measured(format!("{:.2} ms", perf.frame_ms_avg))),
            ("performance.capture_ms", measured(format!("{:.2} ms", perf.capture_ms))),
            ("performance.gpu_usage", percent_label(perf.gpu_percent)),
            ("performance.cpu_usage", percent_label(perf.cpu_percent)),
            ("performance.panels", perf.panels.to_string()),
            ("performance.dropped", measured(perf.dropped.to_string())),
        ];
        let rows = rows.each_ref().map(|(key, value)| [state.t(key).into(), Style::USUAL.color(parts::dim(theme, 0.93)).of(value)]);
        table(p, xy(20.0, 10.0), false, &rows);
        if button(p, state.t("performance.reset_stats")).clicked {
            state.push_action(UiAction::ResetPerf);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_preset_is_what_asprena_comes_with() {
        let mut c = Config::default();
        assert_eq!(PRESETS.each_ref().map(|p| p.is_in(&c)), [false, true]);
        PRESETS[0].put_in(&mut c);
        assert_eq!(PRESETS.each_ref().map(|p| p.is_in(&c)), [true, false]);
    }
}
