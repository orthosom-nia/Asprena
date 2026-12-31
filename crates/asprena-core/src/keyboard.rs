//! Named keys: what the PC keyboard sends to Asprena's own text fields and to plugin
//! apps, and what bindings press on the desktop.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyCode {
    Backspace,
    Enter,
    Tab,
    Escape,
    Space,
    Shift,
    CapsLock,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Insert,
    Ctrl,
    Alt,
    Meta,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}
