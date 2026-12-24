//! Runs programs so that they can be stopped, with everything they started.
use std::process::Command;

#[cfg_attr(windows, path = "process/windows.rs")]
#[cfg_attr(target_os = "linux", path = "process/linux.rs")]
mod os;

pub use os::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    Exit(i32),
    Stopped,
    TimedOut,
}

/// Takes out what a child should not see. `secrets` also drops everything that looks like a key.
pub fn clean_env(cmd: &mut Command, secrets: bool) {
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_uppercase();
        let ours = n.starts_with("MASCOT") || n == "CLAUDECODE" || n.starts_with("CLAUDE_CODE_");
        let secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"].iter().any(|w| n.contains(w));
        if ours || (secrets && secret) {
            cmd.env_remove(&name);
        }
    }
}
