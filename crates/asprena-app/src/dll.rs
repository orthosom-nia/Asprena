//! A loaded DLL: LoadLibraryExW, GetProcAddress, FreeLibrary when dropped.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use windows::core::{HSTRING, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_FLAGS};

/// The module, and whether `Drop` leaves it alone ([`Dll::keep_loaded`] or already unloaded).
pub struct Dll(HMODULE, bool);

// A module handle can be used and freed from any thread.
unsafe impl Send for Dll {}
unsafe impl Sync for Dll {}

impl Dll {
    /// Loads `path` with `flags` (LOAD_LIBRARY_SEARCH_* and so on; 0 for the default
    /// search). No "missing DLL" box is shown while loading.
    ///
    /// # Safety
    /// The DLL's own start-up code runs.
    pub unsafe fn load(path: &Path, flags: u32) -> Result<Self> {
        let mut old = 0u32;
        let set = SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut old as *mut u32 as *mut THREAD_ERROR_MODE)).is_ok();
        let r = LoadLibraryExW(&HSTRING::from(path.as_os_str()), None, LOAD_LIBRARY_FLAGS(flags));
        if set {
            let _ = SetThreadErrorMode(THREAD_ERROR_MODE(old), None);
        }
        Ok(Self(r.with_context(|| format!("loading {}", path.display()))?, false))
    }

    /// Not unloaded when dropped: at exit, where unloading gains nothing and a thread the
    /// DLL left running would crash in the unloaded code.
    pub fn keep_loaded(&mut self) {
        self.1 = true;
    }

    /// Unloads the DLL now unless [`Self::keep_loaded`] was called (or it was already
    /// unloaded). Returns `true` when `FreeLibrary` ran.
    pub fn unload(&mut self) -> bool {
        if self.1 {
            return false;
        }
        self.1 = true;
        unsafe {
            let _ = FreeLibrary(self.0);
        }
        true
    }

    pub fn handle(&self) -> usize {
        self.0 .0 as usize
    }

    /// The exported function `name` (ending in a NUL) as `T`.
    ///
    /// # Safety
    /// `T` must be the function pointer type the export really has.
    pub unsafe fn get<T: Copy>(&self, name: &[u8]) -> Result<T> {
        const { assert!(std::mem::size_of::<T>() == std::mem::size_of::<usize>()) };
        if name.last() != Some(&0) {
            return Err(anyhow!("symbol name without NUL"));
        }
        let f = GetProcAddress(self.0, PCSTR(name.as_ptr()))
            .ok_or_else(|| anyhow!("{} is not exported", String::from_utf8_lossy(&name[..name.len() - 1])))?;
        Ok(std::mem::transmute_copy(&f))
    }
}

impl Drop for Dll {
    fn drop(&mut self) {
        self.unload();
    }
}
