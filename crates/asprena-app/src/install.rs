//! Installing Asprena into `<Program Files>\Asprena`, as AnyDesk or RustDesk
//! do: the downloaded exe runs as it is (normal mode) and offers to install
//! itself; installing asks UAC once and copies it where only administrators
//! can change it. Admin mode then starts only that copy (elevation.rs).
//!
//! - The downloaded copy hashes the files it will install ([`package_sha`])
//!   and runs itself elevated with `--install <sha256>` ([`request`]).
//! - The elevated copy ([`run_installer`]) copies those files into a staging
//!   folder in the install folder, hashing what it writes, and goes on only
//!   when that is what was hashed before the UAC prompt (so nothing swapped
//!   in the user's folder while the prompt was up gets installed). It then
//!   moves the old files aside (a running exe can be moved, not overwritten),
//!   the new ones in, and writes the "Apps" entry and the Start menu shortcut.
//! - The downloaded copy then starts the installed one ([`hand_off`]) and
//!   exits. Settings stay where they were (`%APPDATA%\Asprena`), shared.
//!
//! Updating is the same: a newer downloaded copy offers it, and UAC is asked
//! again. The UAC helper service is not used for it.
//!
//! The parts that need no Windows are in `asprena_core::install`.

use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Context, Result};
use asprena_core::install::{
    estimated_size_kb, in_package, same_dir, uninstall_command, Fail, Kind, ADMIN_ARG, HANDED_ARG, INSTALL_ARG,
    INSTALL_DIR_NAME, KEEP_ENTRIES, REQUIRED_ENTRIES, SHORTCUT_NAME, UNINSTALL_ELEVATED_ARG, UNINSTALL_KEY,
};
use windows::core::{HSTRING, PCWSTR};

const ATTR_REPARSE: u32 = 0x400;
const FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const MAX_BYTES: u64 = 512 << 20;
const EXE: &str = "asprena.exe";

/// `<Program Files>\Asprena` (the real Program Files, from the system, not
/// from an environment variable).
pub fn install_dir() -> Result<PathBuf> {
    Ok(known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles)?.join(INSTALL_DIR_NAME))
}

pub(crate) fn known_folder(id: &windows::core::GUID) -> Result<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let s = unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        s?
    };
    Ok(PathBuf::from(s))
}

/// Where this copy stands (read once).
pub fn current_kind() -> Kind {
    static KIND: OnceLock<Kind> = OnceLock::new();
    *KIND.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
        asprena_core::install::kind(&dir, install_dir().ok().as_deref())
    })
}

/// An installed Asprena, as its "Apps" entry says.
#[derive(Debug, Clone)]
pub struct Installed {
    pub dir: PathBuf,
    pub version: String,
}

impl Installed {
    pub fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }
}

/// The installed Asprena: its "Apps" entry (which only administrators can
/// write) names `<Program Files>\Asprena`, and the exe is there.
pub fn installed() -> Option<Installed> {
    let dir = install_dir().ok()?;
    let location = reg_string(UNINSTALL_KEY, "InstallLocation")?;
    if !same_dir(Path::new(&location), &dir) || !dir.join(EXE).is_file() {
        return None;
    }
    let version = reg_string(UNINSTALL_KEY, "DisplayVersion").unwrap_or_default();
    Some(Installed { dir, version })
}

fn reg_string(key: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// A newer downloaded copy was started by hand: asks, and updates the installed one to it (which
/// closes that one, once UAC was allowed). True: done, the caller starts it. This copy itself never
/// runs beside an installed one.
pub fn update(installed: &Installed, general: &asprena_core::config::GeneralConfig) -> bool {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_STYLE};
    let t = |key| asprena_core::i18n::tr(general.language, key);
    let show = |text: String, style: MESSAGEBOX_STYLE| unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Asprena"), style | MB_SETFOREGROUND) };
    let question = format!("{}\n\n{} → {}", t("install.ask_update"), installed.version, env!("CARGO_PKG_VERSION"));
    if show(question, MB_YESNO | MB_ICONQUESTION) != IDYES {
        return false;
    }
    let why = match request(general.run_as_admin).map(|job| job.join()) {
        Ok(Ok(Ok(0))) => {
            // One that runs from elsewhere would keep the new one from starting.
            crate::platform::quit_running_instances();
            return true;
        }
        Ok(Ok(Ok(code))) => Fail::from_code(code).map_or_else(|| format!("exit code {code}"), |f| t(f.key()).to_string()),
        Ok(Ok(Err(e))) | Err(e) => {
            if e.downcast_ref::<windows::core::Error>().is_some_and(|e| e.code() == ERROR_CANCELLED.to_hresult()) {
                return false; // "No" to UAC.
            }
            format!("{e:#}")
        }
        Ok(Err(_)) => "the installer thread failed".into(),
    };
    show(t("update.failed").replace("{}", &why), MB_ICONWARNING);
    false
}

/// The plugins that come with this copy, for `InstallUi::plugins`: id, name, and whether it is to
/// run (all of them, unless switched off on the install screen).
pub fn shipped_plugins() -> Vec<(&'static str, &'static str, bool)> {
    asprena_core::install::SHIPPED_PLUGINS.iter().map(|(id, name)| (*id, *name, true)).collect()
}

/// Whether `plugins` beside this exe holds any. They are not installed
/// (see `PACKAGE_ENTRIES`), so the install screen says where plugins go.
pub fn has_local_plugins() -> bool {
    let dir = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plugins")));
    dir.and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|mut all| all.next().is_some())
}

/// Starts the installed copy as the user, with `args` (the ones this copy
/// was given that it can pass on) and [`HANDED_ARG`] (it waits for this one
/// to exit), and returns. The caller exits.
pub fn hand_off(installed: &Installed, args: &[String]) -> Result<()> {
    let mut pass: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| a.starts_with("--") && !a.contains([' ', '"']) && *a != HANDED_ARG)
        .collect();
    pass.push(HANDED_ARG);
    let exe = installed.exe();
    if !exe.is_file() {
        bail!("{} is missing", exe.display());
    }
    crate::shellexec::open(&exe.to_string_lossy(), Some(&pass.join(" ")));
    Ok(())
}

/// Every file to install from `src` (only [`asprena_core::install::PACKAGE_ENTRIES`]),
/// as paths with `/`, in name order. No links or junctions.
fn package_files(src: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(src).with_context(|| format!("listing {}", src.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !in_package(name) {
            continue;
        }
        let meta = entry.metadata()?;
        if meta.file_attributes() & ATTR_REPARSE != 0 {
            bail!("{} is a link or junction", entry.path().display());
        }
        if meta.is_dir() {
            crate::approval::list(&entry.path(), name, &mut files, 1)?;
        } else if meta.is_file() {
            files.push(name.to_string());
        }
    }
    for need in REQUIRED_ENTRIES {
        if !files.iter().any(|f| f.eq_ignore_ascii_case(need) || f.to_lowercase().starts_with(&format!("{}/", need.to_lowercase()))) {
            bail!("{need} is missing beside the exe");
        }
    }
    files.sort();
    Ok(files)
}

/// Reads every package file, hashing names and contents (as approval.rs
/// hashes a plugin), and hands each to `each`. Returns the SHA-256 and the bytes.
fn walk(src: &Path, mut each: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<(String, u64)> {
    let files = package_files(src)?;
    let mut sha = crate::approval::Sha256::new()?;
    let mut total = 0u64;
    for rel in &files {
        let path = src.join(rel.replace('/', "\\"));
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let meta = f.metadata()?;
        if meta.file_attributes() & ATTR_REPARSE != 0 || !meta.is_file() {
            bail!("{} is a link", path.display());
        }
        let mut bytes = Vec::new();
        f.by_ref().take(MAX_BYTES - total + 1).read_to_end(&mut bytes)?;
        total += bytes.len() as u64;
        if total > MAX_BYTES {
            bail!("over {} MB to install", MAX_BYTES >> 20);
        }
        sha.update(rel.as_bytes())?;
        sha.update(&[0])?;
        sha.update(&(bytes.len() as u64).to_le_bytes())?;
        sha.update(&bytes)?;
        each(rel, &bytes)?;
    }
    Ok((sha.finish()?, total))
}

/// The SHA-256 of what an install from `src` copies.
pub fn package_sha(src: &Path) -> Result<String> {
    walk(src, |_, _| Ok(())).map(|(sha, _)| sha)
}

/// Asks UAC to install this copy (`admin`: with admin mode on). Runs on a
/// thread of its own; the handle gives the installer's exit code (0: done).
pub fn request(admin: bool) -> Result<std::thread::JoinHandle<Result<u32>>> {
    let src = std::env::current_exe()?
        .parent()
        .ok_or_else(|| anyhow!("no folder"))?
        .to_path_buf();
    Ok(std::thread::spawn(move || {
        let sha = package_sha(&src)?;
        let mut args = format!("{INSTALL_ARG} {sha}");
        if admin {
            args.push(' ');
            args.push_str(ADMIN_ARG);
        }
        crate::elevation::run_elevated_and_wait(&args)
    }))
}

/// The elevated installer (`--install`): installs the folder this exe is in,
/// if it is still exactly what was hashed (`expected`) before the UAC prompt.
/// Its exit code tells the copy that asked why it stopped ([`Fail`]).
pub fn run_installer(expected: &str, admin: bool) -> u32 {
    match install(expected, admin) {
        Ok(()) => 0,
        Err((why, e)) => {
            eprintln!("install: {e:#}");
            why.code()
        }
    }
}

/// `e` as a stop of kind `why`.
fn at<T>(why: Fail) -> impl FnOnce(anyhow::Error) -> (Fail, anyhow::Error) {
    move |e| (why, e)
}

fn install(expected: &str, admin: bool) -> std::result::Result<(), (Fail, anyhow::Error)> {
    if !crate::elevation::is_elevated() {
        return Err((Fail::NotAllowed, anyhow!("not elevated")));
    }
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err((Fail::Arguments, anyhow!("bad hash")));
    }
    let exe = std::env::current_exe().map_err(|e| (Fail::Source, e.into()))?;
    let src = exe.parent().ok_or_else(|| (Fail::Source, anyhow!("no folder")))?.to_path_buf();
    let dest = install_dir().map_err(at::<()>(Fail::Write))?;
    if same_dir(&src, &dest) {
        return Err((Fail::NotAllowed, anyhow!("this is the installed copy")));
    }
    let pid = std::process::id();
    let stage = dest.join(format!(".staging-{pid}"));
    let old = dest.join(format!(".old-{pid}"));
    (|| -> Result<()> {
        if !dest.exists() {
            std::fs::create_dir(&dest).with_context(|| format!("making {}", dest.display()))?;
        }
        plain_dir(&dest)?;
        for d in [&stage, &old] {
            if d.exists() {
                std::fs::remove_dir_all(d)?;
            }
        }
        std::fs::create_dir(&stage)?;
        Ok(())
    })()
    .map_err(at::<()>(Fail::Write))?;
    let mut write_failed = false;
    let copied = walk(&src, |rel, bytes| {
        let to = stage.join(rel.replace('/', "\\"));
        let r = (|| {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&to, bytes).with_context(|| format!("writing {}", to.display()))
        })();
        write_failed |= r.is_err();
        r
    });
    let bytes = match copied {
        Ok((sha, bytes)) if sha.eq_ignore_ascii_case(expected) => bytes,
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err((Fail::Changed, anyhow!("the files changed after they were checked; nothing was installed")));
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err((if write_failed { Fail::Write } else { Fail::Source }, e));
        }
    };
    // A running installed copy is closed first (it is started again after).
    crate::platform::quit_instances_in(&dest);
    // The old files aside, the new ones in; back as they were if a move fails.
    if let Err(e) = swap(&dest, &stage, &old, false) {
        let _ = std::fs::remove_dir_all(&stage);
        return Err((Fail::Write, e));
    }
    let _ = std::fs::remove_dir(&stage);
    // A running old exe cannot be deleted yet: it goes at the next restart.
    // Leftovers of earlier updates and uninstalls too.
    for name in entries(&dest).unwrap_or_default() {
        if name.starts_with(".old-") {
            delete_now_or_later(&dest.join(&name));
        }
    }
    let installed_exe = dest.join(EXE);
    write_entry(&dest, &installed_exe, bytes).map_err(at::<()>(Fail::Register))?;
    if let Err(e) = make_shortcut(&installed_exe, &dest) {
        // Not needed to run; the exe is where "Apps" says.
        eprintln!("Start menu shortcut: {e:#}");
    }
    if admin {
        crate::elevation::install_task_for(&installed_exe).map_err(at::<()>(Fail::AdminMode))?;
    }
    // With admin mode, and an update keeps an installed helper in step. Without
    // it Asprena works too: the settings say that it is missing.
    if admin || crate::uac_setup::present() {
        if let Err(e) = crate::uac_setup::install(&dest) {
            eprintln!("UAC helper: {e:#}");
        }
    }
    Ok(())
}

/// What [`swap`] moved, to move it back.
pub(crate) struct Moved {
    away: Vec<String>,
    in_: Vec<String>,
}

impl Moved {
    pub(crate) fn undo(&self, dest: &Path, stage: &Path, old: &Path) {
        for name in &self.in_ {
            let _ = std::fs::rename(dest.join(name), stage.join(name));
        }
        for name in &self.away {
            let _ = std::fs::rename(old.join(name), dest.join(name));
        }
        let _ = std::fs::remove_dir(old);
    }
}

/// The files of `dest` into `old`, those of `stage` into `dest`; back as they
/// were if a move fails. `package_only`: other files in `dest` (a portable
/// copy's settings) stay.
pub(crate) fn swap(dest: &Path, stage: &Path, old: &Path, package_only: bool) -> Result<Moved> {
    let mut moved = Moved { away: Vec::new(), in_: Vec::new() };
    let result = (|| -> Result<()> {
        std::fs::create_dir(old)?;
        for name in entries(dest)? {
            if is_ours(&name) || (package_only && !in_package(&name)) {
                continue;
            }
            std::fs::rename(dest.join(&name), old.join(&name)).with_context(|| format!("moving {name} aside"))?;
            moved.away.push(name);
        }
        for name in entries(stage)? {
            std::fs::rename(stage.join(&name), dest.join(&name)).with_context(|| format!("moving {name} in"))?;
            moved.in_.push(name);
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(moved),
        Err(e) => {
            moved.undo(dest, stage, old);
            Err(e)
        }
    }
}

/// Entries of the install folder an update or an uninstall leaves alone
/// (the approved plugins) or handles itself (staging and old folders).
fn is_ours(name: &str) -> bool {
    KEEP_ENTRIES.iter().any(|k| k.eq_ignore_ascii_case(name)) || name.starts_with(".staging-") || name.starts_with(".old-")
}

pub(crate) fn entries(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if let Some(n) = e.file_name().to_str() {
            out.push(n.to_string());
        }
    }
    Ok(out)
}

pub(crate) fn plain_dir(p: &Path) -> Result<()> {
    let m = std::fs::symlink_metadata(p)?;
    if m.file_attributes() & ATTR_REPARSE != 0 || !m.is_dir() {
        bail!("{} is not a plain folder", p.display());
    }
    Ok(())
}

/// Deletes `path` (a file or a folder); what cannot go now (a running exe)
/// is deleted at the next restart. Links are removed, not followed.
pub(crate) fn delete_now_or_later(path: &Path) {
    let Ok(m) = std::fs::symlink_metadata(path) else { return };
    if m.is_dir() && m.file_attributes() & ATTR_REPARSE == 0 {
        if let Ok(list) = std::fs::read_dir(path) {
            for e in list.flatten() {
                delete_now_or_later(&e.path());
            }
        }
        if std::fs::remove_dir(path).is_err() {
            later(path);
        }
    } else if (if m.is_dir() { std::fs::remove_dir(path) } else { std::fs::remove_file(path) }).is_err() {
        later(path);
    }
}

/// Deleted at the next restart. Files are asked first, their folders after,
/// so the folders are empty by then.
fn later(path: &Path) {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    unsafe {
        let _ = MoveFileExW(&HSTRING::from(path.as_os_str()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

/// After an update: the version "Apps" shows.
pub(crate) fn set_version(version: &str) -> Result<()> {
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_SZ};
    let w: Vec<u16> = version.encode_utf16().chain(Some(0)).collect();
    let (key, name) = (HSTRING::from(UNINSTALL_KEY), HSTRING::from("DisplayVersion"));
    unsafe { RegSetKeyValueW(HKEY_LOCAL_MACHINE, &key, &name, REG_SZ.0, Some(w.as_ptr().cast()), (w.len() * 2) as u32).ok()? };
    Ok(())
}

/// The entry in "Apps" (HKLM, only administrators can write it).
fn write_entry(dir: &Path, exe: &Path, bytes: u64) -> Result<()> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_DWORD,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(UNINSTALL_KEY),
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
    }
    let text = |name: &str, value: &str| -> Result<()> {
        let w: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes = unsafe { std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2) };
        unsafe { RegSetValueExW(key, &HSTRING::from(name), Some(0), REG_SZ, Some(bytes)).ok()? };
        Ok(())
    };
    let number = |name: &str, value: u32| -> Result<()> {
        unsafe { RegSetValueExW(key, &HSTRING::from(name), Some(0), REG_DWORD, Some(&value.to_le_bytes())).ok()? };
        Ok(())
    };
    let r = (|| -> Result<()> {
        text("DisplayName", "Asprena")?;
        text("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
        text("Publisher", "Asprena")?;
        text("DisplayIcon", &format!("{},0", exe.display()))?;
        text("InstallLocation", &dir.display().to_string())?;
        text("UninstallString", &uninstall_command(exe))?;
        number("NoModify", 1)?;
        number("NoRepair", 1)?;
        number("EstimatedSize", estimated_size_kb(bytes))?;
        Ok(())
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    r
}

fn shortcut_path() -> Result<PathBuf> {
    Ok(known_folder(&windows::Win32::UI::Shell::FOLDERID_CommonPrograms)?.join(SHORTCUT_NAME))
}

/// "Asprena" in the Start menu of every user.
fn make_shortcut(exe: &Path, dir: &Path) -> Result<()> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let lnk = shortcut_path()?;
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let r = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            link.SetDescription(&HSTRING::from("Asprena"))?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
            Ok(())
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        r
    }
}

/// `--uninstall` (from "Apps"): asks, removes it all with one UAC prompt,
/// and takes Asprena out of this user's sign-in programs. The settings stay,
/// unless the second question is answered with yes (no is the default).
pub fn run_uninstall() -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MESSAGEBOX_STYLE,
    };
    let dir = install_dir()?;
    let show = |text: String, style: MESSAGEBOX_STYLE| unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Asprena"), style) };
    let ask = format!(
        "Uninstall Asprena from {}?\n\nAsprena をアンインストールしますか？",
        dir.display(),
    );
    if show(ask, MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    let paths = asprena_core::config::AppPaths::resolve();
    let folders = paths.users_folders();
    let list: Vec<String> = folders.iter().map(|f| f.display().to_string()).collect();
    let ask = format!(
        "Delete your settings, plugins and logs too? They go to the Recycle Bin. Every copy of Asprena uses them.\n\n設定・プラグイン・ログも消しますか？ごみ箱に入ります。ほかの場所の Asprena も、同じ設定を使っています。\n「いいえ」なら、入れ直した時にそのまま使えます。\n\n{}",
        list.join("\n"),
    );
    let settings_too = !folders.is_empty() && show(ask, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES;
    let r = if crate::elevation::is_elevated() {
        run_uninstall_elevated()
    } else {
        match crate::elevation::run_elevated_and_wait(UNINSTALL_ELEVATED_ARG) {
            Ok(0) => Ok(()),
            Ok(code) => Err(anyhow!("exit code {code}")),
            Err(e) => Err(e),
        }
    };
    if let Err(e) = &r {
        let text = format!("Asprena was not uninstalled: {e:#}\n\nアンインストールできませんでした。");
        show(text, MB_OK | MB_ICONWARNING);
        return r;
    }
    remove_sign_in_entry(&dir);
    let _ = unsafe { windows::Win32::System::Registry::RegDeleteKeyW(windows::Win32::System::Registry::HKEY_CURRENT_USER, crate::platform::NOTIFIER_KEY) };
    if settings_too {
        // Held while they go, so no copy starts with them half gone. Another copy that runs keeps them.
        let r = match crate::platform::single_instance(&paths.config_dir) {
            Some(_held) => recycle(&folders),
            None => Err(anyhow!("another Asprena is running / ほかの Asprena が起動しています")),
        };
        if let Err(e) = &r {
            let text = format!("Asprena was uninstalled, but the settings are still there: {e:#}\n\nアンインストールは終わりましたが、設定は残っています。\n\n{}", list.join("\n"));
            show(text, MB_OK | MB_ICONWARNING);
        }
    }
    Ok(())
}

/// Moves `folders` to the Recycle Bin (Windows asks first if one does not fit in it).
fn recycle(folders: &[PathBuf]) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
    };
    // Each name ends with a zero, the list with another.
    let mut from: Vec<u16> = Vec::new();
    for f in folders {
        from.extend(f.as_os_str().encode_wide().chain([0]));
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() || folders.iter().any(|f| f.exists()) {
        bail!("the folders could not all be moved to the Recycle Bin ({code:#x})");
    }
    Ok(())
}

/// The elevated part: closes the installed copy if it runs, removes its admin
/// mode task, the UAC helper, the shortcut, the "Apps" entry and the files (the approved
/// plugins too). What is still in use goes at the next restart.
pub fn run_uninstall_elevated() -> Result<()> {
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_LOCAL_MACHINE};
    if !crate::elevation::is_elevated() {
        bail!("not elevated");
    }
    let dir = install_dir()?;
    crate::platform::quit_instances_in(&dir);
    if crate::elevation::task_in(&dir) {
        let _ = crate::elevation::remove_task();
    }
    // Unless a task of an older Asprena, in another place, uses it.
    if crate::elevation::task_exe().is_none() {
        let _ = crate::uac_setup::remove();
    }
    if let Ok(lnk) = shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(UNINSTALL_KEY));
    }
    if dir.exists() {
        plain_dir(&dir)?;
        // Everything is moved aside first, then deleted: what is still in use
        // (this exe) waits for the restart under `.old-<pid>`, not under its
        // own name, so an install before the restart is not deleted with it.
        let away = dir.join(format!(".old-{}", std::process::id()));
        let _ = std::fs::create_dir(&away);
        for name in entries(&dir)? {
            if !name.starts_with(".old-") {
                move_aside(&dir.join(&name), &away.join(&name));
            }
        }
        for name in entries(&dir)? {
            delete_now_or_later(&dir.join(&name));
        }
        if std::fs::remove_dir(&dir).is_err() {
            later(&dir);
        }
    }
    Ok(())
}

/// Moves `from` to `to`. A folder that cannot be moved as a whole (a file in
/// it is open) is moved file by file. Links are moved, not followed.
fn move_aside(from: &Path, to: &Path) {
    if std::fs::rename(from, to).is_ok() {
        return;
    }
    let Ok(m) = std::fs::symlink_metadata(from) else { return };
    if m.is_dir() && m.file_attributes() & ATTR_REPARSE == 0 {
        let _ = std::fs::create_dir(to);
        if let Ok(list) = std::fs::read_dir(from) {
            for e in list.flatten() {
                move_aside(&e.path(), &to.join(e.file_name()));
            }
        }
        let _ = std::fs::remove_dir(from);
    }
}

/// Takes the look at Windows sign-in out when it starts the installed copy
/// (HKCU of the user who uninstalls).
fn remove_sign_in_entry(dir: &Path) {
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let key = HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = HSTRING::from("Asprena");
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)).is_err() {
            return;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let value = String::from_utf16_lossy(&buf[..n]);
        let exe = asprena_core::startup::sign_in_entry_exe(&value);
        if Path::new(exe).parent().is_some_and(|p| same_dir(p, dir)) {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves two small folders in the Recycle Bin, so only run by hand.
    #[test]
    #[ignore]
    fn folders_go_to_the_recycle_bin() {
        let root = std::env::temp_dir().join(format!("asprena-recycle-{}", std::process::id()));
        let folders = ["one", "two"].map(|n| root.join(n).join("Asprena"));
        for f in &folders {
            std::fs::create_dir_all(f.join("plugins")).unwrap();
            std::fs::write(f.join("plugins").join("a.txt"), "a").unwrap();
        }
        std::fs::write(root.join("kept.txt"), "a").unwrap();
        recycle(&folders).unwrap();
        assert!(folders.iter().all(|f| !f.exists()));
        assert!(root.join("kept.txt").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
