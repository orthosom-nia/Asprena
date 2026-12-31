//! The Windows image file picker (IFileOpenDialog), on its own thread so the VR
//! frames keep going while the dialog is open on the desktop.

use std::sync::mpsc::{channel, Receiver};

/// Opens the picker for an image file (png, jpg: the formats the wallpaper loader takes); the
/// path (None: cancelled) arrives on the receiver.
pub fn pick(title: &str) -> Receiver<Option<String>> {
    let (tx, rx) = channel();
    let title = title.to_string();
    // Exactly one message arrives, even if the thread cannot be started.
    let fallback = tx.clone();
    let spawned = std::thread::Builder::new().name("asprena-pick".into()).spawn(move || {
        let _ = tx.send(run(&title));
    });
    if spawned.is_err() {
        let _ = fallback.send(None);
    }
    rx
}

/// COM is set up for this thread around the dialog and closed after it (the thread
/// ends with the pick; the dialog is released before COM is closed).
#[cfg(windows)]
fn run(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    // Without COM the dialog APIs must not be called at all.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return None;
    }
    let r = show(title);
    unsafe { CoUninitialize() };
    r
}

#[cfg(windows)]
fn show(title: &str) -> Option<String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH};
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filters = [COMDLG_FILTERSPEC { pszName: w!("Images"), pszSpec: w!("*.png;*.jpg;*.jpeg") }];
        dialog.SetFileTypes(&filters).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
        // Cancel comes back as an error.
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(path.0 as *const _));
        s
    }
}

#[cfg(not(windows))]
fn run(_: &str) -> Option<String> {
    None
}
