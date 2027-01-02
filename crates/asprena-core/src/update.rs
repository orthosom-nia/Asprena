//! Updating from GitHub, the parts that need no Windows: which versions a
//! channel takes, and the signed text that names a version's zip.
//! The Windows side is `asprena-app/src/update.rs`.

use serde::{Deserialize, Serialize};

use crate::install::newer;

/// The signed text beside each release's zip.
pub const INFO_NAME: &str = "asprena-update.txt";
/// The zip in each release after 0.1.0-beta.2. The same name in every version: links and
/// download counts keep working.
pub const RELEASE_ZIP: &str = "Asprena-windows-x64.zip";
/// The largest zip taken.
pub const MAX_ZIP: u64 = 256 << 20;
const FIRST_LINE: &str = "asprena-update 1";

/// Which versions are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Stable,
    /// Pre-releases only: who wants a stable version chooses `Stable`.
    Beta,
}

impl Channel {
    /// The one chosen, or before any choice the one this version came from.
    pub fn or_of(chosen: Option<Channel>, own: &str) -> Channel {
        chosen.unwrap_or(if is_beta(own) { Channel::Beta } else { Channel::Stable })
    }

    pub fn takes(self, version: &str) -> bool {
        (self == Channel::Beta) == is_beta(version)
    }
}

/// What is done with a new version nobody asked for. It is looked for soon after Asprena
/// starts, every 24 hours while it runs, and at Windows sign-in when that is chosen (`check_at_sign_in`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// It goes in by itself where Windows does not ask (admin mode), else as with `Ask`.
    #[default]
    Auto,
    /// Downloaded, then the window opens: a person presses Update.
    Ask,
    /// Only said to be out.
    Notify,
    /// Not looked for.
    Off,
}

impl Mode {
    pub fn downloads(self) -> bool {
        matches!(self, Mode::Auto | Mode::Ask)
    }
}

/// "0.2.0-beta.1" is one, "0.2.0" is not.
pub fn is_beta(version: &str) -> bool {
    version.split('+').next().is_some_and(|v| v.contains('-'))
}

/// What the signed text says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub version: String,
    pub size: u64,
    pub sha256: String,
}

/// Splits the text into the part that is signed and the signature (r and s).
pub fn split_signed(text: &str) -> Option<(&str, [u8; 64])> {
    let at = text.find("signature ")?;
    let signature = unhex(text[at..].strip_prefix("signature ")?.trim_end())?;
    Some((&text[..at], signature))
}

/// Reads the signed part. Only to be used once the signature was checked. Lines after the four
/// known ones are ignored: a later version may add some.
pub fn parse_info(signed: &str) -> Option<Info> {
    let mut lines = signed.lines();
    if lines.next()? != FIRST_LINE {
        return None;
    }
    let mut value = |key: &str| lines.next()?.strip_prefix(key)?.strip_prefix(' ').map(str::to_string);
    let info = Info { version: value("version")?, size: value("size")?.parse().ok()?, sha256: value("sha256")? };
    let version_ok = is_version(&info.version);
    let sha_ok = info.sha256.len() == 64 && info.sha256.bytes().all(|b| b.is_ascii_hexdigit());
    (version_ok && sha_ok && info.size <= MAX_ZIP).then_some(info)
}

/// Text that can be a version, and so part of a file name and an address.
pub fn is_version(v: &str) -> bool {
    v.len() <= 40 && newer(v, "0-0") && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
}

/// `N` bytes from hex digits.
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The newest beta named in the repository's `releases.atom` that is newer
/// than `own` (tags are `v<version>`).
pub fn newest_in_feed(feed: &str, own: &str) -> Option<String> {
    feed.split("/releases/tag/v")
        .skip(1)
        .filter_map(|rest| rest.split(['"', '<', '&', '\'']).next())
        .filter(|v| is_version(v) && is_beta(v) && newer(v, own))
        .fold(None, |best: Option<&str>, v| if best.is_none_or(|b| newer(v, b)) { Some(v) } else { best })
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels() {
        assert!(!Channel::Beta.takes("0.2.0") && Channel::Beta.takes("0.2.0-beta.1"));
        assert!(Channel::Stable.takes("0.2.0") && !Channel::Stable.takes("0.2.0-beta.1"));
        assert_eq!(Channel::or_of(None, "0.2.0-beta.1"), Channel::Beta);
        assert_eq!(Channel::or_of(None, "0.2.0"), Channel::Stable);
        assert_eq!(Channel::or_of(Some(Channel::Stable), "0.2.0-beta.1"), Channel::Stable);
    }

    #[test]
    fn the_newest_in_the_feed() {
        let feed = r#"<link href="https://x/releases/tag/v0.3.0"/><link href="https://x/releases/tag/v0.2.0-beta.2"/>
            <link href="https://x/releases/tag/v0.2.0-beta.10"/><link href="https://x/releases/tag/v9/../../evil"/>"#;
        assert_eq!(newest_in_feed(feed, "0.1.0").as_deref(), Some("0.2.0-beta.10"));
        assert_eq!(newest_in_feed(feed, "0.2.0"), None);
        assert_eq!(newest_in_feed("", "0.1.0"), None);
    }

    /// Versions already out look for these names. With another one they can no longer update.
    #[test]
    fn the_names_in_a_release_stay() {
        assert_eq!((INFO_NAME, RELEASE_ZIP), ("asprena-update.txt", "Asprena-windows-x64.zip"));
    }

    #[test]
    fn the_signed_text() {
        let sha = "ab".repeat(32);
        let signed = format!("asprena-update 1\nversion 0.2.0-beta.1\nsize 12\nsha256 {sha}\n");
        let text = format!("{signed}signature {}\n", "0f".repeat(64));
        let (part, signature) = split_signed(&text).unwrap();
        assert_eq!((part, signature), (signed.as_str(), [0x0f; 64]));
        let info = parse_info(part).unwrap();
        assert_eq!(info.version, "0.2.0-beta.1");
        assert_eq!(parse_info(&format!("{signed}more\n")), Some(info));
        for bad in [
            signed.replace("update 1", "update 2"),
            signed.replace("0.2.0-beta.1", "../x"),
            signed.replace("0.2.0-beta.1", "0.2.0-/x"),
            signed.replace("size 12", "size 999999999999"),
            signed.replace("sha256 ab", "sha256 "),
        ] {
            assert_eq!(parse_info(&bad), None, "{bad}");
        }
        assert!(split_signed(&signed).is_none());
        assert!(split_signed(&text.replace("0f0f", "0f0")).is_none());
    }
}
