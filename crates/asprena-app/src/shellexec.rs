//! Opening things through the desktop shell (explorer) instead of from this
//! process.
//!
//! In admin mode Asprena runs elevated, and anything it starts with
//! `ShellExecute` would run elevated too: a web page link would open the
//! browser with admin rights, a folder would open an elevated Explorer. Asking
//! the desktop's own Explorer window to do it starts the program as the user,
//! like a double click (IShellWindows -> IShellDispatch2::ShellExecute).
//! With the verb "runas" the same route shows a real UAC prompt, which an
//! elevated process cannot get by asking for "runas" itself.

use windows::core::{Interface, BSTR, HSTRING, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IServiceProvider,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellView, IShellWindows,
    SID_STopLevelBrowser, ShellExecuteW, ShellWindows, SVGIO_BACKGROUND, SWC_DESKTOP,
    SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Opens `target` (a link, a folder or a program) with `args` as the user.
/// Elevated: through Explorer on its own thread, so a slow Explorer does not
/// stop the window; nothing opens when Explorer cannot be asked (never
/// elevated). Not elevated: the usual `ShellExecute`.
pub fn open(target: &str, args: Option<&str>) {
    if crate::elevation::is_elevated() {
        let target = target.to_string();
        let args = args.map(str::to_string);
        std::thread::spawn(move || {
            if let Err(e) = via_explorer(&target, args.as_deref(), "open") {
                log::warn!("open as the user failed ({e:#}); not opened elevated");
            }
        });
        return;
    }
    let target_w = HSTRING::from(target);
    let args_w = args.map(HSTRING::from);
    unsafe {
        let _ = ShellExecuteW(
            None,
            windows::core::w!("open"),
            &target_w,
            args_w.as_ref().map(|a| PCWSTR(a.as_ptr())).unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Asks Explorer to run `file` with `args` and `verb` ("open" or "runas"),
/// on the calling thread. Returns once Explorer has taken the request (not
/// when the program ends; Explorer gives no process handle).
pub fn via_explorer(file: &str, args: Option<&str>, verb: &str) -> anyhow::Result<()> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let r = shell_execute(file, args, verb);
        if init.is_ok() {
            CoUninitialize();
        }
        r
    }
}

unsafe fn shell_execute(file: &str, args: Option<&str>, verb: &str) -> anyhow::Result<()> {
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
    let empty = VARIANT::default();
    let mut hwnd = 0i32;
    let desktop: IDispatch =
        windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
    let provider: IServiceProvider = desktop.cast()?;
    let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
    let view: IShellView = browser.QueryActiveShellView()?;
    let background: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
    let folder_view: IShellFolderViewDual = background.cast()?;
    let shell: IShellDispatch2 = folder_view.Application()?.cast()?;
    let args = VARIANT::from(BSTR::from(args.unwrap_or("")));
    let dir = VARIANT::from(BSTR::new());
    let verb = VARIANT::from(BSTR::from(verb));
    let show = VARIANT::from(SW_SHOWNORMAL.0);
    shell.ShellExecute(&BSTR::from(file), &args, &dir, &verb, &show)?;
    Ok(())
}
