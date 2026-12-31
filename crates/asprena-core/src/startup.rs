//! Whether Asprena opens its desktop window when it starts, the parts that do
//! not need Windows.
//!
//! Started by hand (the exe, the Start menu) with SteamVR not running, the
//! window opens as before. It stays closed (only the tray icon) when:
//!
//! - SteamVR already runs when Asprena starts (checked before the window is
//!   made): Asprena is then used in VR, where the window is not seen;
//! - SteamVR started it (`"arguments"` in `assets/asprena.vrmanifest`).
//!
//! Windows sign-in never starts Asprena itself, only a look for an update that ends by itself
//! ([`SIGN_IN_ARG`], asprena-app/src/update.rs).
//!
//! A copy started by another copy (the installed one after a downloaded one
//! handed over, the elevated one the admin task starts, a restart after an
//! install or after turning admin mode on) does not decide again: the first
//! copy passes its decision on ([`NO_WINDOW_ARG`] on the command line, or the
//! [`NO_WINDOW_MARK`] file for the admin task, which takes no arguments).

use std::time::Duration;

/// On the "Check for updates at Windows sign-in" entry (`HKCU\…\Run\Asprena`).
pub const SIGN_IN_ARG: &str = "--autostart";
/// Started by an Asprena that ends with SteamVR and found a new version meanwhile
/// (asprena-app/src/update.rs, `after_vr`).
pub const AFTER_VR_ARG: &str = "--update-after-vr";
/// In `assets/asprena.vrmanifest`: SteamVR started this copy.
pub const STEAMVR_ARG: &str = "--steamvr";
/// Passed by the first copy to the copy it hands over to: start without the window.
pub const NO_WINDOW_ARG: &str = "--no-window";
/// For the admin task's elevated copy, which gets no arguments from the
/// copy that starts it: this empty file in the settings folder means "start
/// without the window". The elevated copy reads it once and deletes it.
pub const NO_WINDOW_MARK: &str = "start-without-window";
/// In the settings folder: the look at sign-in found an update, for the copy it starts. A file, as
/// the admin task's copy gets no arguments.
pub const UPDATE_MARK: &str = "start-for-update";
/// How old these marks may be. Older, it was left by a start that
/// failed and must not hide the window of a later start.
pub const MARK_FRESH_FOR: Duration = Duration::from_secs(60);

/// How this copy was started, from its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// By hand: the exe, a shortcut, the Start menu.
    Manual,
    /// By SteamVR (its manifest, "Start with SteamVR" or the dashboard).
    SteamVr,
}

impl Launch {
    pub fn from_args<S: AsRef<str>>(args: &[S]) -> Self {
        if args.iter().any(|a| a.as_ref() == STEAMVR_ARG) {
            Launch::SteamVr
        } else {
            Launch::Manual
        }
    }
}

/// Whether the first copy (not one started by another copy) opens its window.
/// `steamvr_running` is only asked for a manual start.
pub fn first_copy_shows_window(launch: Launch, steamvr_running: impl FnOnce() -> bool) -> bool {
    launch == Launch::Manual && !steamvr_running()
}

/// Whether a copy started by another copy opens its window: yes, unless the
/// first copy said not to (on the command line, or with a fresh mark).
pub fn handed_copy_shows_window<S: AsRef<str>>(args: &[S], mark_age: Option<Duration>) -> bool {
    !args.iter().any(|a| a.as_ref() == NO_WINDOW_ARG) && !mark_age.is_some_and(mark_is_fresh)
}

/// Whether a [`NO_WINDOW_MARK`] written `age` ago still counts. A mark from
/// the future (the clock was set back) does not.
pub fn mark_is_fresh(age: Duration) -> bool {
    age <= MARK_FRESH_FOR
}

/// SteamVR's processes: either one running means SteamVR runs (vrmonitor is
/// up first while it starts, vrserver while it runs).
pub const STEAMVR_PROCESSES: &[&str] = &["vrserver.exe", "vrmonitor.exe"];

/// The value of the sign-in entry for `exe`.
pub fn sign_in_entry(exe: &str) -> String {
    format!("\"{exe}\" {SIGN_IN_ARG}")
}

/// The exe a sign-in entry starts: the quoted path of
/// [`sign_in_entry`], or an older entry without arguments (quoted or not).
pub fn sign_in_entry_exe(value: &str) -> &str {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_from_args() {
        assert_eq!(Launch::from_args::<&str>(&[]), Launch::Manual);
        assert_eq!(Launch::from_args(&["--no-vr"]), Launch::Manual);
        assert_eq!(Launch::from_args(&[STEAMVR_ARG]), Launch::SteamVr);
        // Only whole arguments count.
        assert_eq!(Launch::from_args(&["--steamvr-x", "x--steamvr"]), Launch::Manual);
    }

    #[test]
    fn first_copy() {
        // By hand without SteamVR: the window opens as before.
        assert!(first_copy_shows_window(Launch::Manual, || false));
        // By hand with SteamVR running: no window.
        assert!(!first_copy_shows_window(Launch::Manual, || true));
        // Started by SteamVR: no window, and SteamVR is not looked for.
        assert!(!first_copy_shows_window(Launch::SteamVr, || panic!("not asked")));
    }

    #[test]
    fn handed_copy() {
        let none: [&str; 0] = [];
        // A restart after an install or after turning admin mode on: shown.
        assert!(handed_copy_shows_window(&none, None));
        assert!(handed_copy_shows_window(&["--handed-over"], None));
        // The first copy said no window.
        assert!(!handed_copy_shows_window(&[NO_WINDOW_ARG, "--handed-over"], None));
        assert!(!handed_copy_shows_window(&none, Some(Duration::from_secs(2))));
        assert!(!handed_copy_shows_window(&none, Some(MARK_FRESH_FOR)));
        // A mark left by an earlier start that failed: ignored.
        assert!(handed_copy_shows_window(&none, Some(MARK_FRESH_FOR + Duration::from_secs(1))));
        assert!(handed_copy_shows_window(&none, Some(Duration::from_secs(3600))));
    }

    #[test]
    fn sign_in_entry_round_trip() {
        let exe = r"C:\Program Files\Asprena\asprena.exe";
        let v = sign_in_entry(exe);
        assert_eq!(v, r#""C:\Program Files\Asprena\asprena.exe" --autostart"#);
        assert_eq!(sign_in_entry_exe(&v), exe);
        // Entries written before the argument.
        assert_eq!(sign_in_entry_exe(&format!("\"{exe}\"")), exe);
        assert_eq!(sign_in_entry_exe(&format!("  \"{exe}\"  ")), exe);
        assert_eq!(sign_in_entry_exe(r"C:\Asprena\asprena.exe"), r"C:\Asprena\asprena.exe");
        // A broken quote: the rest is taken as the path.
        assert_eq!(sign_in_entry_exe(r#""C:\A\asprena.exe"#), r"C:\A\asprena.exe");
    }
}
