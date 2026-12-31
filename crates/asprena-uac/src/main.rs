//! Asprena UAC helper.
//!
//! The UAC prompt appears on the secure desktop, which only SYSTEM can see
//! and click. This exe, installed under Program Files as a Windows service when
//! admin mode is turned on, keeps a small SYSTEM process in the user's session
//! while Asprena uses it. While a prompt is up,
//! that process captures its monitor with Desktop Duplication, gives the
//! picture to Asprena and replays Asprena's pointer and keys there, so the
//! prompt can be seen and answered in VR. The rest of the time it waits.
//!
//! Only an elevated Asprena (admin mode) in the same session may connect:
//! it can already act as admin, so answering a prompt gives it nothing new.
//!
//! Modes:
//!   service   - run by the service manager (installed and started by Asprena)
//!   helper    - started by the service as SYSTEM in the console session
//!   --version - print the version
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod helper;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod sec;
#[cfg(windows)]
mod service;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "--version" {
        println!("asprena-uac {} (protocol {})", env!("CARGO_PKG_VERSION"), asprena_core::uac::VERSION);
        return;
    }
    #[cfg(windows)]
    {
        let code = match mode.as_str() {
            "service" => service::run(),
            "helper" => helper::run(),
            _ => 2,
        };
        std::process::exit(code);
    }
    #[cfg(not(windows))]
    {
        eprintln!("asprena-uac runs on Windows only ({mode})");
        std::process::exit(2);
    }
}
