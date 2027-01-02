//! Updating from GitHub.
//!
//! - [`look`], on a thread of the running Asprena, finds a newer version of the
//!   channel, checks the signature of its `asprena-update.txt` and downloads the
//!   zip it names into the update folder. The zip is never held in memory: it
//!   goes to the file a piece at a time, hashed on the way, and the thread runs
//!   at background priority (CPU and disk), so a heavy game keeps its share.
//! - [`start`] runs this same exe with `--update <folder>`, elevated for an
//!   installed copy. It never runs anything from the update folder.
//! - [`run`], that process, copies the zip into the program's own folder,
//!   checks both files again there, unpacks the zip, tries the new version
//!   there on its own, and only then swaps the files (as an install does). If
//!   the new one does not come up, the old files and settings go back.

use std::io::{BufReader, Read, Seek, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use asprena_core::config::{AppPaths, GeneralConfig};
use asprena_core::install::{in_package, newer, Kind, HANDED_ARG, REQUIRED_ENTRIES};
use asprena_core::update::{is_version, newest_in_feed, parse_info, split_signed, unhex, Channel, Info, Mode, INFO_NAME, RELEASE_ZIP};

use crate::install;

/// `asprena.exe --update <folder> [--start [--window]]`: put in the update in `folder`
/// (`--start`: and start it, going back if it does not come up).
pub const UPDATE_ARG: &str = "--update";
const START_ARG: &str = "--start";
/// With `--start`: the new one opens its window, as it was open when the update was chosen.
const WINDOW_ARG: &str = "--window";
/// Left in the update folder when an update failed: the version, then why.
const FAILED_NAME: &str = "failed.txt";
const ZIP_NAME: &str = "update.zip";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// The public halves of the owner's two keys (tools/update-key.ps1 -New):
/// the everyday one and the spare. With none, updating is off.
const KEYS: &[&str] = &[
    "c4806dc0940bfca5ab1848f34abfbf7512769d84d8bc2a396f29ce5204d3b8ecebccaec62ffcd11d699866ae99832259a5d633628a50278f44b4f9094859825e",
    "7cfdb2c381a19c96a3cc1414f89b5996ecabc8632f3961dedf2f45830a1d5022b311ab93399790e7e167aff6be6e81830737d77f6fc2cd01baeb74e057f65a8b",
];
/// Builds that test updating bring their own key and server. Fixed when built,
/// so nothing on the PC can change where a release build looks.
const TEST_KEY: Option<&str> = option_env!("ASPRENA_TEST_UPDATE_KEY");
const RELEASES: &str = match option_env!("ASPRENA_TEST_UPDATE_URL") {
    Some(url) => url,
    None => "https://github.com/orthosom-nia/Asprena/releases",
};

fn keys() -> impl Iterator<Item = &'static str> {
    KEYS.iter().copied().chain(TEST_KEY)
}

/// Built to test updating: never to be released (`--version` says so, tools/package.ps1 refuses it).
pub const TEST_BUILD: bool = TEST_KEY.is_some() || option_env!("ASPRENA_TEST_UPDATE_URL").is_some();

/// Whether this copy can update itself (a copy run by a test only with a test key).
pub fn enabled() -> bool {
    keys().next().is_some() && (!crate::app::isolated() || TEST_KEY.is_some())
}

/// The signed text, once one of the keys has signed it.
fn verify(text: &str, keys: impl Iterator<Item = &'static str>) -> Result<Info> {
    let (signed, signature) = split_signed(text).ok_or_else(|| anyhow!("the update has no signature"))?;
    let hash: [u8; 32] = unhex(&crate::approval::sha256_hex(signed.as_bytes())?).ok_or_else(|| anyhow!("no hash"))?;
    if !keys.filter_map(unhex).any(|key| signed_by(&key, &hash, &signature)) {
        bail!("the update's signature is not Asprena's");
    }
    read_info(signed)
}

/// ECDSA P-256 through Windows' own provider (`key`: X and Y).
fn signed_by(key: &[u8; 64], hash: &[u8; 32], signature: &[u8; 64]) -> bool {
    use windows::Win32::Security::Cryptography::*;
    let mut blob = Vec::with_capacity(72);
    blob.extend(BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend(32u32.to_le_bytes());
    blob.extend(key);
    unsafe {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        if BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut handle, &blob, 0).is_err() {
            return false;
        }
        let ok = BCryptVerifySignature(handle, None, hash, signature, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        ok
    }
}

/// Where updates are kept until they are put in.
pub fn folder(paths: &AppPaths) -> PathBuf {
    paths.data_dir.join("updates")
}

fn read_info(signed: &str) -> Result<Info> {
    parse_info(signed).ok_or_else(|| anyhow!("the update's description could not be read"))
}

/// The newest version of the channel, if newer than `own`. No file of a release is fetched for it:
/// GitHub counts those downloads.
fn newest_version(channel: Channel, own: &str) -> Result<Option<String>> {
    if channel == Channel::Beta {
        let feed = get(&format!("{RELEASES}.atom"), 4 << 20)?.unwrap_or_default();
        return Ok(newest_in_feed(&String::from_utf8_lossy(&feed), own));
    }
    let Some(page) = request(&format!("{RELEASES}/latest"), true)? else { return Ok(None) };
    let address = page.address()?;
    Ok(address.rsplit_once("/tag/v").map(|(_, v)| v).filter(|v| is_version(v) && channel.takes(v) && newer(v, own)).map(str::to_string))
}

/// Finds a version newer than this one and (with `download`) downloads it, in place of one
/// downloaded before. None: this is the newest. Without `download` the version is only words for
/// the screen: no signature was checked.
pub fn look(channel: Channel, folder: &Path, download: bool) -> Result<Option<String>> {
    let _quiet = Background::begin();
    tidy();
    let Some(version) = newest_version(channel, env!("CARGO_PKG_VERSION"))? else { return Ok(None) };
    if download && enabled() {
        get_update(&version, folder)?;
    }
    Ok(Some(version))
}

/// Downloads `version` into `folder`, unless it is there already: its signed text, and the zip that names.
fn get_update(version: &str, folder: &Path) -> Result<()> {
    let zip = folder.join(ZIP_NAME);
    let have = |info: &Info| std::fs::File::open(&zip).is_ok_and(|have| copy_signed(&have, std::io::sink(), info).is_ok());
    if kept_info(folder).is_some_and(|info| info.version == version && have(&info)) {
        return Ok(());
    }
    let text = get(&format!("{RELEASES}/download/v{version}/{INFO_NAME}"), 4096)?.ok_or_else(|| anyhow!("the release has no {INFO_NAME}"))?;
    let info = verify(std::str::from_utf8(&text)?, keys())?;
    if info.version != version {
        bail!("the text of {version} is that of {}", info.version);
    }
    let elevated = crate::elevation::is_elevated();
    asprena_core::safefs::create_dir_all_guarded(folder, elevated)?;
    // Downloads that a closing Asprena cut short.
    for name in install::entries(folder)?.iter().filter(|n| n.starts_with(&format!("{ZIP_NAME}.tmp-"))) {
        let _ = std::fs::remove_file(folder.join(name));
    }
    if !have(&info) {
        // The file is replaced only once all of the new one is there and is the signed one.
        asprena_core::safefs::write_replace_guarded_with(&zip, elevated, |file| {
            fetch_zip(&info, file).map_err(|e| std::io::Error::other(format!("{e:#}")))
        })?;
    }
    asprena_core::safefs::write_replace_guarded(&folder.join(INFO_NAME), &text, elevated)?;
    Ok(())
}

/// Whether an update goes in with nobody asked: chosen, and Windows would not ask either (`admin`).
pub fn by_itself(general: &GeneralConfig, admin: bool) -> bool {
    general.auto_update == Mode::Auto && admin && install::current_kind() == Kind::Installed
}

/// The channel to look in.
pub fn channel(general: &GeneralConfig) -> Channel {
    Channel::or_of(general.update_channel, env!("CARGO_PKG_VERSION"))
}

/// What the signed text in `folder` says.
fn kept_info(folder: &Path) -> Option<Info> {
    let text = String::from_utf8(read_limited(&folder.join(INFO_NAME), 4096).ok()?).ok()?;
    verify(&text, keys()).ok()
}

/// The version downloaded before, still newer than this one.
pub fn downloaded(folder: &Path) -> Option<String> {
    let version = kept_info(folder)?.version;
    newer(&version, env!("CARGO_PKG_VERSION")).then_some(version)
}

/// Whether Windows is to start [`at_sign_in`].
pub fn wanted_at_sign_in(general: &GeneralConfig) -> bool {
    enabled() && general.check_at_sign_in && general.auto_update != Mode::Off
}

/// Started by Windows at sign-in: looks once for an update, once the PC is online. What is chosen
/// is done with it: a notification, or a copy started for it ([`asprena_core::startup::UPDATE_MARK`]),
/// which puts it in or shows it. This process ends.
pub fn at_sign_in(paths: &AppPaths, general: &GeneralConfig) -> Result<()> {
    // An Asprena that runs already looks by itself.
    if !wanted_at_sign_in(general) || !online_within(Duration::from_secs(300))? || crate::platform::instance_answers(&own_dir()?) {
        return Ok(());
    }
    crate::logging::init(paths, general.log_level, general.write_logs);
    let folder = folder(paths);
    let Some(version) = look(channel(general), &folder, general.auto_update.downloads())? else { return Ok(()) };
    log::info!("update: {} is out (at sign-in)", version);
    if !general.auto_update.downloads() {
        return tell(general, &version);
    }
    std::fs::write(paths.config_dir.join(asprena_core::startup::UPDATE_MARK), b"")?;
    if by_itself(general, general.run_as_admin) && failed(&folder).is_none_or(|(v, _)| v != version) {
        return crate::elevation::start_task();
    }
    Command::new(std::env::current_exe()?).spawn()?;
    Ok(())
}

/// Runs [`after_vr`] in a process of its own, so that this one does not hold up SteamVR closing.
pub fn start_after_vr() -> Result<()> {
    Command::new(std::env::current_exe()?).arg(asprena_core::startup::AFTER_VR_ARG).creation_flags(CREATE_NO_WINDOW).spawn()?;
    Ok(())
}

/// Asprena ends with SteamVR, and downloads nothing while it runs: once SteamVR has ended, downloads
/// what was found and puts it in, or starts a copy that shows it. This process ends.
pub fn after_vr(paths: &AppPaths, general: &GeneralConfig) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(60);
    while asprena_core::startup::STEAMVR_PROCESSES.iter().any(|p| crate::platform::process_running(p)) {
        // Only Asprena was closed, or SteamVR was started again.
        if Instant::now() > until {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    crate::logging::init(paths, general.log_level, general.write_logs);
    let folder = folder(paths);
    let Some(version) = look(channel(general), &folder, true)? else { return Ok(()) };
    log::info!("update: {} downloaded (after SteamVR)", version);
    // Started again meanwhile: that one finds it, and it goes in after the next time.
    if crate::platform::instance_answers(&own_dir()?) || crate::platform::session_ending() {
        return Ok(());
    }
    if by_itself(general, crate::elevation::is_elevated()) {
        // One that failed before is not tried again by itself.
        if failed(&folder).is_none_or(|(v, _)| v != version) {
            start(&folder, false, false)?;
        }
        return Ok(());
    }
    std::fs::write(paths.config_dir.join(asprena_core::startup::UPDATE_MARK), b"")?;
    Command::new(std::env::current_exe()?).spawn()?;
    Ok(())
}

/// A Windows notification that `version` is out.
pub fn tell(general: &GeneralConfig, version: &str) -> Result<()> {
    let t = |key| asprena_core::i18n::tr(general.language, key);
    crate::platform::notify("Asprena", &t("update.out").replace("{}", version), &format!("{RELEASES}/tag/v{version}"))
}

fn online_within(limit: Duration) -> Result<bool> {
    use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
    let until = Instant::now() + limit;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let network: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        while !network.IsConnectedToInternet()?.as_bool() {
            if Instant::now() > until {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    Ok(true)
}

/// Removes the files of the version before, which the updater could not delete
/// while it ran from them. While it still runs (and may put them back), its exe
/// cannot be deleted, and the folder is left alone.
fn tidy() {
    let Ok(dir) = own_dir() else { return };
    for name in install::entries(&dir).unwrap_or_default().iter().filter(|n| n.starts_with(".old-")) {
        let old = dir.join(name);
        let exe = old.join("asprena.exe");
        if !exe.exists() || std::fs::remove_file(&exe).is_ok() {
            install::delete_now_or_later(&old);
        }
    }
}

/// Until dropped, this thread takes only the CPU, disk and memory that a game leaves.
struct Background;

impl Background {
    fn begin() -> Self {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        Self
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END};
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
    }
}

/// Hashes what is written through it to `to`, so that a zip is never held in memory.
struct Hashed<W> {
    to: W,
    size: u64,
    sha: crate::approval::Sha256,
}

impl<W: Write> Hashed<W> {
    fn new(to: W) -> Result<Self> {
        Ok(Self { to, size: 0, sha: crate::approval::Sha256::new()? })
    }

    /// Whether it was the signed file.
    fn check(self, info: &Info) -> Result<()> {
        if self.size != info.size || !self.sha.finish()?.eq_ignore_ascii_case(&info.sha256) {
            bail!("the downloaded file is not the signed one");
        }
        Ok(())
    }
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
        self.to.write_all(piece)?;
        self.sha.update(piece).map_err(std::io::Error::other)?;
        self.size += piece.len() as u64;
        Ok(piece.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

/// Copies the zip `from`, from its start; an error if it is not the signed one.
fn copy_signed(mut from: &std::fs::File, to: impl Write, info: &Info) -> Result<()> {
    from.rewind()?;
    let mut to = Hashed::new(to)?;
    std::io::copy(&mut BufReader::with_capacity(PIECE, from.take(info.size + 1)), &mut to).context("copying the update (is the disk full?)")?;
    to.check(info)
}

fn fetch_zip(info: &Info, to: impl Write) -> Result<()> {
    let mut to = Hashed::new(to)?;
    if !fetch(&format!("{RELEASES}/download/v{}/{RELEASE_ZIP}", info.version), info.size, &mut to)? {
        bail!("the release has no {RELEASE_ZIP}");
    }
    to.check(info)
}

/// How much is read or written at a time.
const PIECE: usize = 64 << 10;

/// GET `url`, at most `limit` bytes, into memory (small files). None: 404.
fn get(url: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    Ok(fetch(url, limit, &mut out)?.then_some(out))
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
        }
    }
}

/// An answer (200) whose body was not read yet. Dropped in this order.
struct Answer {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Answer {
    /// The address that answered, after the redirects.
    fn address(&self) -> Result<String> {
        use windows::Win32::Networking::WinHttp::{WinHttpQueryOption, WINHTTP_OPTION_URL};
        let mut url = [0u16; 2048];
        let mut bytes = std::mem::size_of_val(&url) as u32;
        unsafe { WinHttpQueryOption(self.request.0, WINHTTP_OPTION_URL, Some(url.as_mut_ptr().cast()), &mut bytes)? };
        Ok(String::from_utf16_lossy(&url[..bytes as usize / 2]).trim_end_matches('\0').to_string())
    }
}

/// Asks for `url` (`head`: without its body). None: 404. Redirects from https stay on https.
fn request(url: &str, head: bool) -> Result<Option<Answer>> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;
    let opened = |h: *mut std::ffi::c_void| if h.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Handle(h)) };
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(rest) => (true, rest),
        None => (false, url.strip_prefix("http://").ok_or_else(|| anyhow!("bad address"))?),
    };
    let (host, path) = rest.split_once('/').ok_or_else(|| anyhow!("bad address"))?;
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse()?),
        None => (host, if secure { 443 } else { 80 }),
    };
    unsafe {
        let session = opened(WinHttpOpen(w!("Asprena"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 30_000)?;
        let connection = opened(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let path = HSTRING::from(format!("/{path}"));
        let request = opened(WinHttpOpenRequest(connection.0, if head { w!("HEAD") } else { w!("GET") }, &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut len) = (0u32, 4u32);
        let query = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, query, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut len, std::ptr::null_mut())?;
        match status {
            200 => Ok(Some(Answer { request, _connection: connection, _session: session })),
            404 => Ok(None),
            _ => bail!("the server answered {status}"),
        }
    }
}

/// GET `url`, at most `limit` bytes, written to `to` a piece at a time. False: 404.
fn fetch(url: &str, limit: u64, to: &mut dyn Write) -> Result<bool> {
    use windows::Win32::Networking::WinHttp::WinHttpReadData;
    let Some(answer) = request(url, false)? else { return Ok(false) };
    unsafe {
        let mut buf = vec![0u8; PIECE];
        let mut size = 0u64;
        loop {
            let mut got = 0u32;
            WinHttpReadData(answer.request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got)?;
            if got == 0 {
                return Ok(true);
            }
            size += got as u64;
            if size > limit {
                bail!("the answer is larger than expected");
            }
            to.write_all(&buf[..got as usize])?;
        }
    }
}

/// The folder of this exe.
fn own_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().ok_or_else(|| anyhow!("no folder"))?.to_path_buf())
}

/// Whether putting an update in needs a UAC prompt: this copy cannot write its own folder.
pub fn needs_uac() -> bool {
    if crate::elevation::is_elevated() {
        return false;
    }
    let Ok(dir) = own_dir() else { return true };
    let probe = dir.join(format!(".staging-{}", std::process::id()));
    let ok = std::fs::create_dir(&probe).is_ok();
    let _ = std::fs::remove_dir(&probe);
    !ok
}

/// Starts the process that puts in the update in `folder`. With `restart` it
/// closes this Asprena and starts the new one (with its window if `window`); without, this one is ending.
/// Returns once it runs; the handle ends with it (an error: it was refused).
pub fn start(folder: &Path, restart: bool, window: bool) -> Result<std::thread::JoinHandle<Result<u32>>> {
    let restart_arg = if restart { START_ARG } else { "" };
    let window_arg = if window { WINDOW_ARG } else { "" };
    let args = format!("{UPDATE_ARG} \"{}\" {restart_arg} {window_arg}", folder.display());
    if needs_uac() {
        if restart {
            return Ok(std::thread::spawn(move || crate::elevation::run_elevated_and_wait(&args)));
        }
        crate::elevation::run_elevated(&args)?;
        return Ok(std::thread::spawn(|| Ok(0)));
    }
    let mut child = Command::new(std::env::current_exe()?).raw_arg(args).creation_flags(CREATE_NO_WINDOW).spawn()?;
    Ok(std::thread::spawn(move || Ok(child.wait()?.code().unwrap_or(1) as u32)))
}

/// The version that failed to go in last, and why.
pub fn failed(folder: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(folder.join(FAILED_NAME)).ok()?;
    text.split_once('\n').map(|(v, why)| (v.to_string(), why.trim().to_string()))
}

/// `--update`: puts in the update in `folder`. The exit code: 0 when it is in.
pub fn run(args: &[String]) -> u32 {
    let Some(folder) = args.first().map(PathBuf::from) else { return 2 };
    let restart = args.iter().any(|a| a == START_ARG);
    let window = args.iter().any(|a| a == WINDOW_ARG);
    // Files are deleted and written there: with admin rights not through a link another program made.
    if crate::elevation::is_elevated() && asprena_core::safefs::has_link(&folder) {
        eprintln!("update: {} is reached through a link", folder.display());
        return 1;
    }
    let failed = folder.join(FAILED_NAME);
    let _ = std::fs::remove_file(&failed);
    let mut version = String::new();
    match put_in(&folder, restart, window, &mut version) {
        Ok(()) => {
            for name in [ZIP_NAME, INFO_NAME] {
                let _ = std::fs::remove_file(folder.join(name));
            }
            0
        }
        Err(e) => {
            eprintln!("update: {e:#}");
            let _ = asprena_core::safefs::write_replace_guarded(&failed, format!("{version}\n{e:#}").as_bytes(), crate::elevation::is_elevated());
            1
        }
    }
}

fn put_in(folder: &Path, restart: bool, window: bool, version: &mut String) -> Result<()> {
    let dest = own_dir()?;
    let kind = install::current_kind();
    let info = verify(&read_limited(&folder.join(INFO_NAME), 4096).map(String::from_utf8)??, keys())?;
    *version = info.version.clone();
    if !newer(&info.version, env!("CARGO_PKG_VERSION")) {
        bail!("{} is not newer than this version", info.version);
    }
    install::plain_dir(&dest)?;
    for name in install::entries(&dest)?.iter().filter(|n| n.starts_with(".staging-")) {
        install::delete_now_or_later(&dest.join(name));
    }
    let pid = std::process::id();
    let stage = dest.join(format!(".staging-{pid}"));
    // The zip is copied into the program's own folder and checked there, so a
    // change to the one in the user's folder after the check cannot get in.
    let result = stage_zip(&folder.join(ZIP_NAME), &stage, &info)
        .and_then(|()| unpack(&stage))
        .and_then(|()| try_out(&stage))
        .and_then(|()| swap_in(&dest, &stage, kind, &info, restart, window));
    install::delete_now_or_later(&stage);
    result
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?.take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        bail!("{} is too large", path.display());
    }
    Ok(out)
}

/// Copies the zip into `stage` (made new) and checks the copy. Checked before too, and through the
/// same handle: a link in the user's folder may lead to a file only administrators may read, and
/// everyone can read `stage`.
fn stage_zip(zip: &Path, stage: &Path, info: &Info) -> Result<()> {
    let _quiet = Background::begin();
    let from = std::fs::File::open(zip).with_context(|| format!("reading {}", zip.display()))?;
    copy_signed(&from, std::io::sink(), info)?;
    std::fs::create_dir(stage).with_context(|| format!("making {}", stage.display()))?;
    copy_signed(&from, std::fs::File::create_new(stage.join(ZIP_NAME)).context("writing the update")?, info)
}

/// Unpacks the zip in `stage` with Windows' own tar, at a lower priority.
fn unpack(stage: &Path) -> Result<()> {
    let tar = install::known_folder(&windows::Win32::UI::Shell::FOLDERID_System)?.join("tar.exe");
    let out = Command::new(tar)
        .args(["-xf", ZIP_NAME, "--strip-components", "1"])
        .current_dir(stage)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .output()
        .context("unpacking")?;
    if !out.status.success() {
        bail!("unpacking failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    only_package(stage)?;
    match REQUIRED_ENTRIES.iter().find(|n| !stage.join(n).exists()) {
        Some(n) => bail!("the update has no {n}"),
        None => Ok(()),
    }
}

/// Removes what is not part of an install (the zip, what the trial run wrote).
fn only_package(stage: &Path) -> Result<()> {
    for name in install::entries(stage)?.iter().filter(|n| !in_package(n)) {
        let path = stage.join(name);
        if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }.with_context(|| format!("removing {name}"))?;
    }
    Ok(())
}

/// Runs the new version by itself, with settings of its own, before anything is changed.
fn try_out(stage: &Path) -> Result<()> {
    std::fs::write(stage.join(asprena_core::install::PORTABLE_MARKER), b"")?;
    let mut child = Command::new(stage.join("asprena.exe"))
        .args(["--smoke-test", "--no-vr", asprena_core::startup::NO_WINDOW_ARG])
        .env("ASPRENA_ISOLATED", "1")
        .current_dir(stage)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("the new version does not start")?;
    let until = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("the new version hangs when it starts");
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    if !status.success() {
        bail!("the new version fails when it starts ({status})");
    }
    only_package(stage)
}

fn swap_in(dest: &Path, stage: &Path, kind: Kind, info: &Info, restart: bool, window: bool) -> Result<()> {
    let installed = kind == Kind::Installed;
    // One started since then comes back too.
    let restart = restart || crate::platform::instance_answers(dest);
    crate::platform::quit_instances_in(dest);
    let config = AppPaths::resolve().config_file();
    // Not through a link: what an administrator may read would be written back where the user can.
    let linked = crate::elevation::is_elevated() && asprena_core::safefs::has_link(&config);
    let settings = if linked { None } else { std::fs::read(&config).ok() };
    let old = dest.join(format!(".old-{}", std::process::id()));
    let after = |version: &str| {
        if installed {
            if let Err(e) = install::set_version(version) {
                eprintln!("the Apps entry: {e:#}");
            }
        }
        if crate::elevation::is_elevated() && crate::uac_setup::present() {
            if let Err(e) = crate::uac_setup::install(dest) {
                eprintln!("UAC helper: {e:#}");
            }
        }
    };
    let result = install::swap(dest, stage, &old, !installed).and_then(|moved| {
        after(&info.version);
        if !restart || comes_up(dest, window) {
            return Ok(());
        }
        crate::platform::end_instances_in(dest);
        moved.undo(dest, stage, &old);
        after(env!("CARGO_PKG_VERSION"));
        // The new version may have changed them in a way this one cannot read.
        if let Some(settings) = &settings {
            let _ = asprena_core::safefs::write_replace_guarded(&config, settings, crate::elevation::is_elevated());
        }
        bail!("the new version did not come up; the old one is back")
    });
    if result.is_err() && restart {
        launch(dest, window);
    }
    for name in install::entries(dest).unwrap_or_default().iter().filter(|n| n.starts_with(".old-")) {
        install::delete_now_or_later(&dest.join(name));
    }
    result
}

/// Starts the copy in `dest` as the user.
fn launch(dest: &Path, window: bool) {
    let exe = dest.join("asprena.exe");
    let args = format!("{HANDED_ARG} {}", if window { "" } else { asprena_core::startup::NO_WINDOW_ARG });
    if crate::elevation::is_elevated() {
        if let Err(e) = crate::shellexec::via_explorer(&exe.to_string_lossy(), Some(&args), "open") {
            eprintln!("starting Asprena: {e:#}");
        }
    } else {
        crate::shellexec::open(&exe.to_string_lossy(), Some(&args));
    }
}

/// Starts the new version: true once it has answered for five seconds on end.
fn comes_up(dest: &Path, window: bool) -> bool {
    launch(dest, window);
    let until = Instant::now() + Duration::from_secs(40);
    let mut since = None;
    while Instant::now() < until {
        if !crate::platform::instance_answers(dest) {
            since = None;
        } else if since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made by tools/update-key.ps1 with a throwaway key.
    const KEY: &str = "f2606c72c57f660d4a1e9a08ce71484e2accd6749bdebdc988d9dc20e84f9b482ed41b9b34ce500787474a612b90998490e22649147dbf9a7b698cd170c623a7";
    const TEXT: &str = "asprena-update 1\nversion 9.0.0\nsize 3\nsha256 4a70fe9aa6436e02c2dea340fbd1e352e4ef2d8ce6ca52ad25d4b95471fc8bf2\nsignature 74e24663feeebbfe54afb13906402af473383aacefc279930895ef63b6e2e2331a8a47d0f6a8d2642909317d87d17af18f9dcc42b406e7d649d401a4a8125d5d\n";

    #[test]
    fn only_what_the_key_signed() {
        let info = verify(TEXT, [KEY].into_iter()).unwrap();
        assert_eq!(info.version, "9.0.0");
        let hashed = |bytes: &[u8]| {
            let mut to = Hashed::new(std::io::sink()).unwrap();
            // In pieces, as it comes.
            bytes.chunks(2).for_each(|piece| to.write_all(piece).unwrap());
            to.check(&info)
        };
        hashed(b"zip").unwrap();
        assert!(hashed(b"zap").is_err() && hashed(b"zipp").is_err());
        let dir = std::env::temp_dir().join(format!("asprena-stage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (zip, stage) = (dir.join("zip"), dir.join("stage"));
        std::fs::write(&zip, b"zap").unwrap();
        assert!(stage_zip(&zip, &stage, &info).is_err() && !stage.exists(), "nothing of another file is copied");
        std::fs::write(&zip, b"zip").unwrap();
        stage_zip(&zip, &stage, &info).unwrap();
        assert_eq!(std::fs::read(stage.join(ZIP_NAME)).unwrap(), b"zip");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(verify(&TEXT.replace("9.0.0", "9.0.1"), [KEY].into_iter()).is_err());
        assert!(verify(&TEXT.replace("size 3", "size 4"), [KEY].into_iter()).is_err());
        assert!(verify(TEXT, std::iter::empty()).is_err());
        let other = "a".repeat(128);
        assert!(verify(TEXT, [&*other.leak()].into_iter()).is_err());
    }
}
