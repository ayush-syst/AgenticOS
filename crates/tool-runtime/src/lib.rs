//! The agent's hands. Every tool needs a [`policy_engine::Permit`] and does only what it says.
pub mod apps;
pub mod browser;
pub mod files;
#[cfg(any(target_os = "linux", test))]
pub mod reader;
pub mod shop;
pub mod system;
pub mod wiki;

/// The calls that differ between Windows and the appliance.
#[cfg_attr(windows, path = "os_windows.rs")]
#[cfg_attr(target_os = "linux", path = "os_linux.rs")]
mod os;
pub use os::online;

const WRONG_PERMIT: &str = "This permit is for something else.";
