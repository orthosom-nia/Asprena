//! Messages between Asprena and the UAC helper (`asprena-uac.exe`).
//!
//! The helper comes and goes with admin mode: a Windows service (LocalSystem)
//! that Asprena starts while it is connected to SteamVR, and that keeps a small
//! SYSTEM process in the user's session. It stops by itself once no Asprena has
//! been connected for [`IDLE_EXIT_MS`]. While a UAC prompt
//! is up on the secure desktop, the helper captures that monitor with Desktop
//! Duplication and replays Asprena's pointer and keys there. The rest of the
//! time it does nothing.
//!
//! Transport: a message-mode named pipe the helper creates. Its name has a
//! random part ([`pipe_name`]) that the helper writes to the registry under
//! HKLM ([`REG_KEY`], value [`pipe_value`]), where only SYSTEM and
//! administrators can write; Asprena reads it there and checks that the
//! pipe belongs to SYSTEM. One message per write; the first byte is the tag,
//! numbers are little-endian. Pixels do not go through the pipe: while a
//! prompt is up the helper writes them into a named shared memory section
//! ([`section_name`]) that only SYSTEM and administrators can open (see
//! [`Header`]). No handle values cross the pipe.
//!
//! This is internal to Asprena (both sides ship together); it is not a
//! plugin API and may change with [`VERSION`].

/// Both sides must use the same version, or the helper closes the pipe.
pub const VERSION: u32 = 3;
/// Name of the Windows service.
pub const SERVICE_NAME: &str = "AsprenaUac";
/// Folder under Program Files the helper is installed into.
pub const INSTALL_DIR_NAME: &str = "Asprena UAC";
/// The helper's exe name (in [`INSTALL_DIR_NAME`]).
pub const EXE_NAME: &str = "asprena-uac.exe";
/// The helper ends, and its service stops, after this long without an Asprena.
/// Long enough for Asprena to restart (an update of the exe) and connect again.
pub const IDLE_EXIT_MS: u32 = 30_000;
/// The helper's exit code then. Any other end makes the service start it again.
pub const IDLE_EXIT_CODE: u32 = 20;

/// The installed helper, against the one that came with the running Asprena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Installed {
    #[default]
    Ready,
    Missing,
    /// Another build than the one that came with this Asprena.
    Outdated,
}
/// Largest message either side sends.
pub const MAX_MESSAGE: usize = 16 * 1024;
/// Most INPUT structs in one [`ToHelper::Inputs`].
pub const MAX_INPUTS: u32 = 64;

/// Registry key (under HKLM) the installer creates; only SYSTEM and
/// administrators can write it.
pub const REG_KEY: &str = r"SOFTWARE\Asprena UAC";

/// Registry value holding the random part of the pipe name for `session`.
pub fn pipe_value(session: u32) -> String {
    format!("Pipe{session}")
}

/// The helper's pipe for Windows session `session`; `id` is random, made
/// each time the helper starts.
pub fn pipe_name(session: u32, id: u64) -> String {
    format!(r"\\.\pipe\AsprenaUac-{session}-{id:016x}")
}

/// The shared memory section for one prompt (in the session's own object
/// namespace); `id` is random, made for each prompt.
pub fn section_name(session: u32, id: u64) -> String {
    format!("AsprenaUac-{session}-{id:016x}")
}

/// Reads the random part of a pipe name as stored in the registry.
pub fn parse_id(s: &str) -> Option<u64> {
    if s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(s, 16).ok().filter(|&v| v != 0)
}

/// Largest picture side the client accepts (pixels).
pub const MAX_SIDE: u32 = 16384;

/// Asprena to helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToHelper {
    /// First message.
    Hello { version: u32 },
    /// Put the cursor at this virtual-screen pixel (only while a prompt is up).
    Move { x: i32, y: i32 },
    /// `count` Win32 INPUT structs, raw (mouse buttons, wheel, keys). The
    /// helper checks the size and the types.
    Inputs { count: u32, raw: Vec<u8> },
    /// Whether the mouse cursor may be in the pictures (Asprena's "show
    /// the mouse cursor" capture setting). Sent after Welcome and whenever
    /// the setting changes; until then the helper shows it.
    Cursor { show: bool },
}

/// Helper to Asprena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToClient {
    /// Answer to Hello.
    Welcome { version: u32 },
    /// A prompt is up. The helper captures the monitor at `rect` (left, top,
    /// width, height in virtual-screen pixels) into the section
    /// [`section_name`]`(session, section)`, `size` bytes: a [`Header`] and
    /// the pixels. Asprena opens it by name (read only) and checks that it
    /// belongs to SYSTEM. A second Active replaces the first (the prompt
    /// moved to another monitor, or its size changed).
    Active { rect: [i32; 4], section: u64, size: u64 },
    /// The prompt is gone. Asprena closes the section.
    Inactive,
}

const T_HELLO: u8 = 1;
const T_MOVE: u8 = 2;
const T_INPUTS: u8 = 3;
const T_CURSOR: u8 = 4;
const T_WELCOME: u8 = 101;
const T_ACTIVE: u8 = 102;
const T_INACTIVE: u8 = 103;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

impl ToHelper {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        match self {
            Self::Hello { version } => {
                b.push(T_HELLO);
                b.extend_from_slice(&version.to_le_bytes());
            }
            Self::Move { x, y } => {
                b.push(T_MOVE);
                b.extend_from_slice(&x.to_le_bytes());
                b.extend_from_slice(&y.to_le_bytes());
            }
            Self::Inputs { count, raw } => {
                b.push(T_INPUTS);
                b.extend_from_slice(&count.to_le_bytes());
                b.extend_from_slice(raw);
            }
            Self::Cursor { show } => {
                b.push(T_CURSOR);
                b.push(*show as u8);
            }
        }
        b
    }

    /// One whole message. `input_size` is `size_of::<INPUT>()` on the
    /// helper's side; Inputs must be exactly `count` of them.
    pub fn decode(b: &[u8], input_size: usize) -> Option<Self> {
        if b.len() > MAX_MESSAGE {
            return None;
        }
        match *b.first()? {
            T_HELLO if b.len() == 5 => Some(Self::Hello { version: u32_at(b, 1)? }),
            T_MOVE if b.len() == 9 => Some(Self::Move { x: i32_at(b, 1)?, y: i32_at(b, 5)? }),
            T_CURSOR if b.len() == 2 && b[1] <= 1 => Some(Self::Cursor { show: b[1] == 1 }),
            T_INPUTS => {
                let count = u32_at(b, 1)?;
                if count == 0 || count > MAX_INPUTS || b.len() != 5 + count as usize * input_size {
                    return None;
                }
                Some(Self::Inputs { count, raw: b[5..].to_vec() })
            }
            _ => None,
        }
    }
}

impl ToClient {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        match self {
            Self::Welcome { version } => {
                b.push(T_WELCOME);
                b.extend_from_slice(&version.to_le_bytes());
            }
            Self::Active { rect, section, size } => {
                b.push(T_ACTIVE);
                for v in rect {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                b.extend_from_slice(&section.to_le_bytes());
                b.extend_from_slice(&size.to_le_bytes());
            }
            Self::Inactive => b.push(T_INACTIVE),
        }
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        match *b.first()? {
            T_WELCOME if b.len() == 5 => Some(Self::Welcome { version: u32_at(b, 1)? }),
            T_ACTIVE if b.len() == 33 => Some(Self::Active {
                rect: [i32_at(b, 1)?, i32_at(b, 5)?, i32_at(b, 9)?, i32_at(b, 13)?],
                section: u64_at(b, 17)?,
                size: u64_at(b, 25)?,
            }),
            T_INACTIVE if b.len() == 1 => Some(Self::Inactive),
            _ => None,
        }
    }
}

/// The start of the shared section. Pixels (BGRA, `stride` bytes a row,
/// top row first) follow at [`Header::BYTES`].
///
/// `seq` works as a sequence lock: the helper makes it odd before writing
/// and even (and larger) after. A reader copies only when it reads the same
/// even value before and after its copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Header {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl Header {
    pub const BYTES: usize = 64;
    /// Offsets of the fields.
    pub const SEQ: usize = 0;
    pub const WIDTH: usize = 8;
    pub const HEIGHT: usize = 12;
    pub const STRIDE: usize = 16;

    /// Bytes a section needs for a `width` x `height` picture.
    pub fn section_size(width: u32, height: u32) -> u64 {
        Self::BYTES as u64 + width as u64 * 4 * height as u64
    }

    /// Whether a picture this size fits in a section of `size` bytes. All in
    /// u64, and sides at most [`MAX_SIDE`], so nothing can wrap.
    pub fn fits(&self, size: u64) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= MAX_SIDE
            && self.height <= MAX_SIDE
            && self.stride as u64 >= self.width as u64 * 4
            && self.stride as u64 <= self.width as u64 * 4 + 256
            && (Self::BYTES as u64).checked_add(self.stride as u64 * self.height as u64).is_some_and(|n| n <= size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        for m in [
            ToHelper::Hello { version: VERSION },
            ToHelper::Move { x: -1920, y: 1079 },
            ToHelper::Inputs { count: 2, raw: vec![7u8; 80] },
            ToHelper::Cursor { show: true },
            ToHelper::Cursor { show: false },
        ] {
            assert_eq!(ToHelper::decode(&m.encode(), 40), Some(m));
        }
        for m in [
            ToClient::Welcome { version: VERSION },
            ToClient::Active { rect: [-2560, 0, 2560, 1440], section: 0x1a4, size: Header::section_size(2560, 1440) },
            ToClient::Inactive,
        ] {
            assert_eq!(ToClient::decode(&m.encode()), Some(m));
        }
    }

    #[test]
    fn bad_messages_are_refused() {
        assert_eq!(ToHelper::decode(&[], 40), None);
        assert_eq!(ToHelper::decode(&[T_MOVE, 1, 2], 40), None);
        // The count must match the bytes, and stay small.
        assert_eq!(ToHelper::decode(&ToHelper::Inputs { count: 3, raw: vec![0; 80] }.encode(), 40), None);
        assert_eq!(ToHelper::decode(&ToHelper::Inputs { count: 0, raw: vec![] }.encode(), 40), None);
        assert_eq!(
            ToHelper::decode(&ToHelper::Inputs { count: MAX_INPUTS + 1, raw: vec![0; 40 * (MAX_INPUTS as usize + 1)] }.encode(), 40),
            None
        );
        assert_eq!(ToClient::decode(&[T_INACTIVE, 1]), None);
        assert_eq!(ToClient::decode(&[104, 0, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(ToClient::decode(&[99]), None);
    }

    #[test]
    fn header_fits() {
        let size = Header::section_size(1920, 1080);
        assert!(Header { seq: 2, width: 1920, height: 1080, stride: 7680 }.fits(size));
        assert!(!Header { seq: 2, width: 1920, height: 1081, stride: 7680 }.fits(size));
        assert!(!Header { seq: 2, width: 1920, height: 1080, stride: 7676 }.fits(size));
        assert!(!Header { seq: 2, width: 0, height: 1080, stride: 0 }.fits(size));
        // Sizes that wrapped in u32 before.
        assert!(!Header { seq: 2, width: 1 << 30, height: 1, stride: 0 }.fits(u64::MAX));
        assert!(!Header { seq: 2, width: 0x4000_0001, height: 1, stride: 4 }.fits(u64::MAX));
        assert!(!Header { seq: 2, width: 100, height: u32::MAX, stride: 400 }.fits(u64::MAX));
        assert!(!Header { seq: 2, width: 100, height: 100, stride: u32::MAX }.fits(u64::MAX));
    }

    #[test]
    fn names() {
        assert_eq!(pipe_name(1, 0xab), r"\\.\pipe\AsprenaUac-1-00000000000000ab");
        assert_eq!(section_name(2, 1), "AsprenaUac-2-0000000000000001");
        assert_eq!(parse_id("00000000000000ab"), Some(0xab));
        for bad in ["", "ab", "00000000000000000", "0000000000000000", "000000000000000g", "..\\0000000000000"] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }
}
