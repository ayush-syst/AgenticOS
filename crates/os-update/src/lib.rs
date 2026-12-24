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
}
