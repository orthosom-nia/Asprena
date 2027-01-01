//! Plugins in admin mode: only approved copies run.
//!
//! In admin mode Asprena runs elevated, and a plugin DLL runs inside it with
//! the same rights. The plugin folders (`%APPDATA%`, folders added in the
//! settings, `plugins` beside a dev exe) can be changed by any program the
//! user runs, so loading from them would hand admin rights to whatever was
//! put there. So the elevated copy loads a plugin only from an approved copy:
//!
//! - Approving (settings page) asks UAC once. The elevated approver copies the
//!   plugin folder into `C:\Program Files\Asprena\approved-plugins\<id>\files`,
//!   a folder only admins (and SYSTEM) can read or change, and writes
//!   `approval.toml` beside it with the SHA-256 of what it copied.
//! - At each start, a plugin runs from its copy only while the user's folder
//!   still has the same SHA-256 (so changing the plugin, by the user or
//!   anything else, makes it "not approved" until approved again) and the copy
//!   is still what was approved.
//!
//! Plugins beside an exe installed under Program Files are trusted as they
//! are (only admins can change them).
//!
//! - Revoking (settings page, admin mode) asks UAC once and deletes the copy.
//!
//! In normal mode a plugin also runs only once the user allowed it, without UAC:
//! the user's config folder keeps `plugin-approvals.toml` (id, folder, SHA-256,
//! what it asks for) and the copies, `approved-plugins\<id>\files`, and a plugin
//! whose files changed waits to be allowed again. This is not a security boundary
//! (any program the user runs can change those, or run code itself); it lets the
//! user see what a new or changed plugin may do before it runs. It runs from a
//! copy only so that a plugin behaves the same in both modes. Plugins beside the
//! exe (shipped with Asprena) run as they are.

use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

/// `asprena.exe --approve-plugin <folder> <sha256>`: run elevated by UAC.
pub const APPROVE_ARG: &str = "--approve-plugin";
/// `asprena.exe --revoke-plugin <id>`: run elevated by UAC.
pub const REVOKE_ARG: &str = "--revoke-plugin";
/// Normal mode's approvals, in the config folder.
const USER_FILE: &str = "plugin-approvals.toml";
/// Where the copies are: in the install folder (admin mode) or the config folder.
const COPIES: &str = "approved-plugins";

const MAX_FILES: usize = 2000;
const MAX_BYTES: u64 = 256 << 20;
const RECORD: &str = "approval.toml";
const FILES: &str = "files";
const ERROR: &str = ".error";
const ATTR_REPARSE: u32 = 0x400;
const FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// Owner Administrators; only SYSTEM and Administrators, not inherited from
/// above, inherited by everything inside.
const ROOT_SDDL: &str = "O:BAG:SYD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// What the approver wrote beside the copy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub version: String,
    /// The user's plugin folder that was approved.
    pub source: String,
    pub sha256: String,
    pub input_send: bool,
    pub layout: bool,
}

/// A plugin folder read once: its SHA-256 and the `plugin.toml` among the
/// bytes that were hashed (so what is shown is what is approved).
pub struct Snapshot {
    pub sha256: String,
    pub manifest: String,
}

pub enum Check {
    /// Load from this folder (the approved copy).
    Approved(PathBuf),
    /// Never approved.
    NotApproved,
    /// Approved once, but the plugin changed (or its copy is not what was
    /// approved).
    Changed,
}

/// `C:\Program Files\Asprena\approved-plugins` (the real Program Files,
/// from the system, not from an environment variable).
pub fn root() -> Result<PathBuf> {
    Ok(crate::install::install_dir()?.join(COPIES))
}

/// True when `dir` is inside the real Program Files (only admins can change it).
pub fn in_program_files(dir: &Path) -> bool {
    let Ok(root) = root() else { return false };
    let Some(pf) = root.parent().and_then(Path::parent) else { return false };
    // Judge the resolved paths only: a junction under Program Files pointing
    // outside does not pass, and a missing folder fails closed. Checking the
    // raw text first would wrongly refuse \\?\ and 8.3 spellings of a folder
    // that really is inside.
    let (Ok(dir), Ok(pf)) = (std::fs::canonicalize(dir), std::fs::canonicalize(pf)) else {
        return false;
    };
    is_under_lexical(&dir, &pf)
}

/// True when `dir` is strictly under `base` after lexical normalization
/// (separators, case, trailing separators, `.` and `..`). Does not touch the disk.
fn is_under_lexical(dir: &Path, base: &Path) -> bool {
    let base = lexical(base);
    if base.is_empty() {
        return false;
    }
    let dir = lexical(dir);
    dir.starts_with(&format!("{base}\\"))
}

/// `p` as Windows compares folder names: `/` as `\`, no case, no trailing
/// separator, `.` and `..` worked out. By the text only: links are not looked at.
fn lexical(p: &Path) -> String {
    let text = p.to_string_lossy().replace('/', "\\").to_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    for (i, part) in text.split('\\').enumerate() {
        match part {
            // A leading "\\" (a share or \\?\) keeps its empty parts.
            "" if i < 2 && text.starts_with("\\\\") => parts.push(part),
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| !l.is_empty() && *l != ".." && !l.ends_with(':')) => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("\\")
}

/// Whether the plugin in `source` (id `id`) may run in admin mode, and from where.
pub fn check(source: &Path, id: &str) -> Check {
    let Ok(root) = root() else { return Check::NotApproved };
    let dir = root.join(id);
    let Some(record) = read_record(&dir) else { return Check::NotApproved };
    if record.id != id || !same_path(&record.source, source) {
        return Check::NotApproved;
    }
    let ok = |d: &Path| hash_folder(d).map(|s| s.sha256 == record.sha256).unwrap_or(false);
    if !ok(source) || !ok(&dir.join(FILES)) {
        return Check::Changed;
    }
    Check::Approved(dir.join(FILES))
}

/// The SHA-256 the approval of `id` was given for, if any.
pub fn approved_sha(id: &str) -> Option<String> {
    read_record(&root().ok()?.join(id)).map(|r| r.sha256)
}

/// Normal mode: loads the user's `plugin-approvals.toml` once so callers checking
/// multiple plugins do not re-read and re-parse it per plugin.
pub fn load_user_records(config_dir: &Path) -> Vec<Record> {
    read_user(config_dir)
}

/// Normal mode: whether the plugin in `source` (id `id`) was allowed as it is now,
/// using already-loaded `records` from [`load_user_records`]. A copy that is not there
/// (allowed by an older version, or cleaned up) is made again.
pub fn user_check_with(config_dir: &Path, records: &[Record], source: &Path, id: &str) -> Check {
    let Some(r) = records.iter().find(|r| r.id == id) else { return Check::NotApproved };
    if !same_path(&r.source, source) {
        return Check::NotApproved;
    }
    let ok = |d: &Path| hash_folder(d).is_ok_and(|s| s.sha256 == r.sha256);
    if !ok(source) {
        return Check::Changed;
    }
    let dir = config_dir.join(COPIES).join(id);
    if !dir.exists() {
        if let Err(e) = user_copy(config_dir, source, id, &r.sha256) {
            log::warn!("plugin {id}: runs from its own folder, could not copy it: {e:#}");
            return Check::Approved(source.to_path_buf());
        }
    }
    let files = dir.join(FILES);
    if ok(&files) { Check::Approved(files) } else { Check::Changed }
}

/// Normal mode: makes the copy of `source` that runs (in place of an older one), if it is
/// still what `sha256` was taken of.
fn user_copy(config_dir: &Path, source: &Path, id: &str, sha256: &str) -> Result<()> {
    let root = config_dir.join(COPIES);
    std::fs::create_dir_all(&root)?;
    let staging = root.join(format!(".staging-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| {
        if copy_folder(source, &staging.join(FILES))?.sha256 != sha256 {
            bail!("the plugin changed after it was shown");
        }
        swap_in(&root, &staging, id)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Normal mode: deletes the copies of plugins whose folder is gone, and what a copy that
/// was cut short left. (Should the folder come back, its copy is made again.)
pub fn user_tidy(config_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(config_dir.join(COPIES)) else { return };
    let records = read_user(config_dir);
    for e in entries.flatten() {
        let name = e.file_name();
        let used = records.iter().any(|r| name == r.id.as_str() && Path::new(&r.source).join("plugin.toml").exists());
        if !used {
            if let Err(err) = std::fs::remove_dir_all(e.path()) {
                log::warn!("could not remove {}: {err}", e.path().display());
            }
        }
    }
}

/// Normal mode: whether the plugin in `source` (id `id`) was allowed as it is now.
pub fn user_check(config_dir: &Path, source: &Path, id: &str) -> Check {
    user_check_with(config_dir, &read_user(config_dir), source, id)
}

/// Normal mode: allows the plugin in `source` as it was when `snap` was taken.
pub fn user_approve(config_dir: &Path, source: &Path, snap: &Snapshot) -> Result<()> {
    let m = crate::dllplugin::Manifest::parse(&snap.manifest)?;
    let mut all = read_user(config_dir);
    all.retain(|r| r.id != m.id);
    all.push(Record {
        id: m.id.clone(),
        version: m.version.clone(),
        source: source.to_string_lossy().trim_end_matches('\\').to_string(),
        sha256: snap.sha256.clone(),
        input_send: m.input_send,
        layout: m.layout,
    });
    all.sort_by(|a, b| a.id.cmp(&b.id));
    asprena_core::safefs::create_dir_all_guarded(config_dir, crate::elevation::is_elevated())?;
    user_copy(config_dir, source, &m.id, &snap.sha256)?;
    let text = toml::to_string(&UserFile { plugin: all })?;
    asprena_core::safefs::write_replace_guarded(&config_dir.join(USER_FILE), text.as_bytes(), crate::elevation::is_elevated())?;
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
struct UserFile {
    #[serde(default)]
    plugin: Vec<Record>,
}

fn read_user(config_dir: &Path) -> Vec<Record> {
    std::fs::read_to_string(config_dir.join(USER_FILE))
        .ok()
        .and_then(|t| toml::from_str::<UserFile>(&t).ok())
        .map(|f| f.plugin)
        .unwrap_or_default()
}

fn read_record(dir: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(dir.join(RECORD)).ok()?;
    toml::from_str(&text).ok()
}

fn same_path(a: &str, b: &Path) -> bool {
    let norm = |s: &str| s.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    norm(a) == norm(&b.to_string_lossy())
}

/// Reads every file under `dir` (no links or junctions; size and count
/// limited), in name order, and hashes names and contents.
pub fn hash_folder(dir: &Path) -> Result<Snapshot> {
    walk(dir, |_, _| Ok(()))
}

/// Like [`hash_folder`], also writing each file under `dst`.
fn copy_folder(src: &Path, dst: &Path) -> Result<Snapshot> {
    walk(src, |rel, bytes| {
        let to = dst.join(rel.replace('/', "\\"));
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&to, bytes).with_context(|| format!("writing {}", to.display()))
    })
}

fn normalize_final_path(path: &str) -> String {
    let s = path.replace('/', "\\").to_lowercase();
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\unc\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    };
    stripped.trim_end_matches('\\').to_string()
}

fn final_path(file: &std::fs::File) -> Result<String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, GETFINALPATHNAMEBYHANDLE_FLAGS, VOLUME_NAME_DOS,
    };
    let handle = HANDLE(file.as_raw_handle());
    let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
    let mut buf = vec![0u16; 260];
    let mut len = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, flags) } as usize;
    if len == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    if len >= buf.len() {
        buf.resize(len + 1, 0);
        len = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, flags) } as usize;
        if len == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        if len >= buf.len() {
            bail!("final path grew unexpectedly");
        }
    }
    Ok(normalize_final_path(&String::from_utf16_lossy(&buf[..len])))
}

fn walk(dir: &Path, mut each: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<Snapshot> {
    // Pin the root directory by handle before listing so an intermediate
    // directory swapped for a junction cannot escape the root.
    let root_handle = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FLAG_OPEN_REPARSE_POINT | FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .with_context(|| format!("opening {}", dir.display()))?;
    let root_meta = root_handle.metadata()?;
    if root_meta.file_attributes() & ATTR_REPARSE != 0 || !root_meta.is_dir() {
        bail!("{} is a link or junction", dir.display());
    }
    let root_prefix = format!(
        "{}\\",
        final_path(&root_handle).with_context(|| format!("resolving {}", dir.display()))?
    );
    let mut files = Vec::new();
    list(dir, "", &mut files, 0)?;
    files.sort();
    let mut sha = Sha256::new()?;
    let mut total = 0u64;
    let mut manifest = None;
    for rel in &files {
        let path = dir.join(rel.replace('/', "\\"));
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let meta = f.metadata()?;
        if meta.file_attributes() & ATTR_REPARSE != 0 || !meta.is_file() {
            bail!("{} is a link", path.display());
        }
        let resolved = final_path(&f).with_context(|| format!("resolving {}", path.display()))?;
        if !resolved.starts_with(&root_prefix) {
            bail!("{} resolves outside {}", path.display(), dir.display());
        }
        let mut bytes = Vec::new();
        f.by_ref().take(MAX_BYTES - total + 1).read_to_end(&mut bytes)?;
        total += bytes.len() as u64;
        if total > MAX_BYTES {
            bail!("the plugin folder is over {} MB", MAX_BYTES >> 20);
        }
        sha.update(rel.as_bytes())?;
        sha.update(&[0])?;
        sha.update(&(bytes.len() as u64).to_le_bytes())?;
        sha.update(&bytes)?;
        if rel == "plugin.toml" {
            manifest = Some(String::from_utf8(bytes.clone()).context("plugin.toml is not UTF-8")?);
        }
        each(rel, &bytes)?;
    }
    Ok(Snapshot {
        sha256: sha.finish()?,
        manifest: manifest.ok_or_else(|| anyhow!("no plugin.toml"))?,
    })
}

pub(crate) fn list(dir: &Path, prefix: &str, out: &mut Vec<String>, depth: u32) -> Result<()> {
    if depth > 16 {
        bail!("{} is nested too deep", dir.display());
    }
    let dir_meta = std::fs::symlink_metadata(dir).with_context(|| format!("listing {}", dir.display()))?;
    if dir_meta.file_attributes() & ATTR_REPARSE != 0 || !dir_meta.is_dir() {
        bail!("{} is a link or junction", dir.display());
    }
    for entry in std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let entry = entry?;
        // The entry itself (FindNextFile data): links are not followed.
        let meta = entry.metadata()?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| anyhow!("a file name in {} is not text", dir.display()))?;
        if meta.file_attributes() & ATTR_REPARSE != 0 {
            bail!("{} is a link or junction", entry.path().display());
        }
        let rel = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        if meta.is_dir() {
            list(&entry.path(), &rel, out, depth + 1)?;
        } else if meta.is_file() {
            out.push(rel);
            if out.len() > MAX_FILES {
                bail!("over {MAX_FILES} files in {}", dir.display());
            }
        }
    }
    Ok(())
}

/// SHA-256 of `bytes`, as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> Result<String> {
    let mut sha = Sha256::new()?;
    sha.update(bytes)?;
    sha.finish()
}

/// SHA-256 through Windows' own provider (BCrypt).
pub(crate) struct Sha256 {
    alg: windows::Win32::Security::Cryptography::BCRYPT_ALG_HANDLE,
    hash: windows::Win32::Security::Cryptography::BCRYPT_HASH_HANDLE,
}

impl Sha256 {
    pub(crate) fn new() -> Result<Self> {
        use windows::Win32::Security::Cryptography::*;
        unsafe {
            let mut alg = BCRYPT_ALG_HANDLE::default();
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, None, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok()?;
            let mut hash = BCRYPT_HASH_HANDLE::default();
            if let Err(e) = BCryptCreateHash(alg, &mut hash, None, None, 0).ok() {
                let _ = BCryptCloseAlgorithmProvider(alg, 0);
                return Err(e.into());
            }
            Ok(Self { alg, hash })
        }
    }

    pub(crate) fn update(&mut self, data: &[u8]) -> Result<()> {
        unsafe { windows::Win32::Security::Cryptography::BCryptHashData(self.hash, data, 0).ok()? };
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<String> {
        let mut out = [0u8; 32];
        unsafe { windows::Win32::Security::Cryptography::BCryptFinishHash(self.hash, &mut out, 0).ok()? };
        Ok(out.iter().map(|b| format!("{b:02x}")).collect())
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        use windows::Win32::Security::Cryptography::*;
        unsafe {
            let _ = BCryptDestroyHash(self.hash);
            let _ = BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

/// Asks UAC to approve the plugin in `source` as it was when `sha256` was
/// taken. Through Explorer, so an elevated Asprena still gets a real UAC
/// prompt. Returns at once; [`approved_sha`] shows when it is done.
pub fn request(source: &Path, sha256: &str) -> Result<()> {
    take_error();
    let exe = std::env::current_exe()?;
    let src = source.to_string_lossy().trim_end_matches('\\').to_string();
    if src.contains('"') {
        bail!("bad folder name");
    }
    let args = format!("{APPROVE_ARG} \"{src}\" {sha256}");
    let exe = exe.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        if let Err(e) = crate::shellexec::via_explorer(&exe, Some(&args), "runas") {
            log::warn!("plugin approval: could not ask UAC: {e:#}");
        }
    });
    Ok(())
}

/// The elevated approver: copies `source` into the approved folder if it is
/// still exactly what was shown (`expected` SHA-256).
pub fn run_approver(source: &str, expected: &str) -> Result<()> {
    if !crate::elevation::is_elevated() {
        bail!("not elevated");
    }
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("bad hash");
    }
    let root = prepare_root()?;
    let staging = root.join(format!(".staging-{}", std::process::id()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    std::fs::create_dir(&staging)?;
    let result = (|| -> Result<()> {
        let snap = copy_folder(Path::new(source), &staging.join(FILES))?;
        if snap.sha256 != expected {
            bail!("the plugin changed after it was shown");
        }
        let m = crate::dllplugin::Manifest::parse(&snap.manifest)?;
        let record = Record {
            id: m.id.clone(),
            version: m.version.clone(),
            source: source.to_string(),
            sha256: snap.sha256,
            input_send: m.input_send,
            layout: m.layout,
        };
        std::fs::write(staging.join(RECORD), toml::to_string(&record)?)?;
        swap_in(&root, &staging, &m.id)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Puts the finished copy `staging` in place as `root\<id>`, instead of the one there.
fn swap_in(root: &Path, staging: &Path, id: &str) -> Result<()> {
    let target = root.join(id);
    let backup = match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_attributes() & ATTR_REPARSE != 0 || !meta.is_dir() {
                bail!("{} is not a plain folder", target.display());
            }
            let old = root.join(format!(".old-{}", std::process::id()));
            match std::fs::symlink_metadata(&old) {
                Ok(om) => {
                    if om.file_attributes() & ATTR_REPARSE != 0 || !om.is_dir() {
                        bail!("{} is not a plain folder", old.display());
                    }
                    std::fs::remove_dir_all(&old)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            std::fs::rename(&target, &old)?;
            Some(old)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if let Err(e) = std::fs::rename(staging, &target) {
        if let Some(old) = backup {
            if let Err(re) = std::fs::rename(&old, &target) {
                return Err(anyhow!(
                    "replacing {} failed ({e}); restoring previous approval from {} also failed ({re})",
                    target.display(),
                    old.display()
                ));
            }
        }
        return Err(e.into());
    }
    if let Some(old) = backup {
        // Backup name starts with '.', which fails valid_id and is never loaded as a plugin.
        if let Err(e) = std::fs::remove_dir_all(&old) {
            log::warn!("approved {id}, but could not remove old copy {}: {e}", old.display());
        }
    }
    Ok(())
}

/// Why the elevated part stopped is left beside the copies for the Asprena that asked: Explorer,
/// which starts it, gives no exit code.
pub fn leave_error(e: &anyhow::Error) {
    if let Ok(root) = root() {
        let _ = std::fs::write(root.join(ERROR), format!("{e:#}"));
    }
}

pub fn take_error() -> Option<String> {
    let file = root().ok()?.join(ERROR);
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    Some(text)
}

/// Asks UAC to delete the approved copy of `id`. Returns at once;
/// [`approved_sha`] is None when it is done.
pub fn request_revoke(id: &str) -> Result<()> {
    take_error();
    if !valid_id(id) {
        bail!("bad plugin id");
    }
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let args = format!("{REVOKE_ARG} {id}");
    std::thread::spawn(move || {
        if let Err(e) = crate::shellexec::via_explorer(&exe, Some(&args), "runas") {
            log::warn!("plugin revoke: could not ask UAC: {e:#}");
        }
    });
    Ok(())
}

/// The elevated revoker: deletes `approved-plugins\<id>` (only a plain folder
/// whose record names that id).
pub fn run_revoker(id: &str) -> Result<()> {
    if !crate::elevation::is_elevated() {
        bail!("not elevated");
    }
    if !valid_id(id) {
        bail!("bad plugin id");
    }
    let dir = root()?.join(id);
    let Ok(m) = std::fs::symlink_metadata(&dir) else { return Ok(()) };
    if m.file_attributes() & ATTR_REPARSE != 0 || !m.is_dir() {
        bail!("{} is not a plain folder", dir.display());
    }
    if read_record(&dir).is_some_and(|r| r.id != id) {
        bail!("{} holds another plugin", dir.display());
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The ids Manifest::parse takes: each its own folder name (no path separators or ".."; Windows
/// drops a dot at the end). One at the start is for our own folders (`.staging-`, `.old-`).
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Gives everything in `dir` the owner and the access of `sd`.
fn secure_descendants(dir: &Path, sd: windows::Win32::Security::PSECURITY_DESCRIPTOR, depth: u32) -> Result<()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{
        SetKernelObjectSecurity, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    };
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const WRITE_DAC: u32 = 0x0004_0000;
    const WRITE_OWNER: u32 = 0x0008_0000;
    if depth > 32 {
        bail!("{} is nested too deep", dir.display());
    }
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    for entry in std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let f = std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | WRITE_DAC | WRITE_OWNER)
            .custom_flags(FLAG_OPEN_REPARSE_POINT | FLAG_BACKUP_SEMANTICS)
            .open(&path)
            .with_context(|| format!("opening {} to secure", path.display()))?;
        let meta = f.metadata()?;
        if meta.file_attributes() & ATTR_REPARSE != 0 {
            bail!("{} is a link or junction", path.display());
        }
        // Apply to the opened handle so a concurrent swap cannot redirect ACL changes. (Not
        // SetSecurityInfo: it also goes over what is inside, which this handle may not.)
        unsafe { SetKernelObjectSecurity(HANDLE(f.as_raw_handle()), info, sd) }.with_context(|| format!("securing {}", path.display()))?;
        if meta.is_dir() {
            secure_descendants(&path, sd, depth + 1)?;
        }
    }
    Ok(())
}

/// Makes `Program Files\Asprena\approved-plugins` with its locked-down
/// access (again, when it exists), refusing links on the way.
fn prepare_root() -> Result<PathBuf> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        SetFileSecurityW, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    };
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    let root = root()?;
    let base = root.parent().ok_or_else(|| anyhow!("no parent"))?;
    if !base.exists() {
        std::fs::create_dir(base)?;
    }
    let not_link = |p: &Path| -> Result<()> {
        let m = std::fs::symlink_metadata(p)?;
        if m.file_attributes() & ATTR_REPARSE != 0 || !m.is_dir() {
            bail!("{} is not a plain folder", p.display());
        }
        Ok(())
    };
    not_link(base)?;
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(ROOT_SDDL), SDDL_REVISION_1, &mut sd, None)?;
        let path = HSTRING::from(root.as_os_str());
        let r = (|| -> Result<()> {
            if !root.exists() {
                let sa = SECURITY_ATTRIBUTES {
                    nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: sd.0,
                    bInheritHandle: false.into(),
                };
                CreateDirectoryW(&path, Some(&sa))?;
            }
            not_link(&root)?;
            SetFileSecurityW(
                &path,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                sd,
            )
            .ok()?;
            secure_descendants(&root, sd, 0)
        })();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r?;
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_approvals() {
        let root = std::env::temp_dir().join(format!("ld-allow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (config, plug) = (root.join("config"), root.join("p"));
        std::fs::create_dir_all(&plug).unwrap();
        std::fs::write(plug.join("plugin.toml"), "id = 'a.b'\nname = 'A'\nversion = '1'\nabi = 2\ndll = 'a.dll'\ninput_send = true\n").unwrap();
        std::fs::write(plug.join("a.dll"), b"one").unwrap();
        assert!(matches!(user_check(&config, &plug, "a.b"), Check::NotApproved));
        let snap = hash_folder(&plug).unwrap();
        user_approve(&config, &plug, &snap).unwrap();
        // It runs from a copy, which is made again when it is missing.
        let copy = config.join(COPIES).join("a.b").join(FILES);
        for _ in 0..2 {
            assert!(matches!(user_check(&config, &plug, "a.b"), Check::Approved(d) if d == copy));
            assert_eq!(std::fs::read(copy.join("a.dll")).unwrap(), b"one");
            std::fs::remove_dir_all(config.join(COPIES)).unwrap();
        }
        // Another id, or the same id in another folder, is not allowed by it.
        assert!(matches!(user_check(&config, &plug, "other"), Check::NotApproved));
        assert!(matches!(user_check(&config, &root, "a.b"), Check::NotApproved));
        // A changed file waits to be allowed again.
        std::fs::write(plug.join("a.dll"), b"two").unwrap();
        assert!(matches!(user_check(&config, &plug, "a.b"), Check::Changed));
        let snap = hash_folder(&plug).unwrap();
        user_approve(&config, &plug, &snap).unwrap();
        assert!(matches!(user_check(&config, &plug, "a.b"), Check::Approved(_)));
        assert_eq!(std::fs::read(copy.join("a.dll")).unwrap(), b"two");
        assert_eq!(read_user(&config).len(), 1);
        // A plugin that wrote into its own folder (the copy) waits too, as in admin mode.
        std::fs::write(copy.join("log.txt"), b"x").unwrap();
        assert!(matches!(user_check(&config, &plug, "a.b"), Check::Changed));
        user_approve(&config, &plug, &snap).unwrap();
        assert!(!copy.join("log.txt").exists());
        // The copy goes with the plugin's folder, and comes back with it.
        std::fs::create_dir_all(config.join(COPIES).join(".old-1")).unwrap();
        user_tidy(&config);
        assert!(copy.exists() && !config.join(COPIES).join(".old-1").exists());
        let away = root.join("away");
        std::fs::rename(&plug, &away).unwrap();
        user_tidy(&config);
        assert!(!config.join(COPIES).join("a.b").exists());
        std::fs::rename(&away, &plug).unwrap();
        assert!(matches!(user_check(&config, &plug, "a.b"), Check::Approved(d) if d == copy));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every approval after the first goes over the copies that are there already.
    #[test]
    fn copies_that_are_there_are_secured_again() {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
        let root = std::env::temp_dir().join(format!("asprena-secure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a.b/files/sub")).unwrap();
        std::fs::write(root.join("a.b/files/sub/x.dll"), b"x").unwrap();
        std::fs::write(root.join("a.b/approval.toml"), b"x").unwrap();
        // The user's own access stands in for that of the administrators.
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        unsafe {
            GetNamedSecurityInfoW(&HSTRING::from(root.as_os_str()), SE_FILE_OBJECT, info, None, None, None, None, &mut sd).ok().unwrap();
        }
        for _ in 0..2 {
            secure_descendants(&root, sd, 0).unwrap();
        }
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn revoke_ids() {
        assert!(valid_id("asprena.wrist"));
        for bad in ["", ".", "..", ".staging-1", "a/b", "a\\b", "c:x", "a b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn normalize_final_paths() {
        assert_eq!(normalize_final_path(r"\\?\C:\Program Files\Asprena\"), r"c:\program files\asprena");
        assert_eq!(normalize_final_path(r"\\?\UNC\Server\Share\Plugins\"), r"\\server\share\plugins");
        assert_eq!(normalize_final_path(r"\\?\unc\Server\Share/Sub/"), r"\\server\share\sub");
        assert_eq!(normalize_final_path(r"D:/Plugins/Test///"), r"d:\plugins\test");
    }

    #[test]
    fn program_files_lexical() {
        let pf = Path::new(r"C:\Program Files");
        assert!(is_under_lexical(Path::new(r"C:\Program Files\Asprena\plugins"), pf));
        assert!(is_under_lexical(Path::new(r"C:/Program Files/Asprena/plugins/"), Path::new(r"C:\Program Files\")));
        assert!(is_under_lexical(Path::new(r"c:\PROGRAM FILES\asprena\plugins"), pf));
        assert!(is_under_lexical(Path::new(r"C:\Program Files\Asprena\.\sub\..\plugins"), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files\..\Users\evil"), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files\Asprena\..\..\evil"), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files\Asprena\.."), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files Evil\Asprena\plugins"), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files"), pf));
        assert!(!is_under_lexical(Path::new(r"C:\Program Files\"), pf));
        assert!(!is_under_lexical(Path::new(r"D:\Program Files\Asprena\plugins"), pf));
        let pf_canon = Path::new(r"\\?\C:\Program Files");
        assert!(is_under_lexical(Path::new(r"\\?\C:\Program Files\Asprena\plugins"), pf_canon));
        assert!(!is_under_lexical(Path::new(r"\\?\C:\Program Files Evil\Asprena"), pf_canon));
    }
}
