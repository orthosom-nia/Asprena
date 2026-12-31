//! Notifications and sounds from plugins (ABI 2). The host functions record them; the app
//! shows and plays them as it does for its own plugins (app.rs).

use std::path::PathBuf;

use super::abi::*;
use super::{ctx, HostData};

#[derive(Clone, Debug, PartialEq)]
pub struct NoteRequest {
    pub plugin: String,
    /// ASP_NOTIFY_*
    pub kind: i32,
    pub title: String,
    pub body: String,
    /// Empty: the plugin's name.
    pub app_name: String,
    pub icon_file: String,
    pub sound_file: String,
    pub duration_s: f32,
    pub sound_volume: f32,
    pub accent: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundRequest {
    pub plugin: String,
    pub name: String,
    pub volume: f32,
}

impl super::Plugins {
    pub fn take_notifications(&self) -> Vec<NoteRequest> {
        std::mem::take(&mut *self.shared.notes.borrow_mut())
    }

    pub fn take_sounds(&self) -> Vec<SoundRequest> {
        std::mem::take(&mut *self.shared.sounds.borrow_mut())
    }

    /// A plugin's folder and name (running or not).
    pub fn folder_of(&self, plugin: &str) -> Option<(PathBuf, String)> {
        self.loaded
            .iter()
            .find(|p| p.manifest.id == plugin)
            .map(|p| (p.dir.clone(), p.manifest.name.clone()))
            .or_else(|| self.not_running.iter().find(|p| p.id == plugin).map(|p| (p.dir.clone(), p.name.clone())))
    }
}

/// Longest title, body and sender name kept (longer ones are cut).
const TITLE_MAX: usize = 256;
const BODY_MAX: usize = 4000;
const APP_NAME_MAX: usize = 64;
/// Notifications one plugin may send in a second (more are refused with ASP_ERR_BUSY).
const PER_SECOND: u32 = 10;

/// `cut` without first allocating the whole string: the first `max` chars take at
/// most 4 bytes each (a lossy replacement char fewer), so reading that much and
/// cutting gives exactly what reading it all and cutting gave.
unsafe fn cut_str(s: AspStr, max: usize) -> String {
    // The clamp below must not resurrect a len to_string would refuse whole:
    // a short buffer with a huge len would otherwise be read past its end.
    if s.ptr.is_null() || s.len > AspStr::MAX_LEN {
        return String::new();
    }
    cut(AspStr { ptr: s.ptr, len: s.len.min(max * 4 + 4) }.to_string(), max)
}

fn cut(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
    s
}

/// A file named by a plugin must stay in its folder: a relative path of plain names
/// (no drive, root, "..", or stream).
pub(crate) fn inside_folder(name: &str) -> bool {
    use std::path::Component;
    let p = std::path::Path::new(name);
    !name.contains(':') && p.components().all(|c| matches!(c, Component::Normal(_)))
}

pub(super) unsafe extern "C" fn host_notify(h: HostData, n: *const AspNotification) -> AspResult {
    if n.is_null() || ((*n).size as usize) < std::mem::size_of::<AspNotification>() {
        return ASP_ERR_INVALID;
    }
    let n = &*n;
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if n.icon_file.len > 1024 || n.sound_file.len > 1024 {
        return ASP_ERR_INVALID;
    }
    let icon_file = n.icon_file.to_string();
    if !icon_file.is_empty() && !inside_folder(&icon_file) {
        return ASP_ERR_INVALID;
    }
    let (since, count) = c.note_window.get();
    let now = std::time::Instant::now();
    let (since, count) = if now.duration_since(since).as_secs_f32() >= 1.0 { (now, 0) } else { (since, count) };
    if count >= PER_SECOND {
        return ASP_ERR_BUSY;
    }
    c.note_window.set((since, count + 1));
    let accent = (n.accent >= 0).then(|| {
        let a = n.accent as u32;
        [(a >> 16) as u8, (a >> 8) as u8, a as u8]
    });
    let note = NoteRequest {
        plugin: c.manifest.id.clone(),
        kind: n.kind,
        title: cut_str(n.title, TITLE_MAX),
        body: cut_str(n.body, BODY_MAX),
        app_name: cut_str(n.app_name, APP_NAME_MAX),
        icon_file,
        sound_file: n.sound_file.to_string(),
        duration_s: if n.duration_s.is_finite() { n.duration_s.max(0.0) } else { 0.0 },
        sound_volume: if n.sound_volume.is_finite() { n.sound_volume.clamp(0.0, 1.0) } else { 1.0 },
        accent,
    };
    c.shared.notes.borrow_mut().push(note);
    ASP_OK
}

pub(super) unsafe extern "C" fn host_sound_play(h: HostData, name: AspStr, volume: f32) -> AspResult {
    let Some(c) = ctx(h) else { return ASP_ERR_INVALID };
    if name.len > 1024 {
        return ASP_ERR_NOT_FOUND;
    }
    let name = name.to_string();
    let builtin = matches!(name.as_str(), "" | "notification" | "key_press");
    if !builtin {
        let dir = c.dir.clone();
        if crate::services::resolve_sound(Some(&dir), &name).is_none() {
            return ASP_ERR_NOT_FOUND;
        }
    }
    let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 };
    c.shared.sounds.borrow_mut().push(SoundRequest { plugin: c.manifest.id.clone(), name, volume });
    ASP_OK
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_ctx, test_h};
    use super::super::Plugins;
    use super::*;

    fn s(v: &str) -> AspStr {
        AspStr { ptr: v.as_ptr(), len: v.len() }
    }

    #[test]
    fn cut_str_refuses_a_huge_len_whole() {
        let huge = AspStr { ptr: b"abc".as_ptr(), len: usize::MAX };
        assert_eq!(unsafe { cut_str(huge, BODY_MAX) }, "", "not clamped into a readable length");
        let null = AspStr { ptr: std::ptr::null(), len: 2000 };
        assert_eq!(unsafe { cut_str(null, BODY_MAX) }, "");
        assert_eq!(unsafe { cut_str(s("abcdef"), 3) }, "abc");
    }

    #[test]
    fn notes_and_sounds_are_queued() {
        let ps = Plugins::new(None);
        let c = test_ctx(&ps);
        let h = test_h(&c);
        let n = AspNotification {
            size: std::mem::size_of::<AspNotification>() as u32,
            kind: ASP_NOTIFY_WARNING,
            title: s("題"),
            body: s("本文"),
            app_name: s(""),
            icon_file: s(""),
            sound_file: s(""),
            duration_s: 3.0,
            sound_volume: 2.0,
            accent: 0x12_34_56,
        };
        unsafe {
            assert_eq!(host_notify(h, &n), ASP_OK);
            assert_eq!(host_notify(h, std::ptr::null()), ASP_ERR_INVALID);
            let small = AspNotification { size: 8, ..n };
            assert_eq!(host_notify(h, &small), ASP_ERR_INVALID);
            let outside = AspNotification { icon_file: s("C:\\x.png"), ..n };
            assert_eq!(host_notify(h, &outside), ASP_ERR_INVALID);
            let up = AspNotification { icon_file: s("..\\x.png"), ..n };
            assert_eq!(host_notify(h, &up), ASP_ERR_INVALID);
            assert_eq!(host_sound_play(h, s("notification"), 0.5), ASP_OK);
            assert_eq!(host_sound_play(h, s("no-such-file.wav"), 0.5), ASP_ERR_NOT_FOUND);
        }
        let notes = ps.take_notifications();
        assert_eq!(notes.len(), 1);
        // Too many in a second are refused.
        let mut busy = false;
        for _ in 0..20 {
            busy |= unsafe { host_notify(h, &n) } == ASP_ERR_BUSY;
        }
        assert!(busy);
        assert!(inside_folder("icons/a.png") && !inside_folder("/a.png") && !inside_folder("a.png:s"));
        let _ = ps.take_notifications();
        assert_eq!((notes[0].title.as_str(), notes[0].kind, notes[0].sound_volume), ("題", ASP_NOTIFY_WARNING, 1.0));
        assert_eq!(notes[0].accent, Some([0x12, 0x34, 0x56]));
        assert_eq!(ps.take_sounds(), [SoundRequest { plugin: "t".into(), name: "notification".into(), volume: 0.5 }]);
    }
}
