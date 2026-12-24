//! The data disk of the appliance. Everything on it is encrypted by the kernel (dm-crypt). Only
//! the first process, which is root, comes here.
use crate::ext4;
use disk_keys::{Keys, Kind, LINUX, SECTOR, kind};
use std::ffi::{CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Where the encrypted part starts. The first sector holds the keys, the rest is empty.
const START: u64 = 2048;
/// What the kernel calls the open disk. There is only one.
const OPEN: &CStr = c"/dev/dm-0";
const AT: &CStr = c"/disk";

pub fn random(to: &mut [u8]) -> Result<(), String> {
    getrandom::fill(to).map_err(|e| e.to_string())
}

pub struct Disk {
    path: PathBuf,
    first: [u8; SECTOR],
    pub kind: Kind,
    /// In sectors.
    size: u64,
}

/// The disks, and the first sector of each.
fn all() -> impl Iterator<Item = (PathBuf, [u8; SECTOR])> {
    let mut names: Vec<_> = fs::read_dir("/sys/block").into_iter().flatten().flatten().map(|d| d.file_name()).collect();
    names.sort();
    names.into_iter().filter_map(|name| {
        let path = Path::new("/dev").join(name);
        let mut first = [0; SECTOR];
        File::open(&path).and_then(|mut f| f.read_exact(&mut first)).ok()?;
        Some((path, first))
    })
}

/// The first disk with our mark. Every other disk is only read, and only its first sector.
pub fn find() -> Option<Disk> {
    all().find_map(|(path, first)| {
        let kind = kind(&first, LINUX)?;
        let size = fs::read_to_string(Path::new("/sys/block").join(path.file_name()?).join("size")).ok()?.trim().parse().ok()?;
        Some(Disk { path, first, kind, size })
    })
}

/// The disk that holds nothing but the file of the planning model.
pub fn model() -> Option<PathBuf> {
    all().find(|(_, first)| first.starts_with(b"GGUF")).map(|(path, _)| path)
}

impl Disk {
    /// The keys, if this is the password or the recovery code, and whether it is the code.
    pub fn keys(&self, typed: &str) -> Result<Option<(Keys, bool)>, String> {
        Keys::open(&self.first, typed)
    }

    /// Opens the disk at `/disk` and gives the key for the agent's own files. `fresh` is a password
    /// and a recovery code that count from now on. A new disk needs them, and is set up first.
    pub fn open(&mut self, keys: &Keys, fresh: Option<(&str, &str)>) -> Result<Zeroizing<Vec<u8>>, String> {
        self.map(keys)?;
        // The new keys come last of all. A power cut before that leaves the disk as it was.
        self.set_up().and_then(|()| fresh.map_or(Ok(()), |(password, code)| self.seal(keys, password, code))).inspect_err(|_| close())?;
        Ok(Zeroizing::new(keys.storage().to_vec()))
    }

    /// From now on this password and this code count, and no others. It is written in one piece.
    pub fn seal(&mut self, keys: &Keys, password: &str, code: &str) -> Result<(), String> {
        let text = |e: std::io::Error| e.to_string();
        let sector = keys.seal(LINUX, password, code, random)?;
        let mut disk = OpenOptions::new().write(true).open(&self.path).map_err(text)?;
        disk.seek(SeekFrom::Start(0)).and_then(|_| disk.write_all(&sector)).and_then(|()| disk.sync_all()).map_err(text)?;
        (self.first, self.kind) = (sector, Kind::Locked);
        Ok(())
    }

    fn set_up(&self) -> Result<(), String> {
        let text = |e: std::io::Error| e.to_string();
        if self.kind == Kind::New {
            let mut id = [0; 16];
            getrandom::fill(&mut id).map_err(|e| e.to_string())?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            let mut open = OpenOptions::new().write(true).open(OPEN.to_str().unwrap_or_default()).map_err(text)?;
            ext4::format(&mut open, (self.size - START) * SECTOR as u64, id, now as u32).map_err(text)?;
            open.sync_all().map_err(text)?;
        }
        fs::create_dir_all("/disk").map_err(text)?;
        // Everything is written at once, so what the user was told is saved is still there after a
        // power cut. There is not much to write.
        let flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_SYNCHRONOUS;
        mount(OPEN, AT, c"ext4", flags).map_err(|e| format!("The kernel can't read it: {e}"))
    }

    /// Tells the kernel to show the disk a second time, readable, as `/dev/dm-0`.
    fn map(&self, keys: &Keys) -> Result<(), String> {
        let sectors = self.size.saturating_sub(START) / 8 * 8;
        let mut key = Zeroizing::new(String::with_capacity(2 * keys.disk().len()));
        for b in keys.disk() {
            key.push(char::from_digit((b >> 4).into(), 16).unwrap_or_default());
            key.push(char::from_digit((b & 15).into(), 16).unwrap_or_default());
        }
        let line = Zeroizing::new(format!("aes-xts-plain64 {} 0 {} {START}", *key, self.path.display()));
        const CREATE: u32 = 3;
        const RESUME: u32 = 6;
        const LOAD: u32 = 9;
        order(CREATE, None)?;
        order(LOAD, Some((sectors, &line))).and_then(|()| order(RESUME, None)).inspect_err(|_| close())
    }
}

/// Puts the folder `name` of the open disk in the place `at`.
pub fn show(name: &str, at: &str) -> Result<(), String> {
    let from = CString::new(format!("/disk/{name}")).map_err(|e| e.to_string())?;
    let to = CString::new(at).map_err(|e| e.to_string())?;
    mount(&from, &to, c"none", libc::MS_BIND).map_err(|e| format!("{at}: {e}"))
}

/// Before the power goes off, or when opening failed half way. The kernel forgets the key.
pub fn close() {
    for at in [c"/data", c"/home/Mascot", AT] {
        // SAFETY: the text ends with 0. It is no fault when nothing is there.
        unsafe { libc::umount2(at.as_ptr(), 0) };
    }
    const REMOVE: u32 = 4;
    if let Err(e) = order(REMOVE, None) {
        println!("disk: {e}");
    }
}

fn mount(from: &CStr, to: &CStr, kind: &CStr, flags: libc::c_ulong) -> std::io::Result<()> {
    // SAFETY: every text ends with 0 and lives until the call is over.
    let done = unsafe { libc::mount(from.as_ptr(), to.as_ptr(), kind.as_ptr(), flags, std::ptr::null()) };
    if done == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// One order to the kernel's "device mapper" about our disk. `table` says how to read it: its
/// length in sectors and the line with the key.
fn order(what: u32, table: Option<(u64, &str)>) -> Result<(), String> {
    const HEAD: usize = 312;
    const TARGET: usize = 40;
    /// The kernel wipes its own copy of this message, because the key is in it.
    const SECRET: u32 = 1 << 15;
    // Room for the kernel's answer, and the right place in memory for its numbers.
    let mut space = Zeroizing::new([0u64; 128]);
    let size = size_of_val(&*space);
    let mut put = |at: usize, data: &[u8]| {
        for (n, b) in data.iter().enumerate() {
            space[(at + n) / 8] |= u64::from(*b) << (8 * ((at + n) % 8)); // x86 has the small end first
        }
    };
    for (at, value) in [(0, 4), (12, size as u32), (16, HEAD as u32), (20, u32::from(table.is_some())), (28, SECRET)] {
        put(at, &u32::to_le_bytes(value));
    }
    put(48, b"mascot");
    if let Some((sectors, line)) = table {
        if HEAD + TARGET + line.len() >= size {
            return Err("The name of the disk is too long.".into());
        }
        put(HEAD + 8, &sectors.to_le_bytes());
        put(HEAD + 24, b"crypt");
        put(HEAD + TARGET, line.as_bytes());
    }
    let control = OpenOptions::new().read(true).write(true).open("/dev/mapper/control").map_err(|e| format!("There is no encryption in this kernel: {e}"))?;
    // SAFETY: the kernel reads and writes `size` bytes at most, as the message itself says.
    let done = unsafe { libc::ioctl(control.as_raw_fd(), (0xC138_FD00 | what) as _, space.as_mut_ptr()) };
    if done == 0 { Ok(()) } else { Err(format!("The kernel can't open the disk (step {what}): {}", std::io::Error::last_os_error())) }
}
