//! Finds a newer system on another disk and puts it into the place that is not in use. This part
//! is root. It takes only what we signed, and only what is newer. The loader checks it all again
//! at each start.
use os_update::{Check, Head, PAYLOAD, Place, SECTOR, Tries, places};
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
/// The window shows this in its own words.
pub const TOO_LARGE: &str = "it is too large for this disk";
const PIECE: usize = 1 << 20;

/// The disk with the system that runs now.
struct System {
    path: PathBuf,
    key: [u8; 32],
    used: Place,
    other: Place,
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
    let mut all = disks().into_iter().filter_map(|path| System::on(path, used, KEY?));
    all.next().filter(|_| all.next().is_none())
}

impl System {
    fn on(path: PathBuf, used: usize, key: [u8; 32]) -> Option<System> {
        let mut disk = File::open(&path).ok()?;
        let places = places(&sector(&mut disk, 0).ok()?)?;
        let head = Head::read(&sector(&mut disk, places.get(used)?.start).ok()?, &key)?;
        Some(System { path, key, used: places[used], other: places[1 - used], version: head.version })
    }

    fn can_change(&self) -> bool {
        let name = self.path.file_name().unwrap_or_default();
        fs::read_to_string(Path::new("/sys/block").join(name).join("ro")).is_ok_and(|t| t.trim() == "0")
    }

    /// This system works, so the loader keeps it.
    fn works(&self) -> io::Result<()> {
        let mut disk = OpenOptions::new().read(true).write(true).open(&self.path)?;
        let tries = Tries::read(&sector(&mut disk, self.used.start + 1)?);
        if tries.good { Ok(()) } else { put(&mut disk, self.used.start + 1, &Tries { good: true, ..tries }.sector()) }
    }

    /// A newer system on this disk. It is an error when the disk says so, but it is not true.
    fn newer(&self, path: &Path) -> Result<Option<Head>, &'static str> {
        let Ok(mut disk) = File::open(path) else { return Ok(None) };
        let Ok(first) = sector(&mut disk, 0) else { return Ok(None) };
        if !Head::claims(&first) {
            return Ok(None);
        }
        let head = Head::read(&first, &self.key).ok_or("nobody we trust made it")?;
        if head.version <= self.version {
            return Err("it is not newer");
        }
        if !self.other.holds(&head) {
            return Err(TOO_LARGE);
        }
        let mut own = File::open(&self.path).map_err(|_| "I can't read my own disk")?;
        let there = |own: &mut File, at| sector(own, at).unwrap_or([0; SECTOR]);
        if there(&mut own, self.other.start) == first && Tries::read(&there(&mut own, self.other.start + 1)).hopeless() {
            return Err("it did not work before");
        }
        copy(&mut disk, &head, |_| Ok(())).map_err(|_| "it is damaged")?;
        Ok(Some(head))
    }

    /// The old system stays in its place. A power cut in the middle leaves only the old one.
    fn install(&self, from: &Path, head: &Head) -> io::Result<()> {
        let mut source = File::open(from)?;
        let first = sector(&mut source, 0)?;
        if Head::read(&first, &self.key).as_ref() != Some(head) {
            return Err(io::Error::other("the disk is another one now"));
        }
        // Before anything is written: behind this place there is something else.
        if !self.other.holds(head) {
            return Err(io::Error::other(TOO_LARGE));
        }
        let mut disk = OpenOptions::new().read(true).write(true).open(&self.path)?;
        put(&mut disk, self.other.start, &[0; SECTOR])?;
        disk.seek(SeekFrom::Start(self.other.start * SECTOR as u64 + PAYLOAD as u64))?;
        copy(&mut source, head, |piece| disk.write_all(piece))?;
        put(&mut disk, self.other.start + 1, &Tries::default().sector())?;
        put(&mut disk, self.other.start, &first)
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
    println!("version: {}", system.version);
    if !system.can_change() {
        return;
    }
    let mut works = false;
    let mut known = Known::new();
    loop {
        if !works && Path::new(run).join(SHOWN).exists() {
            works = true;
            if let Err(e) = system.works() {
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
    system.install(&from, &head).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use os_update::KIND;

    /// Small places, so that the test is quick. Behind the second one there is something else.
    const ONE: Place = Place { start: 2048, size: 1024 };
    const TWO: Place = Place { start: 3072, size: 1024 };
    const END: usize = 8192;
    const ROOM: usize = 1024 * SECTOR - PAYLOAD;

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    /// An update file with so many bytes inside.
    fn system(version: u32, size: usize) -> Vec<u8> {
        let inside: Vec<u8> = (0..size).map(|n| (n % 251) as u8 + 1).collect();
        let head = Head::new(version, &inside, b"");
        let mut out = head.sector(&key().sign(&head.bytes()).to_bytes()).to_vec();
        out.resize(PAYLOAD, 0);
        out.extend(inside);
        out
    }

    /// A disk on which version 5 runs in the first place, and the file with an update.
    fn files(name: &str, update: &[u8]) -> (System, PathBuf, Vec<u8>) {
        let mut disk = vec![0xEE; END * SECTOR];
        disk[..SECTOR].fill(0);
        for (n, place) in [(1, ONE), (2, TWO)] {
            let at = 446 + 16 * n;
            disk[at + 4] = KIND;
            disk[at + 8..at + 12].copy_from_slice(&(place.start as u32).to_le_bytes());
            disk[at + 12..at + 16].copy_from_slice(&(place.size as u32).to_le_bytes());
        }
        disk[510..512].copy_from_slice(&[0x55, 0xAA]);
        let first = system(5, 100_000);
        disk[ONE.start as usize * SECTOR..][..first.len()].copy_from_slice(&first);
        let file = |what: &str| std::env::temp_dir().join(format!("mascot-{name}-{what}-{}", std::process::id()));
        fs::write(file("disk"), &disk).unwrap();
        fs::write(file("update"), update).unwrap();
        (System::on(file("disk"), 0, key().verifying_key().to_bytes()).unwrap(), file("update"), disk)
    }

    #[test]
    fn a_system_that_does_not_fit_is_refused_and_nothing_is_written() {
        // One byte too much, and so much that it would reach over everything behind its place.
        for size in [ROOM + 1, 4 * ROOM] {
            let update = system(6, size);
            let (own, from, before) = files("large", &update);
            assert_eq!(own.newer(&from), Err(TOO_LARGE));
            // Also when somebody forgets to ask first.
            let head = Head::read(update.first_chunk().unwrap(), &own.key).unwrap();
            assert_eq!(own.install(&from, &head).unwrap_err().to_string(), TOO_LARGE);
            assert!(fs::read(&own.path).unwrap() == before, "{size}: something was written");
            fs::remove_file(own.path).unwrap();
            fs::remove_file(from).unwrap();
        }
    }

    #[test]
    fn a_system_that_fits_exactly_changes_only_its_own_place() {
        let update = system(6, ROOM);
        let (own, from, mut wanted) = files("exact", &update);
        let head = own.newer(&from).unwrap().unwrap();
        own.install(&from, &head).unwrap();
        // The rest of the first 4096 bytes is not used, so it stays as it was.
        let place = &mut wanted[TWO.start as usize * SECTOR..];
        place[..SECTOR].copy_from_slice(&update[..SECTOR]);
        place[SECTOR..2 * SECTOR].copy_from_slice(&Tries::default().sector());
        place[PAYLOAD..PAYLOAD + ROOM].copy_from_slice(&update[PAYLOAD..]);
        assert!(fs::read(&own.path).unwrap() == wanted);
        fs::remove_file(own.path).unwrap();
        fs::remove_file(from).unwrap();
    }

    #[test]
    fn the_window_hears_of_the_newest_one_that_fits() {
        let known = |all: &[Result<Option<u32>, &'static str>]| all.iter().enumerate().map(|(n, k)| (PathBuf::from(n.to_string()), *k)).collect::<Known>();
        assert_eq!(news(&known(&[Ok(None), Err("it is damaged")])), None);
        assert_eq!(news(&known(&[Ok(Some(6)), Err(TOO_LARGE), Ok(Some(7))])).unwrap(), "7");
        assert_eq!(news(&known(&[Ok(None), Err(TOO_LARGE)])).unwrap(), TOO_LARGE);
    }
}
