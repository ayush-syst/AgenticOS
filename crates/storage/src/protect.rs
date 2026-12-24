//! Locks the agent's data. Each system does that its own way.
#[cfg_attr(windows, path = "protect/windows.rs")]
#[cfg_attr(target_os = "linux", path = "protect/linux.rs")]
mod os;

pub use os::{decrypt, encrypt, set_label};

#[derive(Debug, Clone, Copy)]
pub enum Label {
    /// Boxed-in code can neither read nor write here.
    Private,
    /// What Windows does by itself: boxed-in code can read, not write.
    Normal,
    /// Boxed-in code can write here.
    Box,
}
