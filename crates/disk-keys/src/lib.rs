//! The first sector of the data disk. On a new disk it holds the mark that our script wrote. After
//! the first start it holds the keys, sealed twice: with the user's password and with a recovery
//! code.
#![no_std]
extern crate alloc;

use alloc::string::{String, ToString};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

pub const SECTOR: usize = 512;
/// `scripts/appliance.ps1` writes this on a new disk. A disk with neither mark is not ours, and
/// nothing here ever writes to it.
pub const NEW: &[u8] = b"MASCOT NEW DISK\n";
/// The marks stand for the whole recipe: Argon2id with the costs below, then XChaCha20-Poly1305. And
/// for what lies behind it: the way of Linux, or that of our own kernel. Neither opens the other one.
pub const LINUX: &Mark = b"MASCOT DISK 1\n\0\0";
pub const OURS: &Mark = b"MASCOT DISK 2\n\0\0";
pub type Mark = [u8; 16];

/// Fills this with bytes that nobody can guess.
pub type Random = fn(&mut [u8]) -> Result<(), String>;

const SALT: usize = 16;
const NONCE: usize = 24;
const DISK_KEY: usize = 64;
const KEYS: usize = DISK_KEY + 32;
/// The sealed keys carry 16 more bytes that show a wrong password.
const SEALED: usize = KEYS + 16;
/// One place for the sealed keys. The first is for the password, the second for the code.
const PLACE: usize = SALT + NONCE + SEALED;
/// Letters and digits that nobody mixes up (Crockford's base 32).
const SIGNS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// 25 signs with 5 bits each. Nobody can guess that.
const SIGNS_IN_CODE: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    New,
    Locked,
}

pub fn kind(first: &[u8], mark: &Mark) -> Option<Kind> {
    if first.starts_with(mark) {
        Some(Kind::Locked)
    } else {
        first.starts_with(NEW).then_some(Kind::New)
    }
}

/// A new recovery code, such as "7K2MQ-...", in five groups.
pub fn recovery_code(random: Random) -> Result<Zeroizing<String>, String> {
    let mut raw = Zeroizing::new([0; SIGNS_IN_CODE]);
    random(&mut *raw)?;
    let mut code = Zeroizing::new(String::with_capacity(32));
    for (n, b) in raw.iter().enumerate() {
        if n > 0 && n % 5 == 0 {
            code.push('-');
        }
        code.push(SIGNS[usize::from(b % 32)] as char);
    }
    Ok(code)
}

/// What a person typed, as the code itself. `None`: this is no code.
fn tidy(typed: &str) -> Option<Zeroizing<String>> {
    let mut code = Zeroizing::new(String::with_capacity(typed.len()));
    for c in typed.chars().filter(|c| !matches!(c, '-' | ' ')) {
        code.push(match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        });
    }
    (code.len() == SIGNS_IN_CODE && code.bytes().all(|b| SIGNS.contains(&b))).then_some(code)
}

/// Two random keys: one for the disk, and one for the agent's own files on it. The password only
/// seals them, so it can change later without writing the whole disk again.
pub struct Keys(Zeroizing<[u8; KEYS]>);

impl Keys {
    pub fn new(random: Random) -> Result<Keys, String> {
        let mut raw = Zeroizing::new([0; KEYS]);
        random(&mut *raw)?;
        Ok(Keys(raw))
    }

    pub fn disk(&self) -> &[u8] {
        &self.0[..DISK_KEY]
    }

    pub fn storage(&self) -> &[u8] {
        &self.0[DISK_KEY..]
    }

    /// The first sector of the disk from now on. What opened it before does not any more.
    pub fn seal(&self, mark: &Mark, password: &str, code: &str, random: Random) -> Result<[u8; SECTOR], String> {
        let code = tidy(code).ok_or("This is no recovery code.")?;
        let mut out = [0; SECTOR];
        let (head, places) = out.split_at_mut(mark.len());
        head.copy_from_slice(mark);
        for (place, secret) in places.as_chunks_mut::<PLACE>().0.iter_mut().zip([password, &code]) {
            let (salt, rest) = place.split_at_mut(SALT);
            let (nonce, sealed) = rest.split_at_mut(NONCE);
            random(salt)?;
            random(nonce)?;
            let text = Payload { msg: &self.0[..], aad: mark };
            let nonce: [u8; NONCE] = (&*nonce).try_into().expect("its size");
            sealed.copy_from_slice(&cipher(secret, salt)?.encrypt(&XNonce::from(nonce), text).map_err(|_| "The keys can't be sealed.")?);
        }
        Ok(out)
    }

    /// The keys, and whether it was the recovery code that opened them. `None`: it is neither the
    /// password nor the code.
    pub fn open(first: &[u8; SECTOR], typed: &str) -> Result<Option<(Keys, bool)>, String> {
        if let Some(keys) = Keys::open_place(first, 0, typed)? {
            return Ok(Some((keys, false)));
        }
        let Some(code) = tidy(typed) else { return Ok(None) };
        Ok(Keys::open_place(first, 1, &code)?.map(|keys| (keys, true)))
    }

    fn open_place(first: &[u8; SECTOR], n: usize, secret: &str) -> Result<Option<Keys>, String> {
        let (mark, places) = first.split_at(size_of::<Mark>());
        let (salt, rest) = places[n * PLACE..][..PLACE].split_at(SALT);
        let (nonce, sealed) = rest.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().expect("its size");
        let text = Payload { msg: sealed, aad: mark };
        let Ok(raw) = cipher(secret, salt)?.decrypt(&XNonce::from(nonce), text) else { return Ok(None) };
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
    extern crate std;
    use super::*;
    use std::format;
    use std::vec::Vec;

    fn random(to: &mut [u8]) -> Result<(), String> {
        getrandom::fill(to).map_err(|e| format!("{e}"))
    }

    #[test]
    fn only_the_right_password_or_code_opens_the_keys() {
        let keys = Keys::new(random).unwrap();
        let code = recovery_code(random).unwrap();
        let first = keys.seal(LINUX, "three red buses", &code, random).unwrap();
        assert_eq!(kind(&first, LINUX), Some(Kind::Locked));
        let secrets = [&keys.disk()[..8], &keys.storage()[..8], b"three re", code[..8].as_bytes(), tidy(&code).unwrap()[..8].as_bytes()].map(<[u8]>::to_vec);
        assert!(!first.windows(8).any(|w| secrets.iter().any(|s| s == w)), "readable");
        assert!(keys.disk()[..32] != keys.disk()[32..], "the kernel refuses two equal halves");

        for (typed, is_code) in [("three red buses".into(), false), (code.to_string(), true), (code.to_lowercase().replace('-', " "), true)] {
            let (again, by_code) = Keys::open(&first, &typed).unwrap().unwrap();
            assert!(again.disk() == keys.disk() && again.storage() == keys.storage() && by_code == is_code);
        }
        for wrong in ["three red buse", "Three red buses", "three red buses ", "", &code[1..], &recovery_code(random).unwrap()] {
            assert!(Keys::open(&first, wrong).unwrap().is_none(), "{wrong}");
        }
        for at in [20, 40, 60, 160] {
            let mut damaged = first;
            damaged[at] ^= 1;
            assert!(Keys::open(&damaged, "three red buses").unwrap().is_none(), "byte {at}");
        }
        assert!(keys.seal(LINUX, "three red buses", &code, random).unwrap()[16..32] != first[16..32], "a new salt each time");

        // Neither system opens a disk of the other one, also not if somebody changes the mark.
        assert_eq!(kind(&first, OURS), None);
        let mut other = first;
        other[..OURS.len()].copy_from_slice(OURS);
        assert!(Keys::open(&other, "three red buses").unwrap().is_none());

        // A disk from before there were codes: the second place is empty.
        let mut old = first;
        old[LINUX.len() + PLACE..].fill(0);
        assert!(Keys::open(&old, "three red buses").unwrap().is_some());
        assert!(Keys::open(&old, &code).unwrap().is_none());
    }

    #[test]
    fn a_code_is_easy_to_copy_by_hand() {
        let code = recovery_code(random).unwrap();
        assert_eq!(code.split('-').map(str::len).collect::<Vec<_>>(), [5; 5]);
        assert!(*code != *recovery_code(random).unwrap());
        assert_eq!(tidy("oiL23-45678-9abcd-efghj-kmnpq").unwrap().as_str(), "01123456789ABCDEFGHJKMNPQ");
        for no in ["", "oiL23-45678-9abcd-efghj-kmnp", "oiL23-45678-9abcd-efghj-kmnpqr", "oiL23-45678-9abcd-efghj-kmnpu", "ééééé-ééééé-ééé"] {
            assert!(tidy(no).is_none(), "{no}");
        }
    }

    #[test]
    fn a_disk_without_our_mark_is_not_ours() {
        let mut new = [0; SECTOR];
        new[..NEW.len()].copy_from_slice(NEW);
        assert_eq!(kind(&new, LINUX), Some(Kind::New));
        for foreign in [&[0; SECTOR][..], &[0xFF; SECTOR], b"MASCOT DISK 2\n\0\0", b"mascot new disk\n", b""] {
            assert_eq!(kind(foreign, LINUX), None);
        }
    }
}
