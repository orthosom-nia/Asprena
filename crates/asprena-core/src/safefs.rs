//! Writing files without following links.
//!
//! In admin mode Asprena runs elevated but keeps its settings in the user's
//! own folders, which any program the user runs can change. A program could
//! put a link (or a hard link) where Asprena writes, so that the elevated
//! write lands in a file only admins may change. Writing a new file
//! (`create_new`, which never opens an existing name, link or not) and moving
//! it over the old name (which replaces the name, not what it pointed to)
//! never writes through a link.
//!
//! That covers the final component only. An ancestor folder swapped for a
//! junction would still steer the write, so `write_replace_guarded` can
//! refuse a path reached through any link. Callers ask for that only while
//! elevated: in normal mode a junction redirecting the config folder is a
//! legitimate setup and the write lands where the user pointed it, with the
//! user's own rights; elevated, the same redirect could land in a place
//! only admins may change.
//!
//! Deliberate limits, weighed and left as they are:
//! - The new file gets the parent folder's default ACL and attributes, not
//!   the old file's. Settings folders are the user's own, so the defaults
//!   are the ones the file was created with in the first place.
//! - The parent folder is not synced after the rename. A crash or power
//!   loss can bring the old contents back, but never a torn half-written
//!   file: the temporary file is synced before it is renamed over.
//! - The link check and the write are not atomic. An ancestor swapped for
//!   a junction between them is not caught (closing that needs more than
//!   std offers). Even then the final name is replaced, never written
//!   through, and the temporary file's random `create_new` name means a
//!   planted link there is never opened.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Replaces `path` with `bytes`: writes a new temporary file beside it,
/// then renames it over `path`. Links in ancestor folders are followed
/// (normal mode; see the module notes).
pub fn write_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_replace_guarded(path, bytes, false)
}

/// As `write_replace`. With `reject_linked`, a `path` that is a link or is
/// reached through one (or whose ancestors cannot be checked) is refused
/// before anything is created; callers pass that while elevated.
pub fn write_replace_guarded(path: &Path, bytes: &[u8], reject_linked: bool) -> std::io::Result<()> {
    write_replace_guarded_with(path, reject_linked, |f| f.write_all(bytes))
}

/// As `write_replace_guarded`, with `write` filling the temporary file (a
/// large file written piece by piece). Nothing replaces `path` if it fails.
pub fn write_replace_guarded_with(
    path: &Path,
    reject_linked: bool,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Checked before any side effect: a path with no file name (a root,
    // "..", empty) or one that is an existing folder can never be
    // replaced, and must not leave a temporary file behind trying.
    let Some(file_name) = path.file_name() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("not a file path: {}", path.display()),
        ));
    };
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("is a folder: {}", path.display()),
        ));
    }
    if reject_linked && has_link(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "{} is reached through a link or junction; not writing to it while elevated",
                path.display()
            ),
        ));
    }
    let (tmp, mut f) = create_beside(path, file_name)?;
    let r = (|| {
        write(&mut f)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// A random temporary name, created new: a leftover or planted
/// `<path>.tmp` (file or folder) neither blocks the save nor is
/// deleted by it, and a planted link at a guessed name is never
/// opened -- `create_new` fails on the name and another is tried.
fn create_beside(path: &Path, file_name: &std::ffi::OsStr) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    for _ in 0..16 {
        let tmp = tmp_of(path, file_name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("no free temporary file name beside {}", path.display()),
    ))
}

/// `create_dir_all`, refusing first when `reject_linked` and `dir` is or
/// is reached through a link: creating folders through a junction swapped
/// in after startup would put them in the link target before the guarded
/// write that follows gets to refuse. Missing parts are fine (they are
/// what is being created); a linked ancestor is not.
pub fn create_dir_all_guarded(dir: &Path, reject_linked: bool) -> std::io::Result<()> {
    if reject_linked && has_link(dir) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "{} is reached through a link or junction; not writing to it while elevated",
                dir.display()
            ),
        ));
    }
    std::fs::create_dir_all(dir)
}

fn tmp_of(path: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let mut name = file_name.to_os_string();
    name.push(format!(".tmp-{:016x}", next_random()));
    path.with_file_name(name)
}

/// Unpredictable enough for a temporary name (not a secret): the clock,
/// the process, and a counter, mixed. Collisions are retried by the
/// caller, so this only has to make guessing impractical.
fn next_random() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = t ^ ((std::process::id() as u64) << 32) ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    // splitmix64 finaliser: spreads nearby inputs over the whole range.
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// True when some folder on `path` (or `path` itself) is a symbolic link or a
/// junction. Parts that do not exist yet are skipped (a first save creates
/// them); a part that cannot be checked for any other reason counts as a
/// link, so callers refusing links fail closed instead of open.
pub fn has_link(path: &Path) -> bool {
    // Rebuild from components and check every prefix. Checking `path`
    // itself misses a link written with a trailing slash or "/.":
    // symlink_metadata("link/") follows the link to its target, and
    // parent() of "link/." jumps straight past "link". Components
    // normalise both spellings away, so the link itself is checked.
    let mut cur = PathBuf::new();
    for part in path.components() {
        cur.push(part.as_os_str());
        // "C:" alone means the current folder of that drive, not a part of `path`.
        if matches!(part, std::path::Component::Prefix(_)) {
            continue;
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(m) => {
                if m.file_type().is_symlink() {
                    return true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ld-safefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tmp_leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn a_failed_write_changes_nothing() {
        let dir = test_dir("failed");
        let f = dir.join("a.zip");
        write_replace(&f, b"one").unwrap();
        let cut = |f: &mut std::fs::File| f.write_all(b"tw").and_then(|()| Err(std::io::Error::other("cut")));
        assert!(write_replace_guarded_with(&f, false, cut).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"one");
        assert!(tmp_leftovers(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replaces_and_leaves_no_tmp() {
        let dir = test_dir("replace");
        let f = dir.join("a.toml");
        write_replace(&f, b"one").unwrap();
        // A file at the old fixed temporary name is the user's, not ours:
        // it is neither written through nor deleted.
        std::fs::write(dir.join("a.toml.tmp"), b"old").unwrap();
        write_replace(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        assert_eq!(std::fs::read(dir.join("a.toml.tmp")).unwrap(), b"old");
        // A folder planted at the fixed name cannot block saving either.
        std::fs::create_dir_all(dir.join("b.toml.tmp")).unwrap();
        write_replace(&dir.join("b.toml"), b"x").unwrap();
        assert_eq!(std::fs::read(dir.join("b.toml")).unwrap(), b"x");
        assert!(tmp_leftovers(&dir).is_empty(), "{:?}", tmp_leftovers(&dir));
        assert!(!has_link(&f));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_invalid_path_is_refused_before_any_side_effect() {
        let dir = test_dir("invalid");
        for bad in [PathBuf::new(), PathBuf::from(".."), dir.clone()] {
            let err = write_replace(&bad, b"x").unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{}", bad.display());
        }
        assert!(tmp_leftovers(&dir).is_empty(), "{:?}", tmp_leftovers(&dir));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing was created");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn guarded_write_refuses_a_linked_ancestor_only_when_asked() {
        let dir = test_dir("guarded");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("linkdir")).unwrap();
        let through_link = dir.join("linkdir/config.toml");
        // Elevated: refused, and nothing lands in the link target.
        let err = write_replace_guarded(&through_link, b"x", true).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!dir.join("real/config.toml").exists());
        // Normal mode: a deliberate redirect keeps working.
        write_replace_guarded(&through_link, b"x", false).unwrap();
        assert_eq!(std::fs::read(dir.join("real/config.toml")).unwrap(), b"x");
        // Folders that do not exist yet are not refused for their
        // absence: a first save creates them, then writes guarded.
        create_dir_all_guarded(&dir.join("plain/sub"), true).unwrap();
        write_replace_guarded(&dir.join("plain/sub/config.toml"), b"y", true).unwrap();
        assert!(!has_link(&dir.join("not-there/yet.toml")), "missing parts are not links");
        // But creating through the link is refused before anything is
        // made in the target, while normal mode may.
        let err = create_dir_all_guarded(&dir.join("linkdir/new"), true).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!dir.join("real/new").exists());
        create_dir_all_guarded(&dir.join("linkdir/new"), false).unwrap();
        assert!(dir.join("real/new").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn has_link_fails_closed_when_a_part_cannot_be_checked() {
        let dir = test_dir("fail-closed");
        let f = dir.join("a.toml");
        std::fs::write(&f, b"x").unwrap();
        // Metadata under a regular file errors (ENOTDIR), which is not
        // "does not exist": it must count as a link, not as clear.
        assert!(has_link(&f.join("child.toml")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn has_link_sees_a_link_with_a_trailing_slash() {
        let dir = test_dir("link");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::fs::write(dir.join("real/f.toml"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("linkdir")).unwrap();
        std::os::unix::fs::symlink(dir.join("real/f.toml"), dir.join("linkfile")).unwrap();
        assert!(has_link(&dir.join("linkdir")));
        assert!(has_link(&PathBuf::from(format!("{}/", dir.join("linkdir").display()))));
        assert!(has_link(&dir.join("linkdir/.")));
        assert!(has_link(&PathBuf::from(format!("{}/", dir.join("linkfile").display()))));
        assert!(has_link(&dir.join("linkdir/f.toml")), "link ancestor");
        assert!(!has_link(&PathBuf::from(format!("{}/", dir.join("real").display()))));
        assert!(!has_link(&dir.join("real/f.toml")));
        assert!(!has_link(&dir.join("not-there/yet.toml")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, windows))]
mod junction_tests {
    use super::*;

    #[test]
    fn junctions_are_links_and_the_current_folder_does_not_matter() {
        let dir = std::env::temp_dir().join(format!("asprena-junction-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let link = dir.join("link");
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(dir.join("real")).output().unwrap();
        assert!(made.status.success());
        assert!(has_link(&link));
        assert!(has_link(&PathBuf::from(format!("{}\\", link.display()))));
        assert!(has_link(&link.join("x")));
        assert!(!has_link(&dir.join("real")));
        // A guarded (elevated) write through the junction is refused and
        // lands nothing in the target; an unguarded one follows it.
        let err = write_replace_guarded(&link.join("config.toml"), b"x", true).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!dir.join("real/config.toml").exists());
        write_replace_guarded(&link.join("config.toml"), b"x", false).unwrap();
        assert_eq!(std::fs::read(dir.join("real/config.toml")).unwrap(), b"x");
        // Standing in a junction must not make unrelated absolute paths look linked.
        let was = std::env::current_dir().unwrap();
        std::env::set_current_dir(&link).unwrap();
        let seen = has_link(&dir.join("real"));
        std::env::set_current_dir(was).unwrap();
        std::fs::remove_dir(&link).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!seen);
    }
}
