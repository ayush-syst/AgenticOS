//! How our system lies on a disk, for everyone who builds, starts or replaces it. There are two
//! places for it. An update goes to the place that is not in use, so the old one stays until the
//! new one works. An update file looks the same as one place.
//!
//! A place holds: the head (one sector, signed), the tries (one sector, not signed), and from
//! `PAYLOAD` on the kernel and then the first files (initrd).
#![cfg_attr(not(test), no_std)]
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha512};

pub const SECTOR: usize = 512;
/// The size of one place on a new disk. Older disks have places of 128 MB, so whoever writes or
/// starts a system asks the place on the real disk, see `Place::holds`.
pub const PLACE: u64 = 256 << 20;
pub const PAYLOAD: usize = 4096;
/// The kind of our two places in the disk's list of partitions: "no file system".
pub const KIND: u8 = 0xDA;
/// So many starts without success, and the loader takes the other place.
const TRIES: u8 = 3;

/// The key from the builder's `MASCOT_KEY`. Only what it signed is our system. `None`: the builder
/// gave no key, so nothing is.
pub const fn key(text: Option<&str>) -> Option<[u8; 32]> {
    let Some(text) = text else { return None };
    let (text, mut out, mut n) = (text.as_bytes(), [0; 32], 0);
    assert!(text.len() == 64, "MASCOT_KEY needs 64 signs");
    while n < 64 {
        let digit = match text[n] {
            c @ b'0'..=b'9' => c - b'0',
            c @ b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("MASCOT_KEY needs 0 to 9 and a to f"),
        };
        out[n / 2] = out[n / 2] << 4 | digit;
        n += 1;
    }
    Some(out)
}

const MARK: &[u8; 16] = b"MASCOT SYSTEM 1\n";
const NAMED: usize = 16 + 12 + 64;

/// What the signature covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    /// The time when it was made, in seconds since 1970. A larger one is newer.
    pub version: u32,
    pub kernel: u32,
    pub files: u32,
    hash: [u8; 64],
}

impl Head {
    pub fn new(version: u32, kernel: &[u8], files: &[u8]) -> Head {
        let hash = Sha512::new().chain_update(kernel).chain_update(files).finalize().into();
        Head { version, kernel: kernel.len() as u32, files: files.len() as u32, hash }
    }

    /// The bytes to sign.
    pub fn bytes(&self) -> [u8; NAMED] {
        let mut out = [0; NAMED];
        out[..16].copy_from_slice(MARK);
        for (to, n) in out[16..28].as_chunks_mut::<4>().0.iter_mut().zip([self.version, self.kernel, self.files]) {
            *to = n.to_le_bytes();
        }
        out[28..].copy_from_slice(&self.hash);
        out
    }

    pub fn sector(&self, signature: &[u8; 64]) -> [u8; SECTOR] {
        let mut out = [0; SECTOR];
        out[..NAMED].copy_from_slice(&self.bytes());
        out[NAMED..NAMED + 64].copy_from_slice(signature);
        out
    }

    /// It says that it is a system of ours. That alone means nothing.
    pub fn claims(sector: &[u8; SECTOR]) -> bool {
        sector.starts_with(MARK)
    }

    /// `None`: this is no system, or somebody else made it.
    pub fn read(sector: &[u8; SECTOR], key: &[u8; 32]) -> Option<Head> {
        let (named, rest) = sector.split_first_chunk::<NAMED>()?;
        let signature = Signature::from_bytes(rest.first_chunk()?);
        if !named.starts_with(MARK) {
            return None;
        }
        VerifyingKey::from_bytes(key).ok()?.verify_strict(named, &signature).ok()?;
        let number = |at: usize| u32::from_le_bytes([named[at], named[at + 1], named[at + 2], named[at + 3]]);
        Some(Head { version: number(16), kernel: number(20), files: number(24), hash: *named.last_chunk()? })
    }

    /// Of the kernel and the files together.
    pub fn size(&self) -> u64 {
        u64::from(self.kernel) + u64::from(self.files)
    }
}

/// Reads the payload in pieces and says at the end if it is the signed one.
pub struct Check(Sha512);

impl Check {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Check {
        Check(Sha512::new())
    }

    pub fn take(&mut self, piece: &[u8]) {
        self.0.update(piece);
    }

    pub fn is(self, head: &Head) -> bool {
        self.0.finalize()[..] == head.hash
    }
}

/// How the last starts went. Nobody signs this, because it changes at each start. A wrong one can
/// only choose between two systems that are both signed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tries {
    pub count: u8,
    /// This system showed the board once.
    pub good: bool,
}

impl Tries {
    pub fn read(sector: &[u8]) -> Tries {
        match sector {
            [b'T', b'R', b'Y', count, good, ..] => Tries { count: *count, good: *good == 1 },
            _ => Tries::default(),
        }
    }

    pub fn sector(self) -> [u8; SECTOR] {
        let mut out = [0; SECTOR];
        out[..5].copy_from_slice(&[b'T', b'R', b'Y', self.count, u8::from(self.good)]);
        out
    }

    /// It got its chances and never showed the board.
    pub fn hopeless(self) -> bool {
        !self.good && self.count >= TRIES
    }
}

/// Which place starts first, and which one if that does not work. The newest one, but not one that
/// failed before.
pub fn order(places: [Option<(u32, Tries)>; 2]) -> [Option<usize>; 2] {
    let rank = |n: usize| places[n].map(|(version, tries)| (!tries.hopeless(), version));
    let first = usize::from(rank(1) > rank(0));
    [first, 1 - first].map(|n| places[n].map(|_| n))
}

/// A place for a system on a disk, in sectors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub start: u64,
    pub size: u64,
}

impl Place {
    /// Nothing larger may be written here, because the next place begins right behind this one.
    pub fn holds(&self, head: &Head) -> bool {
        PAYLOAD as u64 + head.size() <= self.size * SECTOR as u64
    }
}

/// The two places, from the first sector of a disk. `None`: this is not a disk that our image
/// builder made.
pub fn places(first: &[u8; SECTOR]) -> Option<[Place; 2]> {
    if first[510..] != [0x55, 0xAA] {
        return None;
    }
    let number = |at: usize| u32::from_le_bytes([first[at], first[at + 1], first[at + 2], first[at + 3]]);
    let place = |n: usize| {
        let at = 446 + 16 * n;
        (first[at + 4] == KIND).then(|| Place { start: number(at + 8).into(), size: number(at + 12).into() })
    };
    let (one, two) = (place(1)?, place(2)?);
    let apart = one.start > 0 && one.size > 0 && two.size > 0 && one.start + one.size <= two.start;
    apart.then_some([one, two])
}

/// The first bytes of a system disk with our own kernel. The ones with Linux don't have it. The data
/// disks are different, so nobody may put one system in the place of the other.
pub const CORE: &[u8; 16] = b"MASCOT CORE    \n";
/// The first bytes of a recovery disk. Nobody signs them. They only choose what the user sees first.
pub const RECOVERY: &[u8; 16] = b"MASCOT RECOVERY\n";

pub fn is_recovery(first: &[u8; SECTOR]) -> bool {
    first.starts_with(RECOVERY)
}

/// Where our loader is, from the first sector of a disk.
fn loader(first: &[u8; SECTOR]) -> Option<Place> {
    let number = |at: usize| u32::from_le_bytes([first[at], first[at + 1], first[at + 2], first[at + 3]]).into();
    let place = Place { start: number(454), size: number(458) };
    let good = first[450] == 0xEF && place.start > 0 && place.size > 0 && place.start + place.size <= places(first)?[0].start;
    good.then_some(place)
}

/// A disk can't do it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Broken;

impl From<Broken> for &'static str {
    fn from(_: Broken) -> &'static str {
        "a disk made a mistake"
    }
}

/// A disk for whoever replaces a system. `at` counts sectors, and all sizes are whole sectors.
pub trait Disk {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Broken>;
    fn write(&mut self, at: u64, data: &[u8]) -> Result<(), Broken>;
    /// What was written before stays, also after a power cut.
    fn keep(&mut self) -> Result<(), Broken>;
}

fn sector(disk: &mut impl Disk, at: u64) -> Result<[u8; SECTOR], Broken> {
    let mut out = [0; SECTOR];
    disk.read(at, &mut out).map(|()| out)
}

fn put(disk: &mut impl Disk, at: u64, data: &[u8; SECTOR]) -> Result<(), Broken> {
    disk.write(at, data)?;
    disk.keep()
}

/// The window says this in its own words.
pub const TOO_LARGE: &str = "it is too large for this disk";
const DAMAGED: &str = "it is damaged";

/// The system that runs now, on its disk. `own` is always this disk. `room` is for the pieces that are
/// copied, and has a whole number of sectors.
#[derive(Debug, Clone, PartialEq)]
pub struct System {
    key: [u8; 32],
    used: Place,
    other: Place,
    head: Head,
}

impl System {
    /// `None`: this is not the disk from which we started. `used` and `recovery` are from the loader.
    pub fn on(own: &mut impl Disk, used: usize, recovery: bool, key: [u8; 32]) -> Option<System> {
        let first = sector(own, 0).ok()?;
        let places = places(&first).filter(|_| is_recovery(&first) == recovery)?;
        let used = *places.get(used)?;
        let other = if used == places[0] { places[1] } else { places[0] };
        Some(System { key, used, other, head: Head::read(&sector(own, used.start).ok()?, &key)? })
    }

    pub fn version(&self) -> u32 {
        self.head.version
    }

    /// This system works, so the loader keeps it.
    pub fn works(&self, own: &mut impl Disk) -> Result<(), Broken> {
        let tries = Tries::read(&sector(own, self.used.start + 1)?);
        if tries.good { Ok(()) } else { put(own, self.used.start + 1, &Tries { good: true, ..tries }.sector()) }
    }

    /// A newer system on this disk. It is an error when the disk says so, but it is not true.
    pub fn newer(&self, own: &mut impl Disk, from: &mut impl Disk, room: &mut [u8]) -> Result<Option<Head>, &'static str> {
        let Ok(first) = sector(from, 0) else { return Ok(None) };
        if !Head::claims(&first) {
            return Ok(None);
        }
        let head = Head::read(&first, &self.key).ok_or("nobody we trust made it")?;
        if head.version <= self.head.version {
            return Err("it is not newer");
        }
        if !self.other.holds(&head) {
            return Err(TOO_LARGE);
        }
        let mut there = |at| sector(own, at).unwrap_or([0; SECTOR]);
        if there(self.other.start) == first && Tries::read(&there(self.other.start + 1)).hopeless() {
            return Err("it did not work before");
        }
        copy(from, 0, &head, room, |_, _| Ok(())).map_err(|_| DAMAGED)?;
        Ok(Some(head))
    }

    /// The old system stays in its place. A power cut in the middle leaves only the old one.
    pub fn install(&self, own: &mut impl Disk, from: &mut impl Disk, head: &Head, room: &mut [u8]) -> Result<(), &'static str> {
        let first = sector(from, 0)?;
        if Head::read(&first, &self.key).as_ref() != Some(head) {
            return Err("the disk is another one now");
        }
        fill(own, self.other, from, 0, head, room)
    }

    /// Only for a recovery disk: puts its system and its loader onto the disk `to`, whatever is wrong
    /// there. After a power cut in the middle, this has to be done again.
    pub fn repair(&self, own: &mut impl Disk, to: &mut impl Disk, room: &mut [u8]) -> Result<(), &'static str> {
        let (ours, theirs) = (sector(own, 0)?, sector(to, 0)?);
        let [one, two] = damaged(&theirs).ok_or("it is not a system disk of mine")?;
        let (from, at) = (loader(&ours).ok_or(DAMAGED)?, loader(&theirs).ok_or("it is not a system disk of mine")?);
        if at.size < from.size || !one.holds(&self.head) {
            return Err(TOO_LARGE);
        }
        // Nothing is written if our own copy is damaged.
        copy(own, self.used.start, &self.head, room, |_, _| Ok(())).map_err(|_| "this recovery disk is damaged")?;
        let mut done = 0;
        while done < from.size {
            let now = room.len().min((from.size - done) as usize * SECTOR);
            own.read(from.start + done, &mut room[..now])?;
            to.write(at.start + done, &room[..now])?;
            done += (now / SECTOR) as u64;
        }
        fill(to, one, own, self.used.start, &self.head, room)?;
        // Else a newer one there would start first.
        Ok(put(to, two.start, &[0; SECTOR])?)
    }
}

/// The places of a system disk that a recovery disk may repair.
pub fn damaged(first: &[u8; SECTOR]) -> Option<[Place; 2]> {
    places(first).filter(|_| first.starts_with(CORE) && loader(first).is_some())
}

/// Puts the system that begins there into this place. Until all is there, the place is empty.
fn fill(to: &mut impl Disk, place: Place, from: &mut impl Disk, at: u64, head: &Head, room: &mut [u8]) -> Result<(), &'static str> {
    // Before anything is written: behind this place there is something else.
    if !place.holds(head) {
        return Err(TOO_LARGE);
    }
    let first = sector(from, at)?;
    put(to, place.start, &[0; SECTOR])?;
    copy(from, at, head, room, |n, piece| to.write(place.start + n, piece))?;
    to.keep()?;
    put(to, place.start + 1, &Tries::default().sector())?;
    Ok(put(to, place.start, &first)?)
}

/// Reads the whole system that begins there, and gives each piece on. It is an error when it is not the
/// signed one.
fn copy(from: &mut impl Disk, at: u64, head: &Head, room: &mut [u8], mut to: impl FnMut(u64, &[u8]) -> Result<(), Broken>) -> Result<(), &'static str> {
    let (mut check, mut n, mut left) = (Check::new(), (PAYLOAD / SECTOR) as u64, head.size() as usize);
    while left > 0 {
        let now = left.min(room.len());
        let piece = &mut room[..now.next_multiple_of(SECTOR)];
        from.read(at + n, piece)?;
        // Nobody signed what is behind the end.
        piece[now..].fill(0);
        check.take(&piece[..now]);
        to(n, piece)?;
        n += (piece.len() / SECTOR) as u64;
        left -= now;
    }
    if check.is(head) { Ok(()) } else { Err(DAMAGED) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed(head: &Head, key: &SigningKey) -> [u8; SECTOR] {
        head.sector(&key.sign(&head.bytes()).to_bytes())
    }

    #[test]
    fn only_our_own_and_unchanged_system_is_good() {
        let (ours, other) = (SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32]));
        let key = ours.verifying_key().to_bytes();
        let head = Head::new(5, b"kernel", b"files");
        let sector = signed(&head, &ours);
        assert_eq!(Head::read(&sector, &key), Some(head.clone()));
        assert_eq!(Head::read(&signed(&head, &other), &key), None, "somebody else signed it");
        assert_eq!(Head::read(&[0; SECTOR], &key), None);
        for at in 0..NAMED + 64 {
            let mut changed = sector;
            changed[at] ^= 1;
            assert_eq!(Head::read(&changed, &key), None, "byte {at}");
        }
        let is = |pieces: &[&[u8]]| {
            let mut c = Check::new();
            pieces.iter().for_each(|p| c.take(p));
            c.is(&head)
        };
        assert!(is(&[b"ker", b"nelfiles"]));
        assert!(!is(&[b"kernel", b"filez"]) && !is(&[b"kernel"]) && !is(&[]));
    }

    #[test]
    fn a_place_holds_only_what_fits() {
        for mb in [128, 256] {
            let place = Place { start: 10_000, size: mb << 11 };
            let room = (mb << 20) as u32 - PAYLOAD as u32;
            let head = |kernel, files| Head { version: 5, kernel, files, hash: [0; 64] };
            assert!(place.holds(&head(room, 0)) && place.holds(&head(room - 7, 7)), "{mb} MB");
            assert!(!place.holds(&head(room, 1)) && !place.holds(&head(u32::MAX, u32::MAX)), "{mb} MB");
        }
    }

    #[test]
    fn the_key_can_be_written_as_text() {
        assert_eq!(key(Some(&"0af1".repeat(16))).unwrap(), [[0x0a, 0xf1]; 16].concat()[..]);
        assert_eq!(key(None), None);
    }

    #[test]
    fn the_newest_starts_first_and_a_broken_one_last() {
        let t = |count, good| Tries { count, good };
        assert_eq!(order([Some((1, t(0, false))), None]), [Some(0), None]);
        assert_eq!(order([None, Some((1, t(9, false)))]), [Some(1), None], "nothing else is there");
        assert_eq!(order([None, None]), [None, None]);
        assert_eq!(order([Some((1, t(5, true))), Some((2, t(0, false)))]), [Some(1), Some(0)], "the new one gets a chance");
        assert_eq!(order([Some((1, t(5, true))), Some((2, t(2, false)))]), [Some(1), Some(0)], "and two more");
        assert_eq!(order([Some((1, t(5, true))), Some((2, t(3, false)))]), [Some(0), Some(1)], "but not a fourth one");
        assert_eq!(order([Some((3, t(200, true))), Some((2, t(1, true)))]), [Some(0), Some(1)]);
        assert_eq!(Tries::read(&t(3, true).sector()), t(3, true));
        assert_eq!(Tries::read(&[0; SECTOR]), Tries::default());
    }

    #[test]
    fn only_a_disk_with_our_two_places_counts() {
        let mut first = [0u8; SECTOR];
        first[510..].copy_from_slice(&[0x55, 0xAA]);
        assert_eq!(places(&first), None);
        let mut set = |mb: u32| {
            for (n, start) in [(1, 10_000), (2, 10_000 + (mb << 11))] {
                let at = 446 + 16 * n;
                first[at + 4] = KIND;
                first[at + 8..at + 12].copy_from_slice(&u32::to_le_bytes(start));
                first[at + 12..at + 16].copy_from_slice(&(mb << 11).to_le_bytes());
            }
            first
        };
        // The size is what the disk says, and not what new disks have.
        for mb in [128, 256] {
            let size = u64::from(mb) << 11;
            assert_eq!(places(&set(mb)), Some([Place { start: 10_000, size }, Place { start: 10_000 + size, size }]));
        }
        // Another kind, the first one reaches into the second one, one of size 0, or no list at all.
        for (at, value) in [(466, 0x07), (482, 0x83), (474, 1), (476, 0), (492, 0), (510, 0)] {
            let mut other = first;
            other[at] = value;
            assert_eq!(places(&other), None, "byte {at}");
        }
    }

    impl Disk for Vec<u8> {
        fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Broken> {
            to.copy_from_slice(self.get(at as usize * SECTOR..).and_then(|s| s.get(..to.len())).ok_or(Broken)?);
            Ok(())
        }
        fn write(&mut self, at: u64, data: &[u8]) -> Result<(), Broken> {
            self.get_mut(at as usize * SECTOR..).and_then(|s| s.get_mut(..data.len())).ok_or(Broken)?.copy_from_slice(data);
            Ok(())
        }
        fn keep(&mut self) -> Result<(), Broken> {
            Ok(())
        }
    }

    /// Small places, so that the test is quick. Behind the second one there is something else.
    const LOADER: Place = Place { start: 8, size: 100 };
    const ONE: Place = Place { start: 2048, size: 1024 };
    const TWO: Place = Place { start: 3072, size: 1024 };
    const ROOM: usize = 1024 * SECTOR - PAYLOAD;

    fn ours() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    /// An update file with so many bytes inside.
    fn system(version: u32, size: usize) -> Vec<u8> {
        let inside: Vec<u8> = (0..size).map(|n| (n % 251) as u8 + 1).collect();
        let mut out = signed(&Head::new(version, &inside, b""), &ours()).to_vec();
        out.resize(PAYLOAD, 0);
        out.extend(inside);
        out.resize(out.len().next_multiple_of(SECTOR), 0);
        out
    }

    /// A disk on which version 5 runs in the first place.
    fn disk() -> Vec<u8> {
        let mut disk = vec![0xEE; 8192 * SECTOR];
        disk[..SECTOR].fill(0);
        disk[..16].copy_from_slice(CORE);
        for (n, kind, place) in [(0, 0xEF, LOADER), (1, KIND, ONE), (2, KIND, TWO)] {
            let at = 446 + 16 * n;
            disk[at + 4] = kind;
            disk[at + 8..at + 12].copy_from_slice(&(place.start as u32).to_le_bytes());
            disk[at + 12..at + 16].copy_from_slice(&(place.size as u32).to_le_bytes());
        }
        disk[510..512].copy_from_slice(&[0x55, 0xAA]);
        disk.write(ONE.start, &system(5, 100_000)).unwrap();
        disk
    }

    fn on(disk: &mut Vec<u8>, recovery: bool) -> Option<System> {
        System::on(disk, 0, recovery, ours().verifying_key().to_bytes())
    }

    #[test]
    fn a_system_that_does_not_fit_is_refused_and_nothing_is_written() {
        let room = &mut [0; 8 * SECTOR];
        // One byte too much, and so much that it would reach over everything behind its place.
        for size in [ROOM + 1, 4 * ROOM] {
            let (mut own, mut update) = (disk(), system(6, size));
            let s = on(&mut own, false).unwrap();
            assert_eq!(s.newer(&mut own, &mut update, room), Err(TOO_LARGE));
            // Also when somebody forgets to ask first.
            let head = Head::read(update.first_chunk().unwrap(), &s.key).unwrap();
            assert_eq!(s.install(&mut own, &mut update, &head, room), Err(TOO_LARGE));
            assert!(own == disk(), "{size}: something was written");
        }
    }

    #[test]
    fn a_system_that_fits_exactly_changes_only_its_own_place() {
        let room = &mut [0; 8 * SECTOR];
        let (mut own, mut update, mut wanted) = (disk(), system(6, ROOM), disk());
        let s = on(&mut own, false).unwrap();
        let head = s.newer(&mut own, &mut update, room).unwrap().unwrap();
        s.install(&mut own, &mut update, &head, room).unwrap();
        // The rest of the first 4096 bytes is not used, so it stays as it was.
        let place = &mut wanted[TWO.start as usize * SECTOR..];
        place[..SECTOR].copy_from_slice(&update[..SECTOR]);
        place[SECTOR..2 * SECTOR].copy_from_slice(&Tries::default().sector());
        place[PAYLOAD..PAYLOAD + ROOM].copy_from_slice(&update[PAYLOAD..]);
        assert!(own == wanted);
    }

    #[test]
    fn a_recovery_disk_repairs_only_a_system_disk_of_ours() {
        let room = &mut [0; 8 * SECTOR];
        let mut stick = disk();
        stick[..16].copy_from_slice(RECOVERY);
        stick[LOADER.start as usize * SECTOR..][..100 * SECTOR].fill(0x11);
        assert_eq!((on(&mut stick, false), on(&mut disk(), true)), (None, None), "the loader said something else");
        let s = on(&mut stick, true).unwrap();

        // The loader and both systems are damaged, and the second one is newer.
        let mut broken = disk();
        broken[LOADER.start as usize * SECTOR + 7] ^= 1;
        broken[ONE.start as usize * SECTOR..][..3 * PAYLOAD].fill(0x22);
        broken.write(TWO.start, &system(9, 1000)).unwrap();
        let mut wanted = broken.clone();
        s.repair(&mut stick, &mut broken, room).unwrap();
        wanted.write(LOADER.start, &[0x11; 100 * SECTOR]).unwrap();
        let new = system(5, 100_000);
        wanted.write(ONE.start, &new[..SECTOR]).unwrap();
        wanted.write(ONE.start + 1, &Tries::default().sector()).unwrap();
        wanted.write(ONE.start + 8, &new[PAYLOAD..]).unwrap();
        wanted.write(TWO.start, &[0; SECTOR]).unwrap();
        assert!(broken == wanted);
        assert_eq!(on(&mut broken, false).unwrap().version(), 5);

        // Another recovery disk, one with Linux, one without our places, and one where our loader has too little room.
        let foreign = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut d = disk();
            change(&mut d);
            d
        };
        let smaller = |d: &mut Vec<u8>| d[458] = 99;
        for mut other in [stick.clone(), foreign(&|d| d[..16].fill(0)), foreign(&|d| d[466] = 7), foreign(&|d| d[450] = 7), foreign(&smaller)] {
            let before = other.clone();
            assert!(s.repair(&mut stick, &mut other, room).is_err() && other == before);
        }
        // The recovery disk itself is damaged.
        stick[(ONE.start as usize + 50) * SECTOR] ^= 1;
        let mut other = disk();
        assert_eq!(s.repair(&mut stick, &mut other, room), Err("this recovery disk is damaged"));
        assert!(other == disk());
    }
}
