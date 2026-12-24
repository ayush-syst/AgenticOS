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

/// The folder the agent may use from the start.
pub fn work_folder() -> PathBuf {
    std::env::var_os("MASCOT_FOLDER")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_else(|| "C:\\".into()).join("Mascot"))
}
