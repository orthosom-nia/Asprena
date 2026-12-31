//! Asprena core.
//!
//! This crate is deliberately platform independent. It contains configuration,
//! profile handling, the virtual keyboard model, notification journal, pointer
//! math and the plugin protocol. The Windows-specific renderer/OpenVR backend
//! lives in `asprena-app`.

pub mod bindings;
pub mod config;
pub mod i18n;
pub mod install;
pub mod keyboard;
pub mod math;
pub mod media;
pub mod notifications;
pub mod pc_keyboard;
pub mod plugin;
pub mod safefs;
pub mod startup;
pub mod stats;
pub mod theme;
pub mod time;
pub mod uac;
pub mod update;
pub mod util;
pub mod wrist_place;

pub use config::{AppPaths, Config, ConfigStore};
pub use theme::{Accent, Theme, ThemeMode};
