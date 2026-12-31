//! Puts the UAC helper (`asprena-uac.exe`) in and takes it out, together with
//! admin mode (elevation.rs, install.rs), and starts its service while Asprena
//! uses it. The helper stops by itself when no Asprena is connected.
//!
//! It is a program of its own because only SYSTEM can see and click the UAC
//! prompt; admin rights are not enough. The user sees one switch: admin mode.
//!
//! What installing makes (needs an elevated caller):
//! - `<Program Files>\Asprena UAC\asprena-uac.exe`, and `logs` beside it;
//! - the registry key `HKLM\SOFTWARE\Asprena UAC`, which only SYSTEM and
//!   administrators can write: the helper publishes its pipe name there;
//! - the service `AsprenaUac` (LocalSystem, started on demand).

use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use asprena_core::uac::{Installed, EXE_NAME, INSTALL_DIR_NAME, REG_KEY, SERVICE_NAME};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    LocalFree, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE, HLOCAL,
};
use windows::Win32::System::Services::*;

/// Owner Administrators. SYSTEM and administrators: everything. Users: read. Nothing inherited.
const KEY_SDDL: PCWSTR = w!("O:BAD:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)(A;CI;KR;;;BU)");
/// DELETE, for `OpenServiceW`.
const DELETE: u32 = 0x0001_0000;
const ATTR_REPARSE: u32 = 0x400;
const FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// `<Program Files>\Asprena UAC` (from the system, not an environment variable).
pub fn dir() -> Result<PathBuf> {
    let pf = crate::install::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles)?;
    Ok(pf.join(INSTALL_DIR_NAME))
}

/// The helper that came with the Asprena in `app_dir`: in `uac`, or beside the
/// exe (a build in `target\release`).
fn shipped(app_dir: &Path) -> Option<PathBuf> {
    [app_dir.join("uac").join(EXE_NAME), app_dir.join(EXE_NAME)].into_iter().find(|p| p.is_file())
}

/// Reads both exes (a few hundred KB): asked at the start and after a change only.
pub fn state() -> Installed {
    let Ok(installed) = dir().map(|d| d.join(EXE_NAME)) else { return Installed::Missing };
    let own = std::env::current_exe().ok().and_then(|e| shipped(e.parent()?));
    let status = compare(&installed, own.as_deref());
    if status != Installed::Missing {
        // Downgrade only when SCM confirms the service is absent; keep the
        // file-based status if SCM cannot be queried.
        if let Ok(scm) = manager(SC_MANAGER_CONNECT) {
            if matches!(open(&scm, SERVICE_QUERY_STATUS), Ok(None)) {
                return Installed::Missing;
            }
        }
    }
    status
}

fn compare(installed: &Path, own: Option<&Path>) -> Installed {
    if !installed.is_file() {
        return Installed::Missing;
    }
    let Some(own) = own else {
        return Installed::Ready;
    };
    match (std::fs::read(own), std::fs::read(installed)) {
        (Ok(own), Ok(inst)) if own == inst => Installed::Ready,
        _ => Installed::Outdated,
    }
}

/// Whether anything of the helper is there to be removed.
pub fn present() -> bool {
    dir().is_ok_and(|d| d.exists())
}

struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> windows::core::Result<Sc> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }.map(Sc)
}

/// The helper's service, or None when there is none.
fn open(scm: &Sc, access: u32) -> windows::core::Result<Option<Sc>> {
    match unsafe { OpenServiceW(scm.0, &HSTRING::from(SERVICE_NAME), access) } {
        Ok(s) => Ok(Some(Sc(s))),
        Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Starts the service unless it runs. False when it is not installed. Can
/// take a while: not for the main thread.
pub fn start() -> Result<bool> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let Some(service) = open(&scm, SERVICE_START)? else { return Ok(false) };
    match unsafe { StartServiceW(service.0, None) } {
        Err(e) if e.code() != ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Err(e.into()),
        _ => Ok(true),
    }
}

/// Stops the service (which ends the helper) and waits for it.
fn stop(service: &Sc) -> Result<()> {
    let mut status = SERVICE_STATUS::default();
    match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
        Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(()),
        // It may be stopping by itself just now: the wait below tells.
        _ => {}
    }
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        unsafe { QueryServiceStatus(service.0, &mut status) }?;
        if status.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        if Instant::now() >= until {
            bail!("the UAC helper's service did not stop");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Reads `path` without following a link or junction (checked on the opened
/// handle), and refuses it unless the opened file really sits in one of
/// `parents` (canonical folders): a junction swapped in above the file
/// between the folder check and the open cannot redirect the read outside.
fn read_plain_file(path: &Path, parents: &[PathBuf]) -> Result<Vec<u8>> {
    use std::os::windows::io::AsRawHandle;
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let meta = f.metadata()?;
    if meta.file_attributes() & ATTR_REPARSE != 0 || !meta.is_file() {
        bail!("{} is a link", path.display());
    }
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        windows::Win32::Storage::FileSystem::GetFinalPathNameByHandleW(
            windows::Win32::Foundation::HANDLE(f.as_raw_handle()),
            &mut buf,
            windows::Win32::Storage::FileSystem::GETFINALPATHNAMEBYHANDLE_FLAGS(
                windows::Win32::Storage::FileSystem::FILE_NAME_NORMALIZED.0
                    | windows::Win32::Storage::FileSystem::VOLUME_NAME_DOS.0,
            ),
        )
    } as usize;
    if n == 0 || n >= buf.len() {
        bail!("cannot tell where {} really is", path.display());
    }
    let real = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    let parent_ok = real.parent().is_some_and(|parent| {
        parents.iter().any(|want| {
            parent.to_string_lossy().eq_ignore_ascii_case(&want.to_string_lossy())
        })
    });
    if !parent_ok || real.file_name().is_none_or(|name| name != EXE_NAME) {
        bail!("{} does not sit beside Asprena", path.display());
    }
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).with_context(|| format!("reading {}", path.display()))?;
    Ok(bytes)
}

/// Installs or updates the helper that came with the Asprena in `app_dir`.
/// Needs an elevated caller. The service is not started here: Asprena does
/// that when it needs it.
pub fn install(app_dir: &Path) -> Result<()> {
    let from = shipped(app_dir).with_context(|| format!("{EXE_NAME} is not in {}", app_dir.join("uac").display()))?;
    // Refuse links on the helper (and its `uac` folder): this file is copied
    // into Program Files and registered as a LocalSystem service.
    let uac_dir = app_dir.join("uac");
    if from.parent() == Some(uac_dir.as_path()) {
        crate::install::plain_dir(&uac_dir)?;
    }
    let app_real = std::fs::canonicalize(app_dir)
        .with_context(|| format!("resolving {}", app_dir.display()))?;
    let bytes = read_plain_file(&from, &[app_real.clone(), app_real.join("uac")])?;
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let access = SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_CHANGE_CONFIG;
    let old = open(&scm, access)?;
    if let Some(s) = &old {
        stop(s)?;
    }
    // Program Files: only administrators can make or change these.
    // Verify each directory before creating children so a junction is never traversed.
    let dir = dir()?;
    if std::fs::symlink_metadata(&dir).is_err() {
        std::fs::create_dir(&dir).with_context(|| format!("making {}", dir.display()))?;
    }
    crate::install::plain_dir(&dir)?;
    let logs = dir.join("logs");
    if std::fs::symlink_metadata(&logs).is_err() {
        std::fs::create_dir(&logs).with_context(|| format!("making {}", logs.display()))?;
    }
    crate::install::plain_dir(&logs)?;
    let exe = dir.join(EXE_NAME);
    let aside = move_away(&exe)?;
    let installed = (|| -> Result<()> {
        std::fs::write(&exe, &bytes).with_context(|| format!("writing {}", exe.display()))?;
        make_key()?;
        let service = match old {
            Some(s) => s,
            None => Sc(unsafe {
                CreateServiceW(
                    scm.0,
                    &HSTRING::from(SERVICE_NAME),
                    w!("Asprena UAC helper"),
                    access,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_DEMAND_START,
                    SERVICE_ERROR_NORMAL,
                    &command(&exe),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
            }?),
        };
        let mut about: Vec<u16> =
            "Lets Asprena (admin mode) show UAC prompts in VR and answer them. Runs only while Asprena uses it.\0"
                .encode_utf16()
                .collect();
        let about = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(about.as_mut_ptr()) };
        unsafe {
            // An older install started with Windows.
            ChangeServiceConfigW(
                service.0,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_DEMAND_START,
                SERVICE_ERROR_NORMAL,
                &command(&exe),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                w!("Asprena UAC helper"),
            )?;
            let _ = ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DESCRIPTION, Some(&about as *const _ as *const _));
        }
        Ok(())
    })();
    if let Err(e) = installed {
        if exe.exists() {
            let _ = std::fs::remove_file(&exe);
        }
        if let Some(aside) = aside {
            if let Err(re) = std::fs::rename(&aside, &exe) {
                return Err(e.context(format!("restoring previous {} also failed: {re}", exe.display())));
            }
        }
        return Err(e);
    }
    if let Some(aside) = aside {
        crate::install::delete_now_or_later(&aside);
    }
    Ok(())
}

/// Moves the installed exe aside under another name and returns the new path.
/// Deletion is scheduled by the caller only after replacement succeeds (or on
/// removal) so a failed install can restore it without a pending delete.
fn move_away(exe: &Path) -> Result<Option<PathBuf>> {
    // symlink_metadata, not exists(): a broken junction at the exe path must
    // also move aside, or the install write would follow it.
    if std::fs::symlink_metadata(exe).is_ok() {
        let aside = exe.with_extension(format!("old-{}", std::process::id()));
        std::fs::rename(exe, &aside).with_context(|| format!("moving {} aside", exe.display()))?;
        return Ok(Some(aside));
    }
    Ok(None)
}

fn command(exe: &Path) -> HSTRING {
    HSTRING::from(format!("\"{}\" service", exe.display()))
}

/// The key the helper writes its pipe name to, with [`KEY_SDDL`] on it also
/// when it was there already.
fn make_key() -> Result<()> {
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetKeySecurity, HKEY, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, REG_OPTION_NON_VOLATILE,
    };
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(REG_KEY),
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_ALL_ACCESS,
            None,
            &mut key,
            None,
        )
        .ok()?;
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let r = ConvertStringSecurityDescriptorToSecurityDescriptorW(KEY_SDDL, SDDL_REVISION_1, &mut sd, None).and_then(|()| {
            let r = RegSetKeySecurity(
                key,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                sd,
            )
            .ok();
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            r
        });
        let _ = RegCloseKey(key);
        r.context("the registry key's permissions")
    }
}

/// Removes all that [`install`] made. Needs an elevated caller. Nothing there: fine.
pub fn remove() -> Result<()> {
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_LOCAL_MACHINE};
    // Attempt every cleanup step so a stop timeout or service error does not
    // leave the registry key or files behind; return the first error at the end.
    let mut first_err: Option<anyhow::Error> = None;
    let mut record = |r: Result<()>| {
        if let Err(e) = r {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    };
    match manager(SC_MANAGER_CONNECT).map_err(anyhow::Error::from) {
        Ok(scm) => match open(&scm, SERVICE_STOP | SERVICE_QUERY_STATUS | DELETE).map_err(anyhow::Error::from) {
            Ok(Some(s)) => {
                record(stop(&s));
                record(unsafe { DeleteService(s.0) }.map_err(anyhow::Error::from));
            }
            Ok(None) => {}
            Err(e) => record(Err(e)),
        },
        Err(e) => record(Err(e)),
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(REG_KEY));
    }
    match dir() {
        Ok(dir) => {
            if dir.exists() {
                match move_away(&dir.join(EXE_NAME)) {
                    Ok(Some(aside)) => crate::install::delete_now_or_later(&aside),
                    Ok(None) => {}
                    Err(e) => record(Err(e)),
                }
                // Links are removed, not followed.
                crate::install::delete_now_or_later(&dir);
            }
        }
        Err(e) => record(Err(e)),
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_against_shipped() {
        let root = std::env::temp_dir().join(format!("asprena-uac-setup-{}", std::process::id()));
        let app = root.join("app");
        std::fs::create_dir_all(app.join("uac")).unwrap();
        let installed = root.join("installed.exe");
        assert_eq!(shipped(&app), None);
        // Beside the exe (target\release), then in `uac`, which goes first.
        std::fs::write(app.join(EXE_NAME), "beside").unwrap();
        assert_eq!(shipped(&app), Some(app.join(EXE_NAME)));
        let own = app.join("uac").join(EXE_NAME);
        std::fs::write(&own, "new").unwrap();
        assert_eq!(shipped(&app), Some(own.clone()));
        // Read only from the folders it may sit in.
        let real = std::fs::canonicalize(&app).unwrap();
        assert_eq!(read_plain_file(&own, &[real.clone(), real.join("uac")]).unwrap(), b"new");
        assert!(read_plain_file(&own, &[real]).is_err());

        assert_eq!(compare(&installed, Some(&own)), Installed::Missing);
        std::fs::write(&installed, "old").unwrap();
        assert_eq!(compare(&installed, Some(&own)), Installed::Outdated);
        // Nothing to compare with: what is installed is used.
        assert_eq!(compare(&installed, None), Installed::Ready);
        std::fs::write(&installed, "new").unwrap();
        assert_eq!(compare(&installed, Some(&own)), Installed::Ready);
        // Unreadable shipped exe fails closed to Outdated rather than Ready.
        assert_eq!(compare(&installed, Some(&app)), Installed::Outdated);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
