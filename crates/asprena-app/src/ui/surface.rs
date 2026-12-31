use std::time::Duration;

use asprena_gui::{xy, Event, Xy};

use super::own::Own;
use crate::state::AppState;

/// One surface: its screen, and what the pointers and the keys did since it was built.
pub struct Surface {
    pub own: Own,
    pub size: (u32, u32),
    pub events: Vec<Event>,
    /// Pixels per UI point: 2.0 renders the same layout at twice the
    /// resolution (used for the wrist menu, which is seen up close).
    pub ppp: f32,
    /// Apply the text size setting.
    scale_text: bool,
}

impl Surface {
    pub fn new(size: (u32, u32), own: Own) -> Self {
        Self { own, size, events: Vec::new(), ppp: 1.0, scale_text: true }
    }

    pub fn without_text_scale(mut self) -> Self {
        self.scale_text = false;
        self
    }

    pub fn with_ppp(mut self, ppp: f32) -> Self {
        self.ppp = ppp.max(0.5);
        self
    }

    /// Positions arrive in surface pixels; the screen wants points.
    fn points(&self, p: Xy) -> Xy {
        let s = 1.0 / self.ppp;
        xy(p.x * s, p.y * s)
    }

    /// A list longer than its place is at `at` (in surface pixels), as the screen was last built.
    pub fn can_scroll_at(&self, at: Xy) -> bool {
        self.own.can_scroll_at(self.points(at))
    }

    pub fn push(&mut self, event: Event) {
        self.events.push(match event {
            Event::PointerMoved(hand, p) => Event::PointerMoved(hand, self.points(p)),
            Event::PointerButton { hand, pos, button, pressed } => Event::PointerButton { hand, pos: self.points(pos), button, pressed },
            e => e,
        });
    }

    /// Instead of `build`, when at most pointers moved: see `Own::move_cursors`.
    pub fn move_cursors(&mut self, cursors: &[Xy], now_secs: f64) -> bool {
        let moves = self.own.move_cursors(&self.events, cursors, now_secs);
        if moves {
            self.events.clear();
        }
        moves
    }

    /// Builds the screen. `cursors`: where the hands point, in points. Returns after how long
    /// it wants to be built again.
    pub fn build(&mut self, state: &mut AppState, cursors: &[Xy], now_secs: f64) -> Duration {
        let events = std::mem::take(&mut self.events);
        let after = self.own.build(state, self.size, self.ppp, self.scale_text, events, cursors, now_secs);
        after.map_or(Duration::MAX, Duration::from_secs_f64)
    }
}
