//! What a widget reacts to, and what it is told.

use crate::geom::{xy, Rect, Xy};
use crate::gui::Id;
use crate::input::Hand;

/// What the pointer can do with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum React {
    /// It only knows that it is pointed at.
    #[default]
    Point,
    Click,
    /// It follows at once.
    Drag,
    /// A drag begins when the press leaves its spot.
    Both,
}

impl React {
    pub fn clicks(self) -> bool {
        matches!(self, Self::Click | Self::Both)
    }
    pub fn drags(self) -> bool {
        matches!(self, Self::Drag | Self::Both)
    }
}

/// What happened to a widget, from where it was in the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Answer {
    pub id: Id,
    /// Its whole place, also what cannot be seen of it.
    pub rect: Rect,
    /// It is not switched off.
    pub on: bool,
    pub clicked: bool,
    pub pointed: bool,
    pub held: bool,
    pub drag: Drag,
    /// A pointer is on it, whatever else that does, and also if it is switched off.
    pub touched: bool,
    /// The press on it came to nothing. Told once.
    pub cancelled: bool,
    /// Who uses it, else who points at it.
    pub hand: Option<Hand>,
    /// Where the pointer acts on it: while held, when clicked, and at the end of a drag.
    pub at: Option<Xy>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drag {
    pub on: bool,
    /// In this frame.
    pub began: bool,
    /// In this frame, by letting go.
    pub ended: bool,
    /// Movement in this frame.
    pub by: Xy,
}

/// Of something that was not built.
impl Default for Answer {
    fn default() -> Self {
        let rect = Rect::corners(Xy::ZERO, xy(0.0, 0.0));
        Self { id: Id::default(), rect, on: false, clicked: false, pointed: false, held: false, drag: Drag::default(), touched: false, cancelled: false, hand: None, at: None }
    }
}

/// The answer of what shows a value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edited {
    /// By the user, in this build.
    pub changed: bool,
    pub answer: Answer,
}
