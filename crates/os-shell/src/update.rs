//! Finds a newer system on another disk and puts it into the place that is not in use. This part
//! is root. It takes only what we signed, and only what is newer (`os-update` has the rules). The
//! loader checks it all again at each start.
use os_update::{Broken, Disk, Head, SECTOR, TOO_LARGE};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const KEY: Option<[u8; 32]> = os_update::key(option_env!("MASCOT_KEY"));
/// The window reads here which newer system there is. It can't write here: a link that leads root
/// to another file would be dangerous.
pub const OFFER: &str = "/run/update";
/// In the window's own folder. It says that the board is on.
pub const SHOWN: &str = "shown";
const PIECE: usize = 1 << 20;

struct Real(File);

impl Real {
    fn open(path: &Path, write: bool) -> Option<Real> {
        OpenOptions::new().read(true).write(write).open(path).ok().map(Real)
    }

    fn go(&mut self, at: u64) -> Result<&mut File, Broken> {
        self.0.seek(SeekFrom::Start(at * SECTOR as u64)).map(|_| &mut self.0).map_err(|_| Broken)
    }
}

impl Disk for Real {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Broken> {
        self.go(at)?.read_exact(to).map_err(|_| Broken)
    }

    fn write(&mut self, at: u64, data: &[u8]) -> Result<(), Broken> {
        self.go(at)?.write_all(data).map_err(|_| Broken)
    }

    fn keep(&mut self) -> Result<(), Broken> {
        self.0.sync_all().map_err(|_| Broken)
    }
}

/// The disk with the system that runs now.
struct System {
    path: PathBuf,
    is: os_update::System,
}

fn disks() -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir("/sys/block").into_iter().flatten().flatten().map(|d| Path::new("/dev").join(d.file_name())).collect();
    all.sort();
    all
}

/// `None`: the loader said nothing, or there are two such disks. Then nothing is ever written.
fn running() -> Option<System> {
    let line = fs::read_to_string("/proc/cmdline").ok()?;
    let used: usize = line.split_whitespace().find_map(|w| w.strip_prefix("mascot.place="))?.parse().ok()?;
    let mut all = disks().into_iter().filter_map(|path| {
        let is = os_update::System::on(&mut Real::open(&path, false)?, used, false, KEY?)?;
        Some(System { path, is })
    });
    all.next().filter(|_| all.next().is_none())
}

impl System {
    fn can_change(&self) -> bool {
        let name = self.path.file_name().unwrap_or_default();
        fs::read_to_string(Path::new("/sys/block").join(name).join("ro")).is_ok_and(|t| t.trim() == "0")
    }

    fn own(&self, write: bool) -> Result<Real, &'static str> {
        Real::open(&self.path, write).ok_or("I can't open my own disk")
    }

    fn newer(&self, path: &Path) -> Result<Option<Head>, &'static str> {
        let Some(mut from) = Real::open(path, false) else { return Ok(None) };
        self.is.newer(&mut self.own(false)?, &mut from, &mut vec![0; PIECE])
    }
}

/// What we know about each other disk: the version of a newer system there, or why we refuse it.
type Known = HashMap<PathBuf, Result<Option<u32>, &'static str>>;

/// What the window reads: the newest version that fits, or else that one is too large.
fn news(known: &Known) -> Option<String> {
    let newest = known.values().flatten().flatten().max().map(u32::to_string);
    newest.or_else(|| known.values().any(|k| *k == Err(TOO_LARGE)).then(|| TOO_LARGE.into()))
}

/// Never ends. Tells the loader that this system works, and the window when there is a newer one.
/// `run` is the window's own folder.
pub fn watch(run: &str) {
    let Some(system) = running() else { return println!("update: this disk has no place for one") };
    println!("version: {}", system.is.version());
    if !system.can_change() {
        return;
    }
    let mut works = false;
    let mut known = Known::new();
    loop {
        if !works && Path::new(run).join(SHOWN).exists() {
            works = true;
            if let Err(e) = system.own(true).and_then(|mut own| Ok(system.is.works(&mut own)?)) {
                println!("update: {e}");
            }
        }
        let now: Vec<_> = disks().into_iter().filter(|d| *d != system.path).collect();
        let before = news(&known);
        known.retain(|d, _| now.contains(d));
        for d in now {
            known.entry(d.clone()).or_insert_with(|| {
                let found = system.newer(&d).map(|head| head.map(|h| h.version));
                found.inspect_err(|why| println!("update: refused, {why}"))
            });
        }
        let now = news(&known);
        if now != before {
            let _ = match now {
                Some(text) => {
                    if text != TOO_LARGE {
                        println!("update: there is {text}");
                    }
                    fs::write(OFFER, text)
                }
                None => {
                    println!("update: none");
                    fs::remove_file(OFFER)
                }
            };
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Puts the newest system that is there into the other place.
pub fn install() -> Result<(), String> {
    let system = running().filter(System::can_change).ok_or("this disk has no place for one")?;
    let all = disks().into_iter().filter(|d| *d != system.path).filter_map(|d| system.newer(&d).ok().flatten().map(|h| (d, h)));
    let (from, head) = all.max_by_key(|(_, h)| h.version).ok_or("it is not there any more")?;
    let mut from = Real::open(&from, false).ok_or("it is not there any more")?;
    Ok(system.is.install(&mut system.own(true)?, &mut from, &head, &mut vec![0; PIECE])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_hears_of_the_newest_one_that_fits() {
        let known = |all: &[Result<Option<u32>, &'static str>]| all.iter().enumerate().map(|(n, k)| (PathBuf::from(n.to_string()), *k)).collect::<Known>();
        assert_eq!(news(&known(&[Ok(None), Err("it is damaged")])), None);
        assert_eq!(news(&known(&[Ok(Some(6)), Err(TOO_LARGE), Ok(Some(7))])).unwrap(), "7");
        assert_eq!(news(&known(&[Ok(None), Err(TOO_LARGE)])).unwrap(), TOO_LARGE);
    }
}
