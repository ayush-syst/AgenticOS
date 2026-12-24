//! The first sector of the data disk. On a new disk it holds the mark that our script wrote. After
//! the first start it holds the keys, sealed with the user's password.
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

pub const SECTOR: usize = 512;
/// `scripts/appliance.ps1` writes this on a new disk. A disk with neither mark is not ours, and
/// nothing here ever writes to it.
pub const NEW: &[u8] = b"MASCOT NEW DISK\n";
/// The number stands for the whole recipe: Argon2id with the costs below, then XChaCha20-Poly1305.
const LOCKED: &[u8; 16] = b"MASCOT DISK 1\n\0\0";

const SALT: usize = 16;
const NONCE: usize = 24;
const DISK_KEY: usize = 64;
const KEYS: usize = DISK_KEY + 32;
/// The sealed keys carry 16 more bytes that show a wrong password.
const SEALED: usize = KEYS + 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    New,
    Locked,
}

pub fn kind(first: &[u8]) -> Option<Kind> {
    if first.starts_with(LOCKED) {
        Some(Kind::Locked)
    } else {
        first.starts_with(NEW).then_some(Kind::New)
    }
}

/// Two random keys: one for the disk, and one for the agent's own files on it. The password only
/// seals them, so it can change later without writing the whole disk again.
pub struct Keys(Zeroizing<[u8; KEYS]>);

impl Keys {
    pub fn new() -> Result<Keys, String> {
        let mut raw = Zeroizing::new([0; KEYS]);
        getrandom::fill(&mut *raw).map_err(|e| e.to_string())?;
        Ok(Keys(raw))
    }

    pub fn disk(&self) -> &[u8] {
        &self.0[..DISK_KEY]
    }

    pub fn storage(&self) -> &[u8] {
        &self.0[DISK_KEY..]
    }

    /// The first sector of the disk from now on.
    pub fn seal(&self, password: &str) -> Result<[u8; SECTOR], String> {
        let mut out = [0; SECTOR];
        let (mark, rest) = out.split_at_mut(LOCKED.len());
        mark.copy_from_slice(LOCKED);
        let (salt, rest) = rest.split_at_mut(SALT);
        let (nonce, rest) = rest.split_at_mut(NONCE);
        getrandom::fill(salt).map_err(|e| e.to_string())?;
        getrandom::fill(nonce).map_err(|e| e.to_string())?;
        let text = Payload { msg: &self.0[..], aad: LOCKED };
        let nonce: [u8; NONCE] = (&*nonce).try_into().expect("its size");
        let sealed = cipher(password, salt)?.encrypt(&XNonce::from(nonce), text).map_err(|_| "The keys can't be sealed.")?;
        rest[..SEALED].copy_from_slice(&sealed);
        Ok(out)
    }

    /// `None`: the password is wrong.
    pub fn open(first: &[u8; SECTOR], password: &str) -> Result<Option<Keys>, String> {
        let rest = &first[LOCKED.len()..];
        let (salt, rest) = rest.split_at(SALT);
        let (nonce, rest) = rest.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().expect("its size");
        let text = Payload { msg: &rest[..SEALED], aad: LOCKED };
        let Ok(raw) = cipher(password, salt)?.decrypt(&XNonce::from(nonce), text) else { return Ok(None) };
        let raw = Zeroizing::new(raw);
        let mut keys = Zeroizing::new([0; KEYS]);
        keys.copy_from_slice(&raw);
        Ok(Some(Keys(keys)))
    }
}

/// Slow and hungry on purpose: 64 MB and three rounds for each guess.
fn cipher(password: &str, salt: &[u8]) -> Result<XChaCha20Poly1305, String> {
    let mut key = Zeroizing::new([0; 32]);
    let cost = Params::new(64 * 1024, 3, 1, Some(key.len())).map_err(|e| e.to_string())?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, cost).hash_password_into(password.as_bytes(), salt, &mut *key).map_err(|e| e.to_string())?;
    Ok(XChaCha20Poly1305::new(&(*key).into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_password_opens_the_keys() {
        let keys = Keys::new().unwrap();
        let first = keys.seal("three red buses").unwrap();
        assert_eq!(kind(&first), Some(Kind::Locked));
        assert!(!first.windows(8).any(|w| w == &keys.disk()[..8] || w == &keys.storage()[..8] || w == b"three re"), "readable");
        let again = Keys::open(&first, "three red buses").unwrap().unwrap();
        assert!(again.disk() == keys.disk() && again.storage() == keys.storage());
        assert!(keys.disk()[..32] != keys.disk()[32..], "the kernel refuses two equal halves");
        for wrong in ["three red buse", "Three red buses", "three red buses ", ""] {
            assert!(Keys::open(&first, wrong).unwrap().is_none(), "{wrong}");
        }
        for at in [20, 40, 60, 160] {
            let mut damaged = first;
            damaged[at] ^= 1;
            assert!(Keys::open(&damaged, "three red buses").unwrap().is_none(), "byte {at}");
        }
        assert!(keys.seal("three red buses").unwrap() != first, "a new salt each time");
    }

    #[test]
    fn a_disk_without_our_mark_is_not_ours() {
        let mut new = [0; SECTOR];
        new[..NEW.len()].copy_from_slice(NEW);
        assert_eq!(kind(&new), Some(Kind::New));
        for foreign in [&[0; SECTOR][..], &[0xFF; SECTOR], b"MASCOT DISK 2\n\0\0", b"mascot new disk\n", b""] {
            assert_eq!(kind(foreign), None);
        }
    }
}
