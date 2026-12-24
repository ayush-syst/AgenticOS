//! Hearing and speaking. No sound and no text leaves this computer.
#[cfg(windows)]
mod ears;
#[cfg(windows)]
mod mic;
#[cfg(windows)]
mod old;
// Windows uses the maker's own library for the same model. The tests compare the two.
#[cfg(any(target_os = "linux", test))]
mod model;
#[cfg(any(target_os = "linux", test))]
mod own;
#[cfg(any(target_os = "linux", test))]
mod read;
mod sound;
#[cfg(any(target_os = "linux", test))]
mod speech;
mod words;

#[cfg_attr(windows, path = "os_windows.rs")]
#[cfg_attr(target_os = "linux", path = "os_linux.rs")]
mod os;

#[cfg(windows)]
pub use ears::FILES;
pub use os::{READY, listen, speak};

/// What the window shows while the user talks.
#[derive(Debug, Clone, Default)]
pub struct Live {
    /// The microphone is on.
    pub ready: bool,
    pub words: String,
    /// From 0 (silent) to 1 (loud).
    pub level: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    pub words: String,
    /// What the user can do about bad sound.
    pub advice: Option<String>,
}

#[cfg(all(test, windows))]
mod tests;
