//! Asprena's own GUI (used by the app only, not by plugins).
//!
//! A screen fills a [`DrawList`] with [`Shape`]s; [`Quads`] turns the part that has to be
//! redrawn into one small record per shape, which the GPU draws as it is.

mod answer;
pub mod atlas;
pub mod color;
pub mod controls;
pub mod damage;
pub mod draw;
mod field;
pub mod geom;
pub mod gui;
mod hands;
mod hash;
mod hit;
pub mod input;
pub mod layout;
pub mod number;
pub mod part;
mod picker;
mod pixels;
mod popup;
pub mod region;
pub mod scroll;
pub mod quads;
pub mod text;
#[cfg(test)]
mod tests;

pub use answer::{Answer, Drag, Edited, React};
pub use atlas::Atlas;
pub use color::Color;
pub use controls::{button, check, choice, cut_label, fold, fold_as, label, label_as, list, separator, table, Laid, Look, Looks, PushButton, Style, Words};
pub use damage::Damage;
pub use draw::{Clipped, Corners, DrawList, Glyph, GlyphRun, Points, Shape, Stroke};
pub use field::{field, Field};
pub use geom::{xy, Rect, Xy};
pub use gui::{Gui, Id, Layer, Output};
pub use input::{Act, Button, Event, Hand, Key, Modifiers, Pointer};
pub use layout::Align;
pub use number::{number, slider, Number, Slider};
pub use part::{Frame, Gaps, Padding, Part, Shadow};
pub use picker::color_choice;
pub use region::Region;
pub use scroll::{Scroll, ScrollStyle};
pub use pixels::PixelRect;
pub use quads::{Quad, Quads, Shader};
pub use text::{Family, Text, TextStyle};
