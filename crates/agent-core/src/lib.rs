//! The manager. It understands the user, plans, asks, runs the steps, checks them and keeps
//! the record. AI models and coding workers are helpers that it calls, never the other way round.
pub mod agent;
pub mod client;
mod planner;
pub mod protocol;
pub mod router;
pub mod server;
pub mod skills;
mod task;

use std::path::PathBuf;

/// Where the agent keeps its own data.
pub fn data_folder() -> PathBuf {
    std::env::var_os("MASCOT_HOME").map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MascotOS")
    })
}

/// Deletes everything the agent keeps, and nothing else that may be in that folder.
pub fn erase(home: &std::path::Path) {
    let Ok(vault) = storage::Vault::open(home) else { return };
    for name in ["policy", "wallet", "tasks", "memory", "model", "audit-head", "session"] {
        vault.delete(name);
    }
    for file in ["audit.log", "service.lock", "window.lock"] {
        let _ = std::fs::remove_file(home.join(file));
    }
    let _ = std::fs::remove_dir_all(home.join("chrome"));
    let _ = std::fs::remove_dir(home); // only when empty
}

/// True after the user quit, so the window closes too and does not start the service again.
pub fn ended_on_purpose(home: &std::path::Path) -> bool {
    storage::Vault::open(home).and_then(|v| v.load::<(u16, String)>("session")).is_ok_and(|s| s.is_some_and(|s| s.0 == 0))
}

/// The folder the agent may use from the start.
pub fn work_folder() -> PathBuf {
    std::env::var_os("MASCOT_FOLDER")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_else(|| "C:\\".into()).join("Mascot"))
}
