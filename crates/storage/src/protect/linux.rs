use super::Label;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const NONCE: usize = 24;

/// Encrypts with a key that is in memory while the computer is on. The appliance puts the lasting
/// key of its data disk there. Without a disk it is a new one, and nothing can be read after a
/// restart.
pub fn encrypt(data: &[u8]) -> Result<Vec<u8>, String> {
    let nonce: [u8; NONCE] = random()?;
    let locked = cipher()?.encrypt(&XNonce::from(nonce), data).map_err(|_| "The encryption failed.")?;
    Ok([&nonce[..], &locked].concat())
}

pub fn decrypt(data: &[u8]) -> Result<Vec<u8>, String> {
    let (nonce, locked) = data.split_first_chunk::<NONCE>().ok_or("The data is too short.")?;
    cipher()?.decrypt(&XNonce::from(*nonce), locked).map_err(|_| "The data was changed, or it has another key.".into())
}

fn cipher() -> Result<XChaCha20Poly1305, String> {
    Ok(XChaCha20Poly1305::new(&key()?.into()))
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut raw = [0; N];
    getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
    Ok(raw)
}

/// The key of this session. If there is none yet, the first caller makes it. XDG_RUNTIME_DIR is Linux' own place for
/// such things: in memory, and closed to other users.
fn key() -> Result<[u8; 32], String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set, so there is no safe place for the key.")?;
    let file = PathBuf::from(dir).join("mascot.key");
    let go = || {
        match fs::read(&file) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            other => return other,
        }
        let new = random::<32>().map_err(std::io::Error::other)?;
        let draft = file.with_extension(format!("{:x}", u64::from_ne_bytes(random().map_err(std::io::Error::other)?)));
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&draft)?.write_all(&new)?;
        // Of two programs that start together, only one can put its key in place.
        let linked = fs::hard_link(&draft, &file);
        fs::remove_file(&draft)?;
        match linked {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => Err(e),
            _ => fs::read(&file),
        }
    };
    let raw = go().map_err(|e| format!("I can't get the key in {}: {e}", file.display()))?;
    raw.try_into().map_err(|_| "The key is damaged.".into())
}

/// Linux has no integrity labels. The folder is closed to every other user instead.
pub fn set_label(folder: &Path, _: Label) -> Result<(), String> {
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(|e| format!("I can't protect the folder {}: {e}", folder.display()))
}
