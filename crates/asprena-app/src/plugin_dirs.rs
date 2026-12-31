//! Where plugins are looked for: beside the exe, then the user's plugin folder.
use std::path::PathBuf;

use asprena_core::config::AppPaths;

/// The folders beside the exe: the plugins that come with it, and `plugins`.
pub fn beside_exe(paths: &AppPaths) -> Vec<PathBuf> {
    [asprena_core::install::SHIPPED_PLUGINS_DIR, "plugins"].map(|d| paths.exe_dir.join(d)).into()
}

/// The folders searched for plugins, in order, without repeats.
pub fn plugin_dirs(paths: &AppPaths) -> Vec<PathBuf> {
    let mut dirs = beside_exe(paths);
    dirs.retain(|d| d.exists() && *d != paths.plugin_dir);
    dirs.push(paths.plugin_dir.clone());
    dirs
}
