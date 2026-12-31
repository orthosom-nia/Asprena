//! Admin mode: run Asprena elevated so the pointer and keyboard can reach
//! elevated (admin) windows.
//!
//! Turning the mode on registers a Task Scheduler task with "highest
//! privileges" (one UAC prompt). Every later start, normal Asprena starts
//! that task and exits, so the elevated copy comes up without a UAC prompt
//! (which the headset could not show anyway: the secure desktop is not
//! captured).
//!
//! The task starts an exe without asking, so it may only name an exe that
//! only administrators can change: the installed one (`<Program Files>\Asprena`;
//! install.rs, `asprena_core::install::Kind`).
//! A copy starts the task only when it names this very exe.

pub const INSTALL_ARG: &str = "--install-admin-task";
pub const REMOVE_ARG: &str = "--remove-admin-task";
/// Given to the copy started by the task: wait for the old copy to exit.
pub const ELEVATED_ARG: &str = "--elevated";

#[cfg(windows)]
const TASK_NAME: &str = "Asprena (admin)";

#[cfg(windows)]
pub fn is_elevated() -> bool {
    use std::sync::OnceLock;
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| unsafe {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut info as *mut _ as *mut std::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && info.TokenIsElevated != 0
    })
}

/// Elevated only: DLLs found by name come from System32 only (not the exe's
/// folder, the current folder or PATH, which the user can change), and
/// junctions made by a non-admin are not followed (Redirection Guard, Windows
/// 10 21H2 and later; older Windows refuses it and keeps going). This covers
/// what is loaded from here on; the DLLs the exe imports were loaded before
/// `main`, from System32 only too (`/DEPENDENTLOADFLAG` in build.rs).
/// An error: the DLL search could not be limited; do not go on elevated.
#[cfg(windows)]
pub fn harden_process() -> anyhow::Result<()> {
    use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
    use windows::Win32::System::Threading::{SetProcessMitigationPolicy, PROCESS_MITIGATION_POLICY};
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        // ProcessRedirectionTrustPolicy (16): EnforceRedirectionTrust = bit 0.
        let flags: u32 = 1;
        let _ = SetProcessMitigationPolicy(
            PROCESS_MITIGATION_POLICY(16),
            &flags as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>(),
        );
    }
    Ok(())
}

/// Admin mode cannot be used safely: starts this exe again as the user, and the caller
/// ends. [`ELEVATED_ARG`] tells that copy not to ask the admin task again (it runs
/// without admin rights, says so, and reads the first copy's window decision).
#[cfg(windows)]
pub fn start_as_user_instead() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    crate::shellexec::via_explorer(&exe.to_string_lossy(), Some(ELEVATED_ARG), "open")
}

/// Not elevated: DLLs found by name come from the app's folder and System32, never from
/// the current folder or PATH (a plugin's own DLLs come from its folder: dllplugin).
#[cfg(windows)]
pub fn limit_dll_search() {
    use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }
}

/// Tells the user why admin mode stopped (a settings folder is a link).
#[cfg(windows)]
pub fn refuse_linked_folders(dir: &std::path::Path) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
    let text = format!(
        "Asprena did not start in admin mode: a folder on the way to its settings or logs is a link or junction, so writes with admin rights could land somewhere else.\n\n管理者モードで起動しませんでした。設定かログのフォルダの途中がリンク（ジャンクション）になっていて、管理者の権限で書くと別の場所に書き込まれるおそれがあります。\n\n{}",
        dir.display()
    );
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Asprena"), MB_OK | MB_ICONWARNING);
    }
}

/// The user's SID as text (S-1-5-21-...), from this process's token (not
/// from environment variables, which the user can set to anything).
#[cfg(windows)]
fn user_sid() -> anyhow::Result<String> {
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let buf = (|| -> anyhow::Result<Vec<u64>> {
            let mut need = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut need);
            if need == 0 || (need as usize) < std::mem::size_of::<TOKEN_USER>() {
                anyhow::bail!("GetTokenInformation(TokenUser) returned invalid size {need}");
            }
            // Align to u64 so casting to TOKEN_USER cannot violate alignment.
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), need, &mut need)?;
            Ok(buf)
        })();
        let _ = CloseHandle(token);
        let buf = buf?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = windows::core::PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid?)
    }
}

#[cfg(windows)]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Runs `f` with the Task Scheduler's root folder, on a thread of its own (so
/// the caller's COM setup does not matter).
#[cfg(windows)]
fn with_tasks<T: Send + 'static>(
    f: impl FnOnce(&windows::Win32::System::TaskScheduler::ITaskFolder) -> windows::core::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    use windows::core::BSTR;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
    let r = std::thread::spawn(move || unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let r = (|| {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            let root = service.GetFolder(&BSTR::from("\\"))?;
            f(&root)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        r
    })
    .join()
    .map_err(|_| anyhow::anyhow!("task scheduler thread failed"))?;
    Ok(r?)
}

/// Registers the elevated task for this exe. Needs an elevated caller, and a
/// installed copy.
#[cfg(windows)]
pub fn install_task() -> anyhow::Result<()> {
    let kind = crate::install::current_kind();
    if !kind.admin_allowed() {
        anyhow::bail!("admin mode needs an installed Asprena (this copy is {kind:?})");
    }
    install_task_for(&std::env::current_exe()?)
}

/// Turns admin mode on: the task, and the UAC helper that came with this copy.
/// Without the helper admin mode works too, only UAC prompts cannot be answered
/// in VR (the settings say so), so its failure is not one of admin mode.
#[cfg(windows)]
pub fn turn_on() -> anyhow::Result<()> {
    install_task()?;
    let exe = std::env::current_exe()?;
    if let Err(e) = crate::uac_setup::install(exe.parent().unwrap_or(&exe)) {
        log::warn!("UAC helper not installed: {e:#}");
    }
    Ok(())
}

/// Turns admin mode off: removes the task and the UAC helper. Needs an elevated caller.
#[cfg(windows)]
pub fn turn_off() -> anyhow::Result<()> {
    // Try both removals so a failure in one does not leave the other behind.
    let task_err = if task_present() { remove_task().err() } else { None };
    if let Some(e) = &task_err {
        log::warn!("admin task not removed: {e:#}");
    }
    let helper_err = crate::uac_setup::remove().err();
    if let Some(e) = &helper_err {
        log::warn!("UAC helper not removed: {e:#}");
    }
    match (task_err, helper_err) {
        (None, None) => Ok(()),
        (Some(e), None) => Err(e.context("removing the admin task")),
        (None, Some(e)) => Err(e.context("removing the UAC helper")),
        (Some(te), Some(he)) => Err(anyhow::anyhow!(
            "removing the admin task failed ({te:#}); removing the UAC helper failed ({he:#})"
        )),
    }
}

/// Registers the elevated task for `exe`. Needs an elevated caller. Goes
/// straight to the Task Scheduler (no file in %TEMP% for another program to
/// swap, no schtasks.exe found through PATH).
#[cfg(windows)]
pub fn install_task_for(exe: &std::path::Path) -> anyhow::Result<()> {
    use windows::core::BSTR;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::TaskScheduler::{TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
    let dir = exe
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let user = user_sid()?;
    // Priority 4 = normal (the schtasks default, 7, is below normal).
    // ExecutionTimeLimit PT0S = never stopped (the default is 72 hours).
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Asprena with admin rights (Asprena admin mode).</Description></RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{arg}</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#,
        user = xml_escape(&user),
        exe = xml_escape(&exe.display().to_string()),
        arg = ELEVATED_ARG,
        dir = xml_escape(&dir),
    );
    with_tasks(move |root| unsafe {
        let none = VARIANT::default();
        root.RegisterTask(
            &BSTR::from(TASK_NAME),
            &BSTR::from(xml),
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )?;
        Ok(())
    })
}

#[cfg(windows)]
pub fn remove_task() -> anyhow::Result<()> {
    use windows::core::BSTR;
    with_tasks(|root| unsafe { root.DeleteTask(&BSTR::from(TASK_NAME), 0) })
}

/// Whether the admin mode task is registered, regardless of its actions.
#[cfg(windows)]
pub fn task_present() -> bool {
    use windows::core::BSTR;
    match with_tasks(|root| unsafe {
        root.GetTask(&BSTR::from(TASK_NAME))?;
        Ok(())
    }) {
        Ok(()) => true,
        // Only a plain not-found means absent. A stopped scheduler or an RPC
        // failure must not let turn_off report success while the task stays:
        // say present, so removal is attempted and its error is reported.
        Err(e) => !matches!(
            e.downcast_ref::<windows::core::Error>().map(|w| w.code().0),
            Some(c) if c == 0x8007_0002u32 as i32 || c == 0x8004_130fu32 as i32
        ),
    }
}

/// The exe the task starts, if it is registered.
#[cfg(windows)]
pub fn task_exe() -> Option<std::path::PathBuf> {
    use windows::core::{Interface, BSTR};
    use windows::Win32::System::TaskScheduler::IExecAction;
    with_tasks(|root| unsafe {
        let task = root.GetTask(&BSTR::from(TASK_NAME))?;
        let action = task.Definition()?.Actions()?.get_Item(1)?;
        let exec: IExecAction = action.cast()?;
        let mut path = BSTR::new();
        exec.Path(&mut path)?;
        Ok(String::from_utf16_lossy(&path))
    })
    .ok()
    .map(std::path::PathBuf::from)
}

/// Whether the task starts the exe in `dir`.
#[cfg(windows)]
pub fn task_in(dir: &std::path::Path) -> bool {
    task_exe().is_some_and(|exe| exe.parent().is_some_and(|d| asprena_core::install::same_dir(d, dir)))
}

/// Case-insensitive file name check matching Windows path rules for verifying
/// the task targets this same exe (never admits a different file or missing name).
#[cfg(windows)]
fn same_file_name(a: &std::path::Path, b: &std::path::Path) -> bool {
    a.file_name()
        .zip(b.file_name())
        .is_some_and(|(x, y)| x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase())
}

/// Starts the elevated copy through the task. No UAC prompt. Only when the
/// task starts this very exe: a task left behind by another copy (an older
/// place, before an install) is not started.
#[cfg(windows)]
pub fn start_task() -> anyhow::Result<()> {
    use windows::core::BSTR;
    use windows::Win32::System::Variant::VARIANT;
    let exe = std::env::current_exe()?;
    let ours = task_exe()
        .is_some_and(|t| same_file_name(&t, &exe) && t.parent().zip(exe.parent()).is_some_and(|(a, b)| asprena_core::install::same_dir(a, b)));
    if !ours {
        anyhow::bail!("the admin mode task does not start this copy of Asprena");
    }
    with_tasks(|root| unsafe {
        let task = root.GetTask(&BSTR::from(TASK_NAME))?;
        task.Run(&VARIANT::default())?;
        Ok(())
    })
}

/// Whether the admin mode task started this copy.
pub fn started_by_task() -> bool {
    std::env::args().any(|a| a == ELEVATED_ARG)
}

/// Runs this exe elevated with `arg` (its arguments, UAC prompt) and waits for it.
#[cfg(windows)]
pub fn run_elevated_and_wait(arg: &str) -> anyhow::Result<u32> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    let process = run_elevated(arg)?;
    let mut code = 1u32;
    unsafe {
        WaitForSingleObject(*process, INFINITE);
        let _ = GetExitCodeProcess(*process, &mut code);
    }
    Ok(code)
}

/// Runs this exe elevated with `arg` (UAC prompt); returns once it was allowed.
#[cfg(windows)]
pub fn run_elevated(arg: &str) -> anyhow::Result<windows::core::Owned<windows::Win32::Foundation::HANDLE>> {
    use windows::core::{w, Owned, HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
    let params = HSTRING::from(arg);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info)?;
        if info.hProcess.is_invalid() {
            anyhow::bail!("no process");
        }
        Ok(Owned::new(info.hProcess))
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::same_file_name;
    use std::path::Path;

    #[test]
    fn exe_name_comparison_ignores_case() {
        assert!(same_file_name(Path::new(r"C:\App\Asprena.exe"), Path::new(r"C:\App\asprena.EXE")));
        assert!(!same_file_name(Path::new(r"C:\App\asprena.exe"), Path::new(r"C:\App\other.exe")));
        assert!(!same_file_name(Path::new(r"C:\"), Path::new(r"C:\")));
    }
}
