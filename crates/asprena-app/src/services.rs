//! Background WinRT services: sound playback, on its own thread so the render loop
//! never waits.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Plays sound files (wav/mp3/m4a/…) with a volume, several at once.
/// The worker thread is spawned lazily on the first `play` call and exits on drop.
pub struct SoundService {
    tx: std::sync::OnceLock<Sender<(PathBuf, f32)>>,
}

impl SoundService {
    pub fn start() -> Self {
        Self {
            tx: std::sync::OnceLock::new(),
        }
    }

    pub fn play(&self, path: PathBuf, volume: f32) {
        let tx = self.tx.get_or_init(|| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("asprena-sound".into())
                .spawn(move || sound_thread(rx))
                .ok();
            tx
        });
        let _ = tx.send((path, volume.clamp(0.0, 1.0)));
    }
}

/// Resolves a plugin's sound reference: absolute or relative to the plugin
/// folder, with or without extension.
pub fn resolve_sound(base: Option<&std::path::Path>, name: &str) -> Option<PathBuf> {
    let raw = PathBuf::from(name);
    let candidates: Vec<PathBuf> = if raw.is_absolute() {
        vec![raw]
    } else if let Some(b) = base {
        vec![b.join(&raw)]
    } else {
        vec![raw]
    };
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
        if c.extension().is_none() {
            for ext in ["wav", "mp3", "m4a", "ogg", "flac", "wma", "aac"] {
                let p = c.with_extension(ext);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Maximum WAV file size decoded into memory for waveOut playback (10 MB).
#[cfg(any(windows, test))]
const MAX_WAV_BYTES: u64 = 10 * 1024 * 1024;

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct WavPcm16 {
    channels: u16,
    sample_rate: u32,
    samples: Vec<i16>,
}

/// Parses a 16-bit PCM WAV byte slice. Returns `None` for non-WAV or unsupported WAV
/// encodings so the caller can fall back to MediaPlayer.
#[cfg(any(windows, test))]
fn parse_wav_pcm16(data: &[u8]) -> Option<WavPcm16> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let mut fmt: Option<(u16, u32)> = None;
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let len = u32_at(pos + 4) as usize;
        let body = pos + 8;
        let end = body.saturating_add(len).min(data.len());
        // WAVE_FORMAT_PCM == 1, 16-bit samples.
        if id == b"fmt " && len >= 16 && body + 16 <= data.len() {
            let format_tag = u16_at(body);
            let channels = u16_at(body + 2);
            let sample_rate = u32_at(body + 4);
            let bits_per_sample = u16_at(body + 14);
            if format_tag != 1 || channels == 0 || sample_rate == 0 || bits_per_sample != 16 {
                return None;
            }
            fmt = Some((channels, sample_rate));
        } else if id == b"data" {
            let (channels, sample_rate) = fmt?;
            let samples = data[body..end]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            return Some(WavPcm16 {
                channels,
                sample_rate,
                samples,
            });
        }
        pos = body.saturating_add(len).saturating_add(len & 1);
    }
    None
}

#[cfg(any(windows, test))]
fn scale_pcm16(samples: &[i16], volume: f32, out: &mut Vec<i16>) {
    let gain = volume.clamp(0.0, 1.0);
    out.clear();
    out.reserve(samples.len());
    out.extend(samples.iter().map(|&s| (s as f32 * gain) as i16));
}

#[cfg(windows)]
fn load_wav_pcm16(path: &std::path::Path) -> Option<WavPcm16> {
    let ext = path.extension()?.to_str()?;
    if !ext.eq_ignore_ascii_case("wav") {
        return None;
    }
    if std::fs::metadata(path).ok()?.len() > MAX_WAV_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    parse_wav_pcm16(&data)
}

#[cfg(windows)]
struct WaveVoice {
    handle: windows::Win32::Media::Audio::HWAVEOUT,
    rate: u32,
    channels: u16,
    // Boxed: waveOut keeps pointers to the header and buffer while playing.
    hdr: Box<windows::Win32::Media::Audio::WAVEHDR>,
    buf: Vec<i16>,
    started: Instant,
}

#[cfg(windows)]
impl WaveVoice {
    fn flags(&self) -> u32 {
        // waveOut sets WHDR_DONE from its own thread; WAVEHDR is packed so read as bytes.
        let bytes = unsafe {
            std::ptr::read_volatile(std::ptr::addr_of!(self.hdr.dwFlags).cast::<[u8; 4]>())
        };
        // The driver writes the flags from its own thread; pair the volatile
        // read with an acquire fence before acting on them.
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        u32::from_ne_bytes(bytes)
    }

    fn busy(&self) -> bool {
        use windows::Win32::Media::Audio::{WHDR_DONE, WHDR_PREPARED};
        let flags = self.flags();
        flags & WHDR_PREPARED != 0 && flags & WHDR_DONE == 0
    }
}

#[cfg(windows)]
impl Drop for WaveVoice {
    fn drop(&mut self) {
        use windows::Win32::Media::Audio::*;
        unsafe {
            waveOutReset(self.handle);
            waveOutUnprepareHeader(
                self.handle,
                &mut *self.hdr,
                std::mem::size_of::<WAVEHDR>() as u32,
            );
            waveOutClose(self.handle);
        }
    }
}

#[cfg(windows)]
struct WaveOutPool {
    voices: Vec<WaveVoice>,
}

#[cfg(windows)]
impl WaveOutPool {
    const MAX_VOICES: usize = 8;

    fn new() -> Self {
        Self { voices: Vec::new() }
    }

    fn play(&mut self, wav: &WavPcm16, volume: f32) -> bool {
        use windows::Win32::Media::Audio::*;
        let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: wav.channels,
            nSamplesPerSec: wav.sample_rate,
            nAvgBytesPerSec: wav.sample_rate.saturating_mul(wav.channels as u32 * 2),
            nBlockAlign: wav.channels.saturating_mul(2),
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let same = |v: &WaveVoice| v.rate == format.nSamplesPerSec && v.channels == format.nChannels;
        let idx = match self.voices.iter().position(|v| same(v) && !v.busy()) {
            Some(i) => i,
            None => {
                if self.voices.len() >= Self::MAX_VOICES {
                    let drop_idx = self
                        .voices
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| !v.busy())
                        .min_by_key(|(_, v)| v.started)
                        .or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.started))
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    self.voices.remove(drop_idx);
                }
                let mut handle = HWAVEOUT::default();
                let r = unsafe { waveOutOpen(Some(&mut handle), WAVE_MAPPER, &format, None, None, CALLBACK_NULL) };
                if r != 0 {
                    return false;
                }
                self.voices.push(WaveVoice {
                    handle,
                    rate: format.nSamplesPerSec,
                    channels: format.nChannels,
                    hdr: Box::new(WAVEHDR::default()),
                    buf: Vec::new(),
                    started: Instant::now(),
                });
                self.voices.len() - 1
            }
        };
        let v = &mut self.voices[idx];
        if v.flags() & WHDR_PREPARED != 0
            && unsafe { waveOutUnprepareHeader(v.handle, &mut *v.hdr, hdr_size) } != 0
        {
            // The driver may still reference the buffer/header; do not
            // overwrite them. Dropping the voice resets and closes it, and
            // returning false lets the caller fall back to MediaPlayer.
            self.voices.remove(idx);
            return false;
        }
        let v = &mut self.voices[idx];
        scale_pcm16(&wav.samples, volume, &mut v.buf);
        *v.hdr = WAVEHDR {
            lpData: windows::core::PSTR(v.buf.as_mut_ptr() as *mut u8),
            dwBufferLength: (v.buf.len() * 2) as u32,
            ..Default::default()
        };
        v.started = Instant::now();
        let failed_unprepare = unsafe {
            if waveOutPrepareHeader(v.handle, &mut *v.hdr, hdr_size) != 0 {
                return false;
            }
            if waveOutWrite(v.handle, &mut *v.hdr, hdr_size) == 0 {
                return true;
            }
            // Release the prepared header so the voice does not stay permanently busy.
            waveOutUnprepareHeader(v.handle, &mut *v.hdr, hdr_size) != 0
        };
        if failed_unprepare {
            // Drop resets, unprepares, and closes the voice so the slot is not stuck.
            self.voices.remove(idx);
        }
        false
    }

    fn reap_idle(&mut self) {
        self.voices.retain(|v| v.busy());
    }

    fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }
}

/// A `file:` URI for a canonicalized Windows path, for MediaPlayer. `#`, `?`
/// and `%` in names are percent-encoded (they would otherwise start a
/// fragment/query or be read as an escape); spaces and non-ASCII are left as
/// they are, as WinRT's Uri accepts them. UNC paths become `file://host/...`.
#[cfg(any(windows, test))]
fn file_uri(path: &str) -> String {
    let (prefix, rest) = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        ("file://", rest)
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        ("file:///", rest)
    } else if let Some(rest) = path.strip_prefix(r"\\") {
        ("file://", rest)
    } else {
        ("file:///", path)
    };
    let rest = rest
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F");
    format!("{prefix}{rest}")
}

#[cfg(windows)]
fn sound_thread(rx: Receiver<(PathBuf, f32)>) {
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::MediaPlayer;
    // Initialize COM / WinRT only if a non-WAV sound actually needs MediaPlayer.
    let mut com_init = false;
    // Each MediaPlayer makes a hidden "MediaPlayer SMTC window" on this
    // thread. Its messages must be pumped, or Windows marks those windows
    // (and Task Manager the whole app) as not responding; Close() frees them.
    let pump = || unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        };
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };
    // Whether this thread still has a window (a player's, even after Close).
    let has_window = || unsafe {
        use windows::core::BOOL;
        use windows::Win32::Foundation::{HWND, LPARAM};
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;
        unsafe extern "system" fn found(_: HWND, l: LPARAM) -> BOOL {
            *(l.0 as *mut bool) = true;
            BOOL(0)
        }
        let mut any = false;
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(found), LPARAM(&mut any as *mut bool as isize));
        any
    };
    let mut wave_pool = WaveOutPool::new();
    let mut last_reap = Instant::now();
    // Non-WAV MediaPlayers must stay alive until they finish playing.
    let mut alive: Vec<(MediaPlayer, Instant)> = Vec::new();
    let mut waiting: Option<(PathBuf, f32)> = None;
    loop {
        // Reap finished WAV voices even while a MediaPlayer is active;
        // otherwise their PCM buffers sit until it goes away.
        if last_reap.elapsed() >= Duration::from_secs(5) {
            wave_pool.reap_idle();
            last_reap = Instant::now();
        }
        if com_init {
            pump();
        }
        let media_active = !alive.is_empty() || (com_init && has_window());
        // No MediaPlayer active or hidden window left: avoid the 50 ms message pump loop.
        if !media_active && waiting.is_none() {
            if wave_pool.is_empty() {
                match rx.recv() {
                    Ok(m) => waiting = Some(m),
                    Err(_) => break,
                }
            } else {
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(m) => waiting = Some(m),
                    Err(RecvTimeoutError::Timeout) => {
                        wave_pool.reap_idle();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        // Wait for window messages too (not only the channel): a thread that
        // just sleeps gets its windows marked "not responding" by Windows.
        if waiting.is_none() && media_active {
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
                };
                // 50 ms also bounds how long a sound sent on the channel
                // waits here (the channel does not wake this wait), so the
                // timeout stays even when no player is alive.
                let _ = MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
        if com_init {
            pump();
        }
        let next = match waiting.take() {
            Some(m) => Ok(m),
            None => rx.try_recv(),
        };
        match next.map_err(|e| match e {
            std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
            std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
        }) {
            Ok((path, volume)) => {
                let played_wav = load_wav_pcm16(&path)
                    .is_some_and(|wav| wave_pool.play(&wav, volume));
                if !played_wav {
                    if !com_init {
                        unsafe {
                            let _ = windows::Win32::System::Com::CoInitializeEx(
                                None,
                                windows::Win32::System::Com::COINIT_MULTITHREADED,
                            );
                        }
                        com_init = true;
                    }
                    let play = || -> windows::core::Result<MediaPlayer> {
                        let full = std::fs::canonicalize(&path).unwrap_or(path.clone());
                        let uri = Uri::CreateUri(&HSTRING::from(file_uri(&full.to_string_lossy())))?;
                        let player = MediaPlayer::new()?;
                        // A notification sound is not media: keep it out of the
                        // Windows media controls.
                        if let Ok(cm) = player.CommandManager() {
                            let _ = cm.SetIsEnabled(false);
                        }
                        player.SetSource(&MediaSource::CreateFromUri(&uri)?)?;
                        player.SetVolume(volume as f64)?;
                        player.Play()?;
                        Ok(player)
                    };
                    match play() {
                        Ok(p) => alive.push((p, Instant::now())),
                        Err(e) => log::warn!("sound {}: {e}", path.display()),
                    }
                    if alive.len() > 12 {
                        let _ = alive.remove(0).0.Close();
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !alive.is_empty() {
            alive.retain(|(p, t)| {
                let keep = t.elapsed() < Duration::from_secs(60);
                if !keep {
                    let _ = p.Close();
                }
                keep
            });
        }
    }
}

#[cfg(not(windows))]
fn sound_thread(rx: Receiver<(PathBuf, f32)>) {
    while rx.recv().is_ok() {}
}

#[cfg(test)]
mod wav_tests {
    use super::*;

    fn make_pcm16_wav(channels: u16, sample_rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let riff_len = 36 + data_len;
        let mut out = Vec::with_capacity((44 + data_len) as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_len.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for &s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn parse_wav_pcm16_valid_and_rejects_non_pcm() {
        let wav = make_pcm16_wav(2, 44100, &[1000, -1000, 32767, -32768]);
        let parsed = parse_wav_pcm16(&wav).unwrap();
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.sample_rate, 44100);
        assert_eq!(parsed.samples, vec![1000, -1000, 32767, -32768]);

        // Non-WAV bytes return None (caller falls back to MediaPlayer).
        assert_eq!(parse_wav_pcm16(b"ID3mp3data"), None);
        // Non-PCM format tag (3 = IEEE float) returns None.
        let mut float_wav = wav.clone();
        float_wav[20..22].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(parse_wav_pcm16(&float_wav), None);
    }

    #[test]
    fn file_uri_handles_unc_and_reserved_chars() {
        assert_eq!(file_uri(r"C:\sounds\join.mp3"), "file:///C:/sounds/join.mp3");
        assert_eq!(
            file_uri(r"\\?\C:\sounds\a#b?c%d.mp3"),
            "file:///C:/sounds/a%23b%3Fc%25d.mp3"
        );
        assert_eq!(
            file_uri(r"\\?\UNC\server\share\a#b.mp3"),
            "file://server/share/a%23b.mp3"
        );
        assert_eq!(file_uri(r"\\server\share\x.mp3"), "file://server/share/x.mp3");
    }

    #[test]
    fn scale_pcm16_applies_clamped_volume() {
        let mut buf = Vec::new();
        scale_pcm16(&[1000, -2000], 0.5, &mut buf);
        assert_eq!(buf, vec![500, -1000]);
        scale_pcm16(&[1000, -2000], 2.0, &mut buf);
        assert_eq!(buf, vec![1000, -2000]);
        scale_pcm16(&[1000, -2000], -0.5, &mut buf);
        assert_eq!(buf, vec![0, 0]);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn resolve_sound_adds_extension() {
        let dir = std::env::temp_dir().join("asprena-sound-test");
        let _ = std::fs::create_dir_all(dir.join("sounds"));
        std::fs::write(dir.join("sounds").join("join.mp3"), b"x").unwrap();
        let p = resolve_sound(Some(&dir), "sounds/join").unwrap();
        assert!(p.ends_with("join.mp3"));
        assert!(resolve_sound(Some(&dir), "sounds/none").is_none());
    }

    /// Playing sounds must not leave hung hidden windows (Task Manager then
    /// shows the app as not responding). Plays out loud (quietly), so ignored.
    #[test]
    #[ignore]
    fn sounds_leave_no_hung_windows() {
        use windows::core::BOOL;
        use windows::Win32::Foundation::{HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsHungAppWindow,
        };
        let wav = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/sounds/keyboard_type.wav");
        let s = SoundService::start();
        for _ in 0..3 {
            s.play(wav.clone(), 0.05);
            std::thread::sleep(Duration::from_millis(300));
        }
        std::thread::sleep(Duration::from_secs(7));
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() {
                let c = &mut *(l.0 as *mut (u32, u32));
                c.0 += 1;
                if IsHungAppWindow(h).as_bool() {
                    c.1 += 1;
                }
            }
            true.into()
        }
        let mut c = (0u32, 0u32);
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut _ as isize));
        }
        eprintln!("windows {} hung {}", c.0, c.1);
        assert_eq!(c.1, 0);
    }
}

/// Now-playing info and transport controls from Windows' media sessions
/// (Spotify, browsers, …), polled on a worker thread.
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
}

struct PollShared {
    media_active: std::sync::atomic::AtomicBool,
    sysload: crate::sysload::State,
    stop: std::sync::atomic::AtomicBool,
    wake_gen: std::sync::atomic::AtomicU64,
    wake_mu: std::sync::Mutex<()>,
    wake_cv: std::sync::Condvar,
}

impl PollShared {
    fn wake(&self) {
        self.wake_gen.fetch_add(1, std::sync::atomic::Ordering::Release);
        let _g = self.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
        self.wake_cv.notify_all();
    }
}

/// Combined 1-second background poller for Windows media sessions and CPU/GPU load.
/// Spawns a single worker thread lazily on first activation and stops it cleanly on drop.
pub struct PollService {
    shared: std::sync::Arc<PollShared>,
    // Behind a mutex so a failed spawn can replace both channel pairs (see
    // ensure_started) while &self methods keep using them.
    cmd_tx: std::sync::Mutex<Sender<MediaCommand>>,
    np_rx: std::sync::Mutex<Receiver<asprena_core::media::NowPlaying>>,
    init: std::sync::Mutex<Option<(Receiver<MediaCommand>, Sender<asprena_core::media::NowPlaying>)>>,
    started: std::sync::atomic::AtomicBool,
}

impl PollService {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = channel();
        let (np_tx, np_rx) = channel();
        let shared = std::sync::Arc::new(PollShared {
            media_active: std::sync::atomic::AtomicBool::new(false),
            sysload: crate::sysload::State::new(false, false),
            stop: std::sync::atomic::AtomicBool::new(false),
            wake_gen: std::sync::atomic::AtomicU64::new(0),
            wake_mu: std::sync::Mutex::new(()),
            wake_cv: std::sync::Condvar::new(),
        });
        Self {
            shared,
            cmd_tx: std::sync::Mutex::new(cmd_tx),
            np_rx: std::sync::Mutex::new(np_rx),
            init: std::sync::Mutex::new(Some((cmd_rx, np_tx))),
            started: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn ensure_started(&self) {
        use std::sync::atomic::Ordering;
        if self.started.load(Ordering::Acquire) {
            return;
        }
        let mut init = self.init.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cmd_rx, np_tx)) = init.take() {
            let shared = self.shared.clone();
            if std::thread::Builder::new()
                .name("asprena-poll".into())
                .spawn(move || poll_thread(cmd_rx, np_tx, shared))
                .is_ok()
            {
                self.started.store(true, Ordering::Release);
            } else {
                // The spawn consumed the channel ends; replace both pairs so a
                // later call can retry instead of no-oping forever. A command
                // sent during the failed attempt may be lost.
                let (cmd_tx, cmd_rx) = channel();
                let (np_tx, np_rx) = channel();
                *self.cmd_tx.lock().unwrap_or_else(|e| e.into_inner()) = cmd_tx;
                *self.np_rx.lock().unwrap_or_else(|e| e.into_inner()) = np_rx;
                *init = Some((cmd_rx, np_tx));
            }
        }
    }

    /// Reads the playing media only while on (polling costs a little every second).
    pub fn set_media_active(&self, on: bool) {
        use std::sync::atomic::Ordering;
        if on {
            self.ensure_started();
            if !self.shared.media_active.swap(true, Ordering::Relaxed) {
                self.shared.wake();
            }
        } else {
            self.shared.media_active.store(false, Ordering::Relaxed);
        }
    }

    pub fn media_command(&self, c: MediaCommand) {
        self.ensure_started();
        let _ = self.cmd_tx.lock().unwrap_or_else(|e| e.into_inner()).send(c);
        self.shared.wake();
    }

    pub fn poll_media(&self) -> Option<asprena_core::media::NowPlaying> {
        let rx = self.np_rx.lock().unwrap_or_else(|e| e.into_inner());
        let mut last = None;
        while let Ok(n) = rx.try_recv() {
            last = Some(n);
        }
        last
    }

    pub fn set_sysload_wanted(&self, cpu: bool, gpu: bool) {
        if cpu || gpu {
            self.ensure_started();
        }
        if self.shared.sysload.set_wanted(cpu, gpu) {
            self.shared.wake();
        }
    }

    pub fn sysload_current(&self) -> (Option<f32>, Option<f32>) {
        self.shared.sysload.current()
    }

    pub fn set_vr_gpu(&self, luid: Option<u64>) {
        self.shared.sysload.set_vr_gpu(luid);
    }

    pub fn vram(&self) -> Option<(u64, u64)> {
        self.shared.sysload.vram()
    }
}

impl Drop for PollService {
    fn drop(&mut self) {
        self.shared.stop.store(true, std::sync::atomic::Ordering::Release);
        self.shared.wake();
    }
}

#[cfg(windows)]
fn poll_thread(
    rx: Receiver<MediaCommand>,
    tx: Sender<asprena_core::media::NowPlaying>,
    shared: std::sync::Arc<PollShared>,
) {
    use std::sync::atomic::Ordering;
    use asprena_core::media::NowPlaying;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    let mut com_init = false;
    let mut manager: Option<Manager> = None;
    let mut manager_retry = crate::sysload::RetryGate::default();
    fn ensure_manager<'a>(
        com_init: &mut bool,
        manager: &'a mut Option<Manager>,
        retry: &mut crate::sysload::RetryGate,
    ) -> Option<&'a Manager> {
        if manager.is_none() {
            let now = Instant::now();
            if !retry.is_due(now) {
                return None;
            }
            if !*com_init {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_MULTITHREADED,
                    );
                }
                *com_init = true;
            }
            match Manager::RequestAsync().and_then(|op| op.join()) {
                Ok(m) => {
                    *manager = Some(m);
                    retry.record_success();
                }
                Err(e) => {
                    if retry.record_failure(now, crate::sysload::RETRY_INTERVAL) {
                        log::warn!("media sessions unavailable: {e}");
                    }
                    return None;
                }
            }
        }
        manager.as_ref()
    }
    let ticks = |t: windows::Foundation::TimeSpan| t.duration as f32 / 10_000_000.0;
    let mut last: Option<(String, String, String, bool, i32, i32)> = None;
    let mut sys = crate::sysload::Sampler::default();
    let mut last_sys_step: Option<Instant> = None;

    while !shared.stop.load(Ordering::Acquire) {
        let seen_gen = shared.wake_gen.load(Ordering::Acquire);
        let mut ran_cmd = false;
        while let Ok(cmd) = rx.try_recv() {
            if let Some(m) = ensure_manager(&mut com_init, &mut manager, &mut manager_retry) {
                if let Ok(s) = m.GetCurrentSession() {
                    let r = match cmd {
                        MediaCommand::PlayPause => s.TryTogglePlayPauseAsync(),
                        MediaCommand::Next => s.TrySkipNextAsync(),
                        MediaCommand::Previous => s.TrySkipPreviousAsync(),
                    };
                    let _ = r.and_then(|op| op.join());
                }
            }
            ran_cmd = true;
        }
        if ran_cmd {
            // Report the new state right away, waking early on stop.
            let g = shared.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
            let _ = shared.wake_cv.wait_timeout_while(g, Duration::from_millis(150), |_| {
                !shared.stop.load(Ordering::Acquire)
            });
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
        }

        let media_on = shared.media_active.load(Ordering::Relaxed);
        let sys_on = shared.sysload.any_wanted();
        if !media_on && !sys_on {
            last = None;
            sys.reset();
            let mut g = shared.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
            while !shared.stop.load(Ordering::Acquire)
                && !shared.media_active.load(Ordering::Relaxed)
                && !shared.sysload.any_wanted()
                && shared.wake_gen.load(Ordering::Acquire) == seen_gen
            {
                g = shared.wake_cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            continue;
        }

        if sys_on {
            // A media wake can cut the 1 s wait short; stepping then would
            // measure over a sliver of time (CPU delta 0, GPU spikes). The
            // sampler is built for ~1 s steps, so hold it to that.
            if last_sys_step.map_or(true, |t| t.elapsed() >= Duration::from_millis(900)) {
                sys.step(&shared.sysload);
                last_sys_step = Some(Instant::now());
            }
        } else {
            sys.reset();
            last_sys_step = None;
        }
        if media_on {
            if let Some(m) = ensure_manager(&mut com_init, &mut manager, &mut manager_retry) {
                // Each property defaults on its own: one failing call (say,
                // the timeline) must not blank the title that did read. Only
                // having no session at all is an empty NowPlaying.
                let np = match m.GetCurrentSession() {
                    Err(_) => NowPlaying::default(),
                    Ok(s) => {
                        let props = s.TryGetMediaPropertiesAsync().and_then(|op| op.join()).ok();
                        let timeline = s.GetTimelineProperties().ok();
                        let start = timeline.as_ref().and_then(|t| t.StartTime().ok()).map_or(0.0, ticks);
                        let end = timeline.as_ref().and_then(|t| t.EndTime().ok()).map_or(0.0, ticks);
                        let position = timeline.as_ref().and_then(|t| t.Position().ok()).map_or(0.0, ticks);
                        let app = s.SourceAppUserModelId().map(|a| a.to_string_lossy()).unwrap_or_default();
                        let app = app
                            .rsplit(['\\', '!'])
                            .next()
                            .unwrap_or(&app)
                            .trim_end_matches(".exe")
                            .to_string();
                        NowPlaying {
                            title: props.as_ref().and_then(|p| p.Title().ok()).map(|t| t.to_string_lossy()).unwrap_or_default(),
                            artist: props.as_ref().and_then(|p| p.Artist().ok()).map(|t| t.to_string_lossy()).unwrap_or_default(),
                            app,
                            playing: s
                                .GetPlaybackInfo()
                                .and_then(|i| i.PlaybackStatus())
                                .is_ok_and(|st| st == Status::Playing),
                            position_sec: (position - start).max(0.0),
                            duration_sec: (end - start).max(0.0),
                        }
                    }
                };
                // Only send when something visible changed (position in whole seconds).
                let key = (
                    np.title.clone(),
                    np.app.clone(),
                    np.artist.clone(),
                    np.playing,
                    np.position_sec as i32,
                    np.duration_sec as i32,
                );
                if last.as_ref() != Some(&key) {
                    last = Some(key);
                    if tx.send(np).is_err() {
                        break;
                    }
                }
            }
        } else {
            last = None;
        }

        let g = shared.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
        let _ = shared.wake_cv.wait_timeout_while(g, Duration::from_secs(1), |_| {
            !shared.stop.load(Ordering::Acquire) && shared.wake_gen.load(Ordering::Acquire) == seen_gen
        });
    }
}

#[cfg(not(windows))]
fn poll_thread(
    rx: Receiver<MediaCommand>,
    _tx: Sender<asprena_core::media::NowPlaying>,
    shared: std::sync::Arc<PollShared>,
) {
    use std::sync::atomic::Ordering;
    let mut sys = crate::sysload::Sampler::default();
    while !shared.stop.load(Ordering::Acquire) {
        let seen_gen = shared.wake_gen.load(Ordering::Acquire);
        while rx.try_recv().is_ok() {}
        if !shared.media_active.load(Ordering::Relaxed) && !shared.sysload.any_wanted() {
            sys.reset();
            let mut g = shared.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
            while !shared.stop.load(Ordering::Acquire)
                && !shared.media_active.load(Ordering::Relaxed)
                && !shared.sysload.any_wanted()
                && shared.wake_gen.load(Ordering::Acquire) == seen_gen
            {
                g = shared.wake_cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            continue;
        }
        sys.step(&shared.sysload);
        let g = shared.wake_mu.lock().unwrap_or_else(|e| e.into_inner());
        let _ = shared.wake_cv.wait_timeout_while(g, Duration::from_secs(1), |_| {
            !shared.stop.load(Ordering::Acquire) && shared.wake_gen.load(Ordering::Acquire) == seen_gen
        });
    }
}

#[cfg(test)]
mod lazy_worker_tests {
    use super::*;

    #[test]
    fn workers_do_not_spawn_while_disabled() {
        let sound = SoundService::start();
        assert!(sound.tx.get().is_none());

        let poll = PollService::new();
        poll.set_media_active(false);
        poll.set_sysload_wanted(false, false);
        assert!(!poll.started.load(std::sync::atomic::Ordering::Acquire));

        poll.set_sysload_wanted(true, false);
        assert!(poll.started.load(std::sync::atomic::Ordering::Acquire));
    }
}
