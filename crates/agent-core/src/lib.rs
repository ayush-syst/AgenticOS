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
/// The lock files stay, because an open window still holds one.
pub fn erase(home: &std::path::Path) -> Result<(), String> {
    let mut left = vec![home.join("audit.log"), home.join("chrome")];
    for name in ["policy", "wallet", "tasks", "memory", "model", "audit-head", "session"] {
        left.extend(["bin", "bak", "new"].map(|ext| home.join(format!("{name}.{ext}"))));
    }
    let start = std::time::Instant::now();
    loop {
        left.retain(|p| {
            let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            p.exists()
        });
        let Some(p) = left.first() else { return Ok(()) };
        // Chrome needs a moment to end and let go of its files.
        if start.elapsed() > std::time::Duration::from_secs(10) {
            return Err(format!("I could not delete all of it. Please delete {} yourself.", p.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// True after the user quit, so the window closes too and does not start the service again.
pub fn ended_on_purpose(home: &std::path::Path) -> bool {
    storage::Vault::at(home).load::<(u16, String)>("session").is_ok_and(|s| s.is_some_and(|s| s.0 == 0))
}

/// Call before starting the service, so an old session is not taken for the new one.
pub fn forget_session(home: &std::path::Path) {
    storage::Vault::at(home).delete("session");
}

/// The folder the agent may use from the start.
pub fn work_folder() -> PathBuf {
    std::env::var_os("MASCOT_FOLDER")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_else(|| "C:\\".into()).join("Mascot"))
}

#[cfg(test)]
mod tests {
    #[cfg(windows)] // only Windows keeps an open file from being deleted
    #[test]
    fn erase_waits_for_chrome_and_keeps_the_window_lock() {
        use super::erase;
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("data");
        storage::Vault::open(&home).unwrap().save("memory", &"tea").unwrap();
        std::fs::write(home.join("window.lock"), "").unwrap();
        std::fs::create_dir(home.join("chrome")).unwrap();
        let held = std::fs::OpenOptions::new().create(true).truncate(true).write(true).share_mode(0).open(home.join("chrome/Cookies")).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            drop(held); // Chrome has ended now
        });
        erase(&home).unwrap();
        assert!(!home.join("chrome").exists() && !home.join("memory.bin").exists());
        assert!(home.join("window.lock").exists(), "an open window still holds it");
    }
}
