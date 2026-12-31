//! Installing Asprena, the parts that do not need Windows: where the running
//! copy stands (installed, a portable or downloaded copy), what a downloaded copy does when an installed one is there, which
//! files make up an install, and the numbers of the registry entries.
//!
//! The Windows side is `asprena-app/src/install.rs`.

use std::path::Path;

/// Folder under Program Files the app is installed into. The admin mode's
/// approved plugins live in it too (`approved-plugins`, approval.rs).
pub const INSTALL_DIR_NAME: &str = "Asprena";
/// The entry in "Apps" (Settings) / "Programs and Features", under
/// `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`.
pub const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Asprena";
/// The Start menu shortcut, in the Start menu for all users.
pub const SHORTCUT_NAME: &str = "Asprena.lnk";
/// The marker of a portable copy (its settings beside the exe; see `AppPaths`).
pub const PORTABLE_MARKER: &str = "asprena.portable";

/// What an install copies from the folder of the downloaded exe: these
/// entries at the top of it, and nothing else (no settings, logs or files
/// another program put there). `approved-plugins` in the install folder is
/// never touched by an install.
///
/// `plugins` is not copied: a plugin beside an exe in Program Files runs in
/// admin mode without being approved, so whatever was put into the
/// downloaded folder's `plugins` would get admin rights unasked. Those go
/// into `%APPDATA%\Asprena\plugins` and are approved there. The ones that come with
/// Asprena ([`SHIPPED_PLUGINS`]) are as much a part of it as the exe.
pub const PACKAGE_ENTRIES: &[&str] = &[
    "asprena.exe",
    "assets",
    "runtime",
    "docs",
    "uac",
    "licenses",
    SHIPPED_PLUGINS_DIR,
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    "LICENSE",
    "LICENSE-EXCEPTIONS.md",
    "LICENSE-MIT",
    "VERSION.txt",
];
/// The folder beside the exe with the plugins that come with Asprena. They are replaced with it by
/// every update, so they always fit it.
pub const SHIPPED_PLUGINS_DIR: &str = "shipped-plugins";
/// Their ids, and what the install screen calls them (i18n key). Each is off until it is turned on
/// (`PluginsConfig::off`): one that a later version brings does not start unasked.
pub const SHIPPED_PLUGINS: &[(&str, &str)] = &[("asprena.vrchat", "install.plugin_vrchat"), ("asprena.udp", "install.plugin_udp")];
/// The entries an install must have to be a working Asprena.
pub const REQUIRED_ENTRIES: &[&str] = &["asprena.exe", "assets"];
/// What an update and an uninstall leave in the install folder.
pub const KEEP_ENTRIES: &[&str] = &["approved-plugins"];

/// Where the running copy stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Runs from `<Program Files>\Asprena`.
    Installed,
    /// `asprena.portable` beside the exe: keeps its settings there and is
    /// not asked to be installed. Admin mode needs an install.
    Portable,
    /// Anything else (a downloaded zip, unpacked somewhere): runs in normal
    /// mode and offers to be installed.
    Downloaded,
}

impl Kind {
    /// Admin mode may start this copy elevated: only a copy whose files only
    /// administrators can change.
    pub fn admin_allowed(self) -> bool {
        self == Kind::Installed
    }

    /// Whether to show "Asprena is not installed" with an install button.
    pub fn offers_install(self) -> bool {
        self == Kind::Downloaded
    }
}

/// Where the copy in `exe_dir` stands. `install_dir` is
/// `<Program Files>\Asprena` (the real one, from the system).
pub fn kind(exe_dir: &Path, install_dir: Option<&Path>) -> Kind {
    if install_dir.is_some_and(|d| same_dir(exe_dir, d)) {
        return Kind::Installed;
    }
    if exe_dir.join(PORTABLE_MARKER).exists() {
        return Kind::Portable;
    }
    Kind::Downloaded
}

/// Whether two folders are the same, as Windows compares paths (case and a
/// trailing separator do not matter).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    lexical(a) == lexical(b)
}

/// `p` as Windows compares folder names: `/` as `\`, no case, no trailing
/// separator, `.` and `..` worked out (`...\assets\..` is the folder above
/// `assets`). By the text only: links are not looked at.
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

/// Why the elevated installer stopped: its exit code, read by the copy that
/// asked UAC (the installer has no console to show its message on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    /// Not elevated, or this already is the installed copy.
    NotAllowed = 2,
    /// Missing or bad arguments.
    Arguments = 3,
    /// The files changed between the check and the copy.
    Changed = 4,
    /// The files beside the exe could not be read (missing, a link, too big).
    Source = 5,
    /// Program Files could not be written (or the old files moved aside).
    Write = 6,
    /// The "Apps" entry could not be written.
    Register = 7,
    /// Installed, but admin mode could not be set up.
    AdminMode = 8,
}

impl Fail {
    pub const ALL: [Fail; 7] =
        [Fail::NotAllowed, Fail::Arguments, Fail::Changed, Fail::Source, Fail::Write, Fail::Register, Fail::AdminMode];

    pub fn code(self) -> u32 {
        self as u32
    }

    pub fn from_code(code: u32) -> Option<Fail> {
        Self::ALL.into_iter().find(|f| f.code() == code)
    }

    /// The message (i18n key) for the user.
    pub fn key(self) -> &'static str {
        match self {
            Fail::NotAllowed => "install.fail_not_allowed",
            Fail::Arguments => "install.fail_arguments",
            Fail::Changed => "install.fail_changed",
            Fail::Source => "install.fail_source",
            Fail::Write => "install.fail_write",
            Fail::Register => "install.fail_register",
            Fail::AdminMode => "install.fail_admin_mode",
        }
    }
}

/// What a downloaded or portable copy does when it starts and an install is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// Run as it is.
    Run,
    /// Start the installed copy instead and exit.
    HandOff,
    /// Only ask whether to update the installed copy (this one is newer), then as `HandOff`.
    Update,
}

/// `own` is this copy's version, `installed` the installed one's (None when
/// nothing is installed).
pub fn on_start(kind: Kind, own: &str, installed: Option<&str>) -> Start {
    let Some(installed) = installed else { return Start::Run };
    match kind {
        // A portable copy keeps its own settings: it does not hand over.
        Kind::Installed | Kind::Portable => Start::Run,
        Kind::Downloaded if newer(own, installed) => Start::Update,
        Kind::Downloaded => Start::HandOff,
    }
}

/// `a` is a later version than `b` ("1.2.10" > "1.2.9"). A pre-release comes
/// before its version ("0.2.0-beta.2" < "0.2.0-beta.10" < "0.2.0"). False when
/// either is not numbers and dots before the `-`.
pub fn newer(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// One part of a pre-release: numbers come before words.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Pre {
    Number(u64),
    Word(String),
}

/// The numbers, whether it is a finished version, and the pre-release parts.
fn parse(v: &str) -> Option<(Vec<u64>, bool, Vec<Pre>)> {
    let v = v.trim().split('+').next()?;
    let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
    let mut parts: Vec<u64> = core.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    let pre: Vec<Pre> = pre.map_or_else(Vec::new, |p| p.split('.').map(|p| p.parse().map_or_else(|_| Pre::Word(p.into()), Pre::Number)).collect());
    Some((parts, pre.is_empty(), pre))
}

/// Whether a top-level entry of the downloaded folder is copied by an install.
pub fn in_package(name: &str) -> bool {
    PACKAGE_ENTRIES.iter().any(|e| e.eq_ignore_ascii_case(name))
}

/// The `UninstallString` and `DisplayIcon` of the entry in "Apps".
pub fn uninstall_command(exe: &Path) -> String {
    format!("\"{}\" {}", exe.display(), UNINSTALL_ARG)
}

/// `asprena.exe --install <sha256> [--admin]`: the elevated installer
/// (run through UAC by the downloaded copy, which is its own source).
pub const INSTALL_ARG: &str = "--install";
/// With [`INSTALL_ARG`]: turn admin mode on in the install (register its task).
pub const ADMIN_ARG: &str = "--admin";
/// `asprena.exe --uninstall`: from "Apps"; asks, then UAC.
pub const UNINSTALL_ARG: &str = "--uninstall";
/// The elevated part of the uninstall.
pub const UNINSTALL_ELEVATED_ARG: &str = "--uninstall-elevated";
/// Given to the installed copy started right after an install or by a
/// downloaded copy: wait for the copy that started it to exit.
pub const HANDED_ARG: &str = "--handed-over";

/// The size the "Apps" list shows, in KB, from the installed files' bytes.
pub fn estimated_size_kb(bytes: u64) -> u32 {
    bytes.div_ceil(1024).min(u32::MAX as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("asprena-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn versions() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.2.10", "1.2.9"));
        assert!(newer("2", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("1.0", "1.0.0"));
        assert!(!newer("1.0.0", "1.0.1"));
        assert!(!newer("1.0.0-beta", "1.0.0"));
        assert!(newer("1.0.0", "1.0.0-beta.1"));
        assert!(newer("1.0.0-beta.10", "1.0.0-beta.2"));
        assert!(newer("1.0.0-beta.1", "0.9.9"));
        assert!(!newer("x", "1.0.0"));
        assert!(!newer("1.0.0", ""));
    }

    #[test]
    fn what_a_copy_does_at_start() {
        use Kind::*;
        assert_eq!(on_start(Downloaded, "1.0.0", None), Start::Run);
        assert_eq!(on_start(Downloaded, "1.0.0", Some("1.0.0")), Start::HandOff);
        assert_eq!(on_start(Downloaded, "1.0.0", Some("1.1.0")), Start::HandOff);
        assert_eq!(on_start(Downloaded, "1.1.0", Some("1.0.0")), Start::Update);
        for k in [Installed, Portable] {
            assert_eq!(on_start(k, "2.0.0", Some("1.0.0")), Start::Run);
            assert_eq!(on_start(k, "1.0.0", Some("2.0.0")), Start::Run);
        }
    }

    #[test]
    fn where_a_copy_stands() {
        let root = temp("kind");
        let pf = root.join("Program Files").join("Asprena");
        std::fs::create_dir_all(&pf).unwrap();
        assert_eq!(kind(&pf, Some(&pf)), Kind::Installed);
        // Case and a trailing separator do not matter.
        let upper = PathBuf::from(format!("{}\\", pf.to_string_lossy().to_uppercase()));
        assert!(same_dir(&upper, &pf));

        let dl = root.join("Downloads").join("Asprena");
        std::fs::create_dir_all(&dl).unwrap();
        assert_eq!(kind(&dl, Some(&pf)), Kind::Downloaded);
        assert_eq!(kind(&dl, None), Kind::Downloaded);
        std::fs::write(dl.join(PORTABLE_MARKER), "").unwrap();
        assert_eq!(kind(&dl, Some(&pf)), Kind::Portable);

        assert!(Kind::Installed.admin_allowed());
        assert!(!Kind::Downloaded.admin_allowed() && !Kind::Portable.admin_allowed());
        assert!(Kind::Downloaded.offers_install());
        assert!(!Kind::Portable.offers_install() && !Kind::Installed.offers_install());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn package_entries() {
        assert!(in_package("asprena.exe") && in_package("ASSETS") && in_package("runtime") && in_package("shipped-plugins"));
        for not in ["plugins", "config", "data", "logs", "asprena.portable", "approved-plugins", "evil.dll", ".staging-1"] {
            assert!(!in_package(not), "{not}");
        }
        for e in REQUIRED_ENTRIES {
            assert!(in_package(e));
        }
        assert!(KEEP_ENTRIES.iter().all(|e| !in_package(e)));
    }

    #[test]
    fn folder_names_compare_as_windows_does() {
        let p = |s: &str| PathBuf::from(s);
        assert!(same_dir(&p(r"C:\Program Files\Asprena\assets\.."), &p(r"c:\program files\asprena")));
        assert!(same_dir(&p(r"C:/Program Files/Asprena/"), &p(r"C:\Program Files\Asprena")));
        assert!(same_dir(&p(r"C:\a\.\b\c\..\..\b"), &p(r"C:\a\b")));
        assert!(!same_dir(&p(r"C:\a\b"), &p(r"C:\a\c")));
        // Nothing above the drive.
        assert!(same_dir(&p(r"C:\..\a"), &p(r"C:\..\a")));
        assert!(!same_dir(&p(r"C:\..\a"), &p(r"C:\a")));
        assert!(!same_dir(&p(r"\\server\share\a"), &p(r"\server\share\a")));
    }

    #[test]
    fn failure_codes() {
        for f in Fail::ALL {
            assert_eq!(Fail::from_code(f.code()), Some(f));
            assert!(f.code() > 1, "0 is success and 1 an error without a code");
        }
        assert_eq!(Fail::from_code(0), None);
        assert_eq!(Fail::from_code(1), None);
    }

    #[test]
    fn sizes_and_command() {
        assert_eq!(estimated_size_kb(0), 0);
        assert_eq!(estimated_size_kb(1), 1);
        assert_eq!(estimated_size_kb(2048), 2);
        let exe = PathBuf::from(r"C:\Program Files\Asprena\asprena.exe");
        assert_eq!(uninstall_command(&exe), format!("\"{}\" --uninstall", exe.display()));
    }
}
