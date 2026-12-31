//! A small log file in the install folder's `logs`
//! (`C:\Program Files\Asprena UAC\logs\<name>.log`), which only SYSTEM and
//! administrators can write. The file is opened without following links and
//! emptied when it grows past 512 KB.

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};

static FILE: Mutex<Option<File>> = Mutex::new(None);

const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const MAX_BYTES: u64 = 512 * 1024;

/// `<folder of this exe>\logs`.
pub fn dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("logs"))
}

fn open_file(name: &str) -> Option<File> {
    let dir = dir()?;
    // The folder is made when the helper is installed (uac_setup.rs); it must be a plain folder.
    let m = std::fs::symlink_metadata(&dir).ok()?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join(format!("{name}.log")))
        .ok()?;
    let m = f.metadata().ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info) }.ok()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1 {
        return None;
    }
    if m.len() > MAX_BYTES {
        f.set_len(0).ok()?;
    }
    f.seek(SeekFrom::End(0)).ok()?;
    Some(f)
}

pub fn open(name: &str) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = open_file(name);
}

pub fn line(msg: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let text = format!("{}.{:03} [{}] {msg}\r\n", now.as_secs(), now.subsec_millis(), std::process::id());
    let mut g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = g.as_mut() {
        if f.metadata().map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
            let _ = f.set_len(0);
        }
        let _ = f.seek(SeekFrom::End(0));
        let _ = f.write_all(text.as_bytes());
    }
}

macro_rules! info {
    ($($t:tt)*) => { $crate::log::line(&format!($($t)*)) };
}
pub(crate) use info;
