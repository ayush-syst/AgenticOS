//! The same tools on the appliance. It has our program only: no other app, and no browser yet.
use crate::system::Battery;
use std::ffi::OsStr;
use std::fs;
use std::io::{PipeReader, PipeWriter};
use std::path::{Path, PathBuf};

pub fn start(name: &str, _: &OsStr, _: Option<&str>) -> Result<(), String> {
    Err(format!("I can't open {name}. This system has no other apps yet."))
}

pub fn installed() -> Vec<(String, String)> {
    vec![]
}

pub fn browsers() -> Vec<PathBuf> {
    vec![]
}

pub fn start_chrome(_: &Path, _: &[String]) -> Result<(PipeWriter, PipeReader, Box<dyn Send>), String> {
    Err("This system has no Chrome yet.".into())
}

const BIN: &str = "Recycle Bin";

/// Moves a file or folder into a folder called "Recycle Bin" next to it.
pub fn recycle(path: &Path) -> Result<(), String> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return Err("I can't delete that.".into()) };
    if path.components().any(|c| c.as_os_str() == BIN) {
        return Err(format!("{} is already in the {BIN}.", path.display()));
    }
    let bin = dir.join(BIN);
    let go = || {
        fs::create_dir_all(&bin)?;
        // An older file with this name stays: this one becomes "name 2", "name 3" ...
        let name = name.to_string_lossy();
        let to = (1..).map(|n| bin.join(if n == 1 { name.to_string() } else { format!("{name} {n}") })).find(|p| p.symlink_metadata().is_err());
        fs::rename(path, to.expect("endless"))
    };
    go().map_err(|e| format!("I could not move {} to the {BIN}: {e}", path.display()))
}

/// True when everything in this folder is gone after the power goes off.
pub fn in_memory_only(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return false };
    // SAFETY: the path ends with 0, and the call fills a struct of its own type.
    let kind = unsafe {
        let mut s: libc::statfs = std::mem::zeroed();
        if libc::statfs(folder.as_ptr(), &mut s) == 0 { s.f_type as i64 } else { 0 }
    };
    const TMPFS: i64 = 0x0102_1994;
    const RAMFS: i64 = 0x8584_58F6;
    kind == TMPFS || kind == RAMFS
}

/// True when there is a way to every address. "00000000" is all of them.
pub fn online() -> bool {
    fs::read_to_string("/proc/net/route").is_ok_and(|t| t.lines().any(|l| l.split_whitespace().nth(1) == Some("00000000")))
}

fn read(p: PathBuf) -> String {
    fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

fn list(dir: &str) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// The battery of this computer. The one in a mouse has the scope "Device" and does not count.
pub fn battery() -> Option<Battery> {
    battery_in("/sys/class/power_supply")
}

/// Some laptops have two. The fuller one counts, because the computer runs until both are empty.
fn battery_in(dir: &str) -> Option<Battery> {
    let own = list(dir).into_iter().filter(|p| read(p.join("type")) == "Battery" && read(p.join("scope")) != "Device");
    let all = own.filter_map(|p| Some(Battery { percent: read(p.join("capacity")).parse().ok()?, plugged: read(p.join("status")) != "Discharging" }));
    all.reduce(|a, b| Battery { percent: a.percent.max(b.percent), plugged: a.plugged && b.plugged })
}

/// Battery, storage, memory, network and running programs, one per line.
pub fn info() -> Vec<String> {
    let gb = |b: u64| format!("{:.1} GB", b as f64 / 1e9);
    let mut out = vec![match battery() {
        Some(b) => format!("Battery: {}%, {}", b.percent, if b.plugged { "plugged in" } else { "on battery" }),
        None => "Battery: none found".into(),
    }];
    // Where the user's files are. That is the data disk, if there is one.
    let home = std::env::home_dir().unwrap_or_else(|| "/".into());
    let path = std::ffi::CString::new(home.to_string_lossy().as_bytes()).unwrap_or_default();
    // SAFETY: the path ends with 0, and the call fills a struct of its own type.
    let disk = unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut s) == 0).then_some(s)
    };
    if let Some(s) = disk {
        let kind = if in_memory_only(&home) { "in memory only" } else { "on the encrypted disk" };
        out.push(format!("Storage: {} free of {}, {kind}", gb(s.f_bavail * s.f_frsize), gb(s.f_blocks * s.f_frsize)));
    }
    let memory = read("/proc/meminfo".into());
    let kb = |name: &str| memory.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix(" kB")?.parse::<u64>().ok());
    if let (Some(all), Some(free)) = (kb("MemTotal:"), kb("MemAvailable:")) {
        out.push(format!("Memory: {}% in use of {}", 100 - free * 100 / all.max(1), gb(all * 1000)));
    }
    out.push(format!("Network: {}", if online() { "connected" } else { "not connected" }));
    // Each running program is a folder with a number. The kernel's own helpers have no command line.
    let number = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().parse::<u32>().is_ok());
    out.push(format!("Running programs: {}", list("/proc").into_iter().filter(|p| number(p) && !read(p.join("cmdline")).is_empty()).count()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_batteries_count_as_one_and_a_mouse_has_none() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().to_str().unwrap();
        assert_eq!(battery_in(dir), None);
        let make = |name: &str, facts: &[(&str, &str)]| {
            fs::create_dir(t.path().join(name)).unwrap();
            facts.iter().for_each(|(f, text)| fs::write(t.path().join(name).join(f), format!("{text}\n")).unwrap());
        };
        make("AC", &[("type", "Mains"), ("online", "0")]);
        make("mouse", &[("type", "Battery"), ("scope", "Device"), ("capacity", "99"), ("status", "Discharging")]);
        make("BAT0", &[("type", "Battery"), ("capacity", "3"), ("status", "Discharging")]);
        assert_eq!(battery_in(dir), Some(Battery { percent: 3, plugged: false }));
        make("BAT1", &[("type", "Battery"), ("capacity", "90"), ("status", "Unknown")]);
        assert_eq!(battery_in(dir), Some(Battery { percent: 90, plugged: false }));
        make("BAT2", &[("type", "Battery"), ("capacity", "")]);
        assert_eq!(battery_in(dir), Some(Battery { percent: 90, plugged: false }), "one that says nothing");
    }

    #[test]
    fn deleted_things_can_be_found_again() {
        let t = tempfile::tempdir().unwrap();
        for text in ["one", "two"] {
            fs::write(t.path().join("a.txt"), text).unwrap();
            recycle(&t.path().join("a.txt")).unwrap();
        }
        assert!(!t.path().join("a.txt").exists());
        assert_eq!(fs::read_to_string(t.path().join(BIN).join("a.txt")).unwrap(), "one");
        assert_eq!(fs::read_to_string(t.path().join(BIN).join("a.txt 2")).unwrap(), "two");
        assert!(recycle(&t.path().join(BIN).join("a.txt")).is_err(), "nothing is lost for good");
    }
}
