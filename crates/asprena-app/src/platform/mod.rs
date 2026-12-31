#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::*;

#[cfg(not(windows))]
mod mock;
#[cfg(not(windows))]
pub use mock::*;
