//! Standard plugin: a notification when someone joins or leaves the VRChat world the user is
//! in. All it does is read the log VRChat writes.

mod log;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use asprena_plugin::{abi::ASP_NOTIFY_INFO, Host, Plugin};

use log::{Change, World};

/// Seconds between two looks at the log, and at whether VRChat has begun a new one.
const LOOK: f64 = 1.0;
const LOOK_FOR_NEW: f64 = 10.0;
/// Read at most so much in one frame; the rest follows in the next ones.
const CHUNK: usize = 64 * 1024;

struct Vrchat {
    host: Host,
    folder: PathBuf,
    /// The newest log and its name.
    open: Option<(File, String)>,
    world: World,
    /// The start of a line that is not written to its end yet.
    rest: Vec<u8>,
    next_look: f64,
    next_folder: f64,
    join: bool,
    leave: bool,
}

impl Plugin for Vrchat {
    fn start(host: Host) -> Result<Self, String> {
        let home = std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?;
        let on = |key| host.setting(key).as_deref() != Some("false");
        let (join, leave) = (on("join"), on("leave"));
        let folder = PathBuf::from(home).join(r"AppData\LocalLow\VRChat\VRChat");
        let mut me = Self { host, folder, open: None, world: World::Unknown, rest: Vec::new(), next_look: 0.0, next_folder: 0.0, join, leave };
        me.open_newest();
        // What was logged before is old news.
        if let Some((file, _)) = &mut me.open {
            file.seek(SeekFrom::End(0)).map_err(|e| format!("VRChat's log: {e}"))?;
        }
        me.next_folder = me.host.time() + LOOK_FOR_NEW;
        Ok(me)
    }

    fn frame(&mut self, _dt: f64) {
        let now = self.host.time();
        if now < self.next_look {
            return;
        }
        if now >= self.next_folder {
            self.next_folder = now + LOOK_FOR_NEW;
            self.open_newest();
        }
        let (changes, more) = self.read();
        if !more {
            self.next_look = now + LOOK;
        }
        self.tell(&changes);
    }
}

impl Vrchat {
    /// Goes over to the newest log, from its start, if that is another one than now.
    fn open_newest(&mut self) {
        let Ok(files) = std::fs::read_dir(&self.folder) else { return };
        // Their names hold the time they were begun.
        let newest = files.flatten().filter_map(|f| f.file_name().into_string().ok()).filter(|n| n.starts_with("output_log_") && n.ends_with(".txt")).max();
        let Some(name) = newest.filter(|n| self.open.as_ref().is_none_or(|(_, now)| n > now)) else { return };
        if let Ok(file) = File::open(self.folder.join(&name)) {
            self.open = Some((file, name));
            self.world = World::Unknown;
            self.rest.clear();
        }
    }

    /// What is new in the log, and whether there may be more of it.
    fn read(&mut self) -> (Vec<Change>, bool) {
        let Some((file, _)) = &mut self.open else { return Default::default() };
        let before = self.rest.len();
        self.rest.resize(before + CHUNK, 0);
        let n = file.read(&mut self.rest[before..]).unwrap_or(0);
        self.rest.truncate(before + n);
        let mut changes = Vec::new();
        if let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') {
            for line in self.rest[..end].split(|b| *b == b'\n') {
                changes.extend(self.world.line(line));
            }
            self.rest.drain(..=end);
        } else if self.rest.len() > CHUNK {
            // No line that matters is this long.
            self.rest.clear();
        }
        (changes, n == CHUNK)
    }

    /// Everyone who came (or went) since the last look is in one notification.
    fn tell(&self, changes: &[Change]) {
        let ja = self.host.setting("host.language").as_deref() == Some("ja");
        for (on, joined, title) in [(self.join, true, if ja { "参加" } else { "Joined" }), (self.leave, false, if ja { "退出" } else { "Left" })] {
            let names: Vec<_> = changes.iter().filter(|c| c.joined == joined).map(|c| c.name.as_str()).collect();
            if on && !names.is_empty() {
                if let Err(e) = self.host.notify(ASP_NOTIFY_INFO, title, &names.join(", "), "VRChat", "", "", 0.0, 1.0, None) {
                    self.host.warn(&format!("notification not shown: {e}"));
                }
            }
        }
    }
}

asprena_plugin::export_plugin!(Vrchat);
