//! Finds a newer system on another disk and puts it into the place that is not in use. This part
//! is root. It takes only what we signed, and only what is newer. The loader checks it all again
//! at each start.
use crate::init::RUN;
use os_update::{Check, Head, PAYLOAD, SECTOR, Tries, places};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const KEY: Option<[u8; 32]> = os_update::key(option_env!("MASCOT_KEY"));
/// The window reads here which newer system there is. It can't write here: a link that leads root
/// to another file would be dangerous.
pub const OFFER: &str = "/run/update";
/// In the window's own folder. It says that the board is on.
pub const SHOWN: &str = "shown";
const PIECE: usize = 1 << 20;

/// The disk with the system that runs now.
struct System {
    path: PathBuf,
    /// In sectors.
    used: u64,
    other: u64,
    version: u32,
}

fn sector(disk: &mut File, at: u64) -> io::Result<[u8; SECTOR]> {
    let mut out = [0; SECTOR];
    disk.seek(SeekFrom::Start(at * SECTOR as u64))?;
    disk.read_exact(&mut out)?;
    Ok(out)
}

fn put(disk: &mut File, at: u64, data: &[u8; SECTOR]) -> io::Result<()> {
    disk.seek(SeekFrom::Start(at * SECTOR as u64))?;
    disk.write_all(data)?;
    disk.sync_all()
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
        let mut disk = File::open(&path).ok()?;
        let places = places(&sector(&mut disk, 0).ok()?)?;
        let head = Head::read(&sector(&mut disk, *places.get(used)?).ok()?, &KEY?)?;
        Some(System { path, used: places[used], other: places[1 - used], version: head.version })
    });
    all.next().filter(|_| all.next().is_none())
}

impl System {
    fn can_change(&self) -> bool {
        let name = self.path.file_name().unwrap_or_default();
        fs::read_to_string(Path::new("/sys/block").join(name).join("ro")).is_ok_and(|t| t.trim() == "0")
    }

    /// This system works, so the loader keeps it.
    fn works(&self) -> io::Result<()> {
        let mut disk = OpenOptions::new().read(true).write(true).open(&self.path)?;
        let tries = Tries::read(&sector(&mut disk, self.used + 1)?);
        if tries.good { Ok(()) } else { put(&mut disk, self.used + 1, &Tries { good: true, ..tries }.sector()) }
    }

    /// A newer system on this disk. It is an error when the disk says so, but it is not true.
    fn newer(&self, path: &Path) -> Result<Option<Head>, &'static str> {
        let Ok(mut disk) = File::open(path) else { return Ok(None) };
        let Ok(first) = sector(&mut disk, 0) else { return Ok(None) };
        if !Head::claims(&first) {
            return Ok(None);
        }
        let head = KEY.and_then(|key| Head::read(&first, &key)).ok_or("nobody we trust made it")?;
        if head.version <= self.version {
            return Err("it is not newer");
        }
        let mut own = File::open(&self.path).map_err(|_| "I can't read my own disk")?;
        let there = |own: &mut File, at| sector(own, at).unwrap_or([0; SECTOR]);
        if there(&mut own, self.other) == first && Tries::read(&there(&mut own, self.other + 1)).hopeless() {
            return Err("it did not work before");
        }
        copy(&mut disk, &head, |_| Ok(())).map_err(|_| "it is damaged")?;
        Ok(Some(head))
    }

    /// The old system stays in its place. A power cut in the middle leaves only the old one.
    fn install(&self, from: &Path, head: &Head) -> io::Result<()> {
        let mut source = File::open(from)?;
        let first = sector(&mut source, 0)?;
        if KEY.and_then(|key| Head::read(&first, &key)).as_ref() != Some(head) {
            return Err(io::Error::other("the disk is another one now"));
        }
        let mut disk = OpenOptions::new().read(true).write(true).open(&self.path)?;
        put(&mut disk, self.other, &[0; SECTOR])?;
        disk.seek(SeekFrom::Start(self.other * SECTOR as u64 + PAYLOAD as u64))?;
        copy(&mut source, head, |piece| disk.write_all(piece))?;
        put(&mut disk, self.other + 1, &Tries::default().sector())?;
        put(&mut disk, self.other, &first)
    }
}

/// Reads the whole system and gives each piece on. It is an error when it is not the signed one.
fn copy(from: &mut File, head: &Head, mut to: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    from.seek(SeekFrom::Start(PAYLOAD as u64))?;
    let (mut check, mut piece) = (Check::new(), vec![0; PIECE]);
    let mut left = head.size() as usize;
    while left > 0 {
        let now = left.min(PIECE);
        from.read_exact(&mut piece[..now])?;
        check.take(&piece[..now]);
        to(&piece[..now])?;
        left -= now;
    }
    if check.is(head) { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
}

/// Never ends. Tells the loader that this system works, and the window when there is a newer one.
pub fn watch() {
    let Some(system) = running() else { return println!("update: this disk has no place for one") };
    println!("version: {}", system.version);
    if !system.can_change() {
        return;
    }
    let mut works = false;
    // What we know about each other disk.
    let mut known: HashMap<PathBuf, Option<u32>> = HashMap::new();
    loop {
        if !works && Path::new(RUN).join(SHOWN).exists() {
            works = true;
            if let Err(e) = system.works() {
                println!("update: {e}");
            }
        }
        let now: Vec<_> = disks().into_iter().filter(|d| *d != system.path).collect();
        let before = known.values().flatten().max().copied();
        known.retain(|d, _| now.contains(d));
        for d in now {
            known.entry(d.clone()).or_insert_with(|| match system.newer(&d) {
                Ok(head) => head.map(|h| h.version),
                Err(why) => {
                    println!("update: refused, {why}");
                    None
                }
            });
        }
        let offer = known.values().flatten().max().copied();
        if offer != before {
            println!("update: {}", offer.map_or("none".into(), |v| format!("there is {v}")));
            let _ = match offer {
                Some(v) => fs::write(OFFER, v.to_string()),
                None => fs::remove_file(OFFER),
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
    system.install(&from, &head).map_err(|e| e.to_string())
}
