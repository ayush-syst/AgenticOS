//! How the window finds the running service: the port, and a secret word that the service wants to
//! hear first. Port 0 means that the user ended the service on purpose.
//!
//! On Windows both programs belong to the same user, so it is an encrypted file in the agent's
//! data. On the appliance they are different users, and the window can't look into that data
//! (DECISIONS.md, 27). There it is a plain file in a folder in memory that only these two can open.
//! The service writes, and the window only reads.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use storage::Vault;

type Session = (u16, String);

/// The appliance's folder for this. The first process makes it.
pub const MEETING: &str = "MASCOT_MEETING";

fn meeting() -> Option<PathBuf> {
    std::env::var_os(MEETING).map(PathBuf::from)
}

/// True on the appliance: its first process starts the service, and not the window.
pub fn others_start_it() -> bool {
    meeting().is_some()
}

pub fn save(vault: &Vault, port: u16, token: &str) -> Result<(), String> {
    let Some(dir) = meeting() else { return vault.save("session", &(port, token)) };
    let _ = fs::remove_file(dir.join("trouble"));
    // The window never sees half of it.
    let (new, file) = (dir.join("session.new"), dir.join("session"));
    let text = serde_json::to_string(&(port, token)).map_err(|e| e.to_string())?;
    fs::write(&new, text).and_then(|()| fs::rename(&new, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn load(home: &Path) -> Result<Option<Session>, String> {
    if !others_start_it() {
        return Vault::at(home).load("session");
    }
    read("session").map(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).transpose()
}

/// Why the service can't start, for the window. Only on the appliance. On Windows the window
/// started it and hears it from there.
pub fn complain(why: &str) {
    if let Some(dir) = meeting() {
        let _ = fs::write(dir.join("trouble"), why);
    }
}

pub fn trouble() -> Option<String> {
    read("trouble")
}

/// The window may use the microphone and the keyboard, and the service must not. So the window
/// follows no link from here to another place, and nothing here can make it wait.
fn read(name: &str) -> Option<String> {
    let mut how = fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = how.open(meeting()?.join(name)).ok()?;
    let mut text = String::new();
    file.metadata().is_ok_and(|m| m.is_file()).then_some(())?;
    file.take(4096).read_to_string(&mut text).ok()?;
    Some(text)
}
