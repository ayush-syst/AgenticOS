//! Prepares an empty disk with ext4, the usual file system of Linux. It writes the smallest form
//! that the kernel takes, with a journal, so a power cut does no harm. The kernel does the rest.
use std::io::{self, Seek, SeekFrom, Write};

const BLOCK: u64 = 4096;
/// Blocks in one group. One block of bits says which of them are in use.
const GROUP: u64 = 8 * BLOCK;
/// Files in one group, and how many blocks their list takes.
const INODES: u64 = 8192;
const INODE: u64 = 256;
const TABLE: u64 = INODES * INODE / BLOCK;
/// 16 MB, the first thing that a start after a power cut reads.
const JOURNAL: u64 = 4096;

/// Files with a fixed number. The first 10 are for the file system itself.
const ROOT: usize = 2;
const JOURNAL_FILE: usize = 8;
const LOST: usize = 11;

const FOLDER: u16 = 0o040700;
const FILE: u16 = 0o100600;

/// `id` is a random number that names this disk, `now` the time in seconds.
pub fn format(disk: &mut (impl Write + Seek), bytes: u64, id: [u8; 16], now: u32) -> io::Result<()> {
    let mut blocks = (bytes / BLOCK).min(1 << 30);
    if blocks < 2 * JOURNAL {
        return Err(io::Error::other("The disk is too small. It needs 32 MB."));
    }
    if blocks > GROUP && blocks % GROUP < 1024 {
        blocks -= blocks % GROUP; // a last group that has no room for its own lists
    }
    let groups = blocks.div_ceil(GROUP);
    let list = (groups * 32).div_ceil(BLOCK); // blocks for the list of groups

    let mut descriptions = vec![0; (list * BLOCK) as usize];
    let (mut free, mut content) = (0, 0);
    for g in 0..groups {
        let start = g * GROUP;
        let size = GROUP.min(blocks - start);
        let bits = start + if has_copy(g) { 1 + list } else { 0 };
        let mut used = bits + 2 + TABLE - start;
        if g == 0 {
            content = used;
            used += 2 + JOURNAL; // the two folders and the journal
        }
        let mut taken = [0; BLOCK as usize];
        set(&mut taken, 0..used);
        set(&mut taken, size..GROUP); // there is no disk
        put(disk, bits, &taken)?;
        let files = if g == 0 { LOST as u64 } else { 0 };
        let mut taken = [0; BLOCK as usize];
        set(&mut taken, 0..files);
        set(&mut taken, INODES..GROUP);
        put(disk, bits + 1, &taken)?;
        put(disk, bits + 2, &vec![0; (TABLE * BLOCK) as usize])?;

        free += size - used;
        let d = &mut descriptions[g as usize * 32..][..32];
        for (at, block) in [(0, bits), (4, bits + 1), (8, bits + 2)] {
            put32(d, at, block as u32);
        }
        put16(d, 0x0C, (size - used) as u16);
        put16(d, 0x0E, (INODES - files) as u16);
        put16(d, 0x10, if g == 0 { 2 } else { 0 }); // folders
    }

    let (root, lost, journal) = (content, content + 1, content + 2);
    let mut table = vec![0; BLOCK as usize];
    for (number, mode, links, at, length) in [(ROOT, FOLDER, 3, root, 1), (LOST, FOLDER, 2, lost, 1), (JOURNAL_FILE, FILE, 1, journal, JOURNAL)] {
        inode(&mut table[(number - 1) * INODE as usize..][..INODE as usize], mode, links, at, length, now);
    }
    put(disk, 1 + list + 2, &table)?;
    put(disk, root, &folder(&[(ROOT, "."), (ROOT, ".."), (LOST, "lost+found")]))?;
    put(disk, lost, &folder(&[(LOST, "."), (ROOT, "..")]))?;
    put(disk, journal, &journal_start(id))?;

    let mut head = superblock(blocks, groups, free, id, now);
    for g in (0..groups).filter(|g| has_copy(*g)) {
        put16(&mut head, 0x5A, g as u16);
        let mut block = [0; BLOCK as usize];
        let at = if g == 0 { 1024 } else { 0 }; // the very start of a disk is not ours
        block[at..at + 1024].copy_from_slice(&head);
        put(disk, g * GROUP, &block)?;
        put(disk, g * GROUP + 1, &descriptions)?;
    }
    disk.flush()
}

/// Only some groups hold a copy of the most important block: 0, 1 and the powers of 3, 5 and 7.
fn has_copy(group: u64) -> bool {
    let power = |base: u64| (0..).map(|n| base.pow(n)).find(|p| *p >= group) == Some(group);
    group < 2 || [3, 5, 7].into_iter().any(power)
}

fn superblock(blocks: u64, groups: u64, free: u64, id: [u8; 16], now: u32) -> [u8; 1024] {
    let mut s = [0; 1024];
    let inodes = groups * INODES;
    for (at, value) in [
        (0x00, inodes as u32),
        (0x04, blocks as u32),
        (0x0C, free as u32),
        (0x10, inodes as u32 - LOST as u32),
        (0x18, 2), // blocks of 1024 << 2
        (0x1C, 2),
        (0x20, GROUP as u32),
        (0x24, GROUP as u32),
        (0x28, INODES as u32),
        (0x30, now),
        (0x40, now),
        (0x4C, 1), // the new format, with the values below
        (0x54, 11), // the first file with a free number
        (0x5C, 0x4), // it has a journal
        (0x60, 0x2 | 0x40), // folders tell the kind of file, and files are lists of ranges
        (0x64, 0x1 | 0x2 | 0x20 | 0x40), // few copies, large files, many folders, large inodes
        (0xE0, JOURNAL_FILE as u32),
        (0x108, now),
        (0x160, 1),
    ] {
        put32(&mut s, at, value);
    }
    for (at, value) in [
        (0x36, 0xFFFF), // no check after a number of starts
        (0x38, 0xEF53),
        (0x3A, 1), // clean
        (0x3C, 2), // after an error only reading is allowed
        (0x58, INODE as u16),
        (0x15C, 32),
        (0x15E, 32),
    ] {
        put16(&mut s, at, value);
    }
    s[0x68..0x78].copy_from_slice(&id);
    s[0x78..0x7E].copy_from_slice(b"mascot");
    s
}

fn inode(i: &mut [u8], mode: u16, links: u16, at: u64, length: u64, now: u32) {
    put16(i, 0x00, mode);
    put32(i, 0x04, (length * BLOCK) as u32);
    for time in [0x08, 0x0C, 0x10, 0x90] {
        put32(i, time, now);
    }
    put16(i, 0x1A, links);
    put32(i, 0x1C, (length * BLOCK / 512) as u32);
    put32(i, 0x20, 0x80000); // a list of ranges, here with one range
    for (at, value) in [(0x28, 0xF30A), (0x2A, 1), (0x2C, 4), (0x38, length as u16)] {
        put16(i, at, value);
    }
    put32(i, 0x3C, at as u32);
    put16(i, 0x80, 32);
}

/// One block of a folder. The last entry reaches to the end.
fn folder(entries: &[(usize, &str)]) -> Vec<u8> {
    let mut out = vec![0; BLOCK as usize];
    let mut at = 0;
    for (n, (number, name)) in entries.iter().enumerate() {
        let size = if n + 1 == entries.len() { BLOCK as usize - at } else { (8 + name.len()).next_multiple_of(4) };
        put32(&mut out, at, *number as u32);
        put16(&mut out, at + 4, size as u16);
        out[at + 6] = name.len() as u8;
        out[at + 7] = 2; // a folder
        out[at + 8..at + 8 + name.len()].copy_from_slice(name.as_bytes());
        at += size;
    }
    out
}

/// The journal's own first block. Its numbers have the large end first.
fn journal_start(id: [u8; 16]) -> Vec<u8> {
    let mut out = vec![0; BLOCK as usize];
    for (at, value) in [(0x00, 0xC03B_3998), (0x04, 4), (0x0C, BLOCK as u32), (0x10, JOURNAL as u32), (0x14, 1), (0x18, 1), (0x40, 1)] {
        out[at..at + 4].copy_from_slice(&u32::to_be_bytes(value));
    }
    out[0x30..0x40].copy_from_slice(&id);
    out
}

fn put(disk: &mut (impl Write + Seek), block: u64, data: &[u8]) -> io::Result<()> {
    disk.seek(SeekFrom::Start(block * BLOCK))?;
    disk.write_all(data)
}

fn set(bits: &mut [u8], range: std::ops::Range<u64>) {
    range.for_each(|n| bits[n as usize / 8] |= 1 << (n % 8));
}

fn put16(to: &mut [u8], at: usize, value: u16) {
    to[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(to: &mut [u8], at: usize, value: u32) {
    to[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Linux' own tool looks at disks of different sizes. The kernel itself tries one in
    /// `tests/boot.rs`.
    #[test]
    fn the_checking_tool_of_linux_finds_no_fault() {
        let tool = |file: &std::path::Path| Command::new("e2fsck").args(["-f", "-n"]).arg(file).output();
        match tool("no-such-file".as_ref()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                assert!(std::env::var_os("CI").is_none() || cfg!(windows), "the test machine must have e2fsck");
                return;
            }
            other => drop(other.expect("e2fsck is there, but it can't run")),
        }
        let file = std::env::temp_dir().join(format!("mascot-ext4-{}", std::process::id()));
        let mb = 1 << 20;
        // One group, exactly full groups, a last group that is too small, a small one, and many.
        for size in [32 * mb, 128 * mb, 256 * mb, 257 * mb, 300 * mb + 12345, 1024 * mb, 20_000 * mb] {
            let mut disk = std::fs::File::create(&file).unwrap();
            disk.set_len(size).unwrap();
            format(&mut disk, size, [7; 16], 1_800_000_000).unwrap();
            let out = tool(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            assert!(out.status.success(), "{size}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn a_disk_that_is_too_small_is_left_alone() {
        let mut disk = io::Cursor::new(vec![]);
        assert!(format(&mut disk, 20 << 20, [7; 16], 0).is_err());
        assert!(disk.into_inner().is_empty());
    }

    #[test]
    fn copies_are_where_the_kernel_looks_for_them() {
        assert_eq!((0..90).filter(|g| has_copy(*g)).collect::<Vec<_>>(), [0, 1, 3, 5, 7, 9, 25, 27, 49, 81]);
    }
}
