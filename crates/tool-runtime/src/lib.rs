//! The agent's hands. Every tool needs a [`policy_engine::Permit`] and does only what it says.
pub mod apps;
pub mod browser;
pub mod files;
pub mod shop;
pub mod system;
pub mod wiki;

/// For Windows calls: UTF-16 with a 0 at the end.
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

const WRONG_PERMIT: &str = "This permit is for something else.";
