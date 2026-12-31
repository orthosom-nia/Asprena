#[derive(Clone, Debug, Default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    pub position_sec: f32,
    pub duration_sec: f32,
}

impl NowPlaying {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.app.is_empty()
    }
    pub fn progress(&self) -> f32 {
        if self.duration_sec <= 0.0 {
            0.0
        } else {
            (self.position_sec / self.duration_sec).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BatteryState {
    pub hmd: Option<f32>,
    pub left: Option<f32>,
    pub right: Option<f32>,
}
