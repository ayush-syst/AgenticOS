//! Puts a Linux program ("ELF", without any other file that it needs) into memory.
use super::random;
use crate::{Handle, PROGRAM, map, memory, size, unmap};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::right;
use os_core::pages::PAGE;

/// Where a program lies that can lie anywhere.
const BASE: u64 = 0x5000_0000_0000;
const STACK: usize = 8 << 20;
const PAGE_BITS: u64 = PAGE as u64 - 1;

pub struct Loaded {
    pub first: u64,
    /// The table of its parts: where, how large is one, and how many.
    parts: [u64; 3],
}

/// One part of the program that lies in memory.
#[derive(Debug, PartialEq)]
struct Part {
    /// In the file, and how much of it is there.
    from: usize,
    there: usize,
    at: u64,
    size: u64,
    rights: u32,
}

fn number<const N: usize>(file: &[u8], at: usize) -> Option<u64> {
    let bytes = file.get(at..at.checked_add(N)?)?;
    Some(bytes.iter().rev().fold(0, |all, b| all << 8 | u64::from(*b)))
}

/// What is in the file. Everything in it can be wrong.
fn read(file: &[u8]) -> Option<(Loaded, Vec<Part>)> {
    // 64 bits, for this processor, and all in one file.
    if !file.starts_with(b"\x7FELF\x02\x01") || number::<2>(file, 18)? != 62 {
        return None;
    }
    let base = match number::<2>(file, 16)? {
        2 => 0,
        3 => BASE,
        _ => return None,
    };
    let (table, one, count) = (number::<8>(file, 32)?, number::<2>(file, 54)?, number::<2>(file, 56)?);
    let mut parts: Vec<Part> = vec![];
    let mut there = None;
    for n in 0..count {
        let head = usize::try_from(table.checked_add(n * one)?).ok()?;
        let field = |n| number::<8>(file, head.checked_add(n)?);
        let (kind, flags) = (number::<4>(file, head)?, number::<4>(file, head.checked_add(4)?)?);
        let (from, at, in_file, size) = (field(8)?, base.checked_add(field(16)?)?, field(32)?, field(40)?);
        match kind {
            3 => return None, // it needs another program to start
            1 if size > 0 => {
                let end = at.checked_add(size).filter(|end| *end < BASE + (1 << 40))?;
                if in_file > size || at < 0x1_0000 || (at < PROGRAM + (1 << 30) && end > PROGRAM - (1 << 30)) || from.checked_add(in_file)? > file.len() as u64 {
                    return None;
                }
                // The next part begins on a new page.
                if parts.last().is_some_and(|p: &Part| (p.at + p.size + PAGE_BITS) & !PAGE_BITS > at & !PAGE_BITS) {
                    return None;
                }
                let rights = [(4, right::READ), (2, right::WRITE), (1, right::RUN)].iter().filter(|r| flags & r.0 != 0).fold(0, |all, r| all | r.1);
                if rights & (right::WRITE | right::RUN) == right::WRITE | right::RUN {
                    return None;
                }
                if (from..from + in_file).contains(&table) {
                    there = Some(at + table - from);
                }
                parts.push(Part { from: from as usize, there: in_file as usize, at, size, rights });
            }
            _ => {}
        }
    }
    let first = base.checked_add(number::<8>(file, 24)?)?;
    parts.iter().find(|p| p.rights & right::RUN != 0 && (p.at..p.at + p.size).contains(&first))?;
    Some((Loaded { first, parts: [there?, one, count] }, parts))
}

pub fn load(file: &Handle) -> Result<Loaded, &'static str> {
    const FULL: &str = "there is not enough memory";
    let size = size(file).map_err(|_| "there is no file")?;
    let at = map(file, size, right::READ).map_err(|_| FULL)?;
    // SAFETY: nobody writes there, and this is over before `unmap`.
    let bytes = unsafe { core::slice::from_raw_parts(at, size) };
    let done = read(bytes).ok_or("it is no program for Linux, or it is damaged").and_then(|(loaded, parts)| {
        for p in &parts {
            put(p, bytes).ok_or(FULL)?;
        }
        Ok(loaded)
    });
    // SAFETY: see above.
    let _ = unsafe { unmap(at, size) };
    done
}

fn put(p: &Part, file: &[u8]) -> Option<()> {
    let from = p.at & !PAGE_BITS;
    let size = ((p.at + p.size + PAGE_BITS) & !PAGE_BITS) - from;
    let new = memory(size as usize).ok()?;
    let here = map(&new, size as usize, right::READ | right::WRITE).ok()?;
    // SAFETY: it is new and large enough: `there` is never more than `size`.
    unsafe {
        here.add((p.at - from) as usize).copy_from_nonoverlapping(file[p.from..].as_ptr(), p.there);
        unmap(here, size as usize).ok()?;
    }
    // It never gets more rights than these.
    let new = new.copy(p.rights).ok()?;
    ask!(MAP, 0, new.0, 0, from, size, p.rights).ok()?;
    Some(())
}

/// The stack as Linux makes it: the words, the settings, and facts about the program.
pub fn stack(p: &Loaded, words: &[&[u8]], settings: &[&[u8]]) -> Option<u64> {
    let place = map(&memory(STACK).ok()?, STACK, right::READ | right::WRITE).ok()?;
    let mut secret = [0; 16];
    random(&mut secret).ok()?;
    // All bytes first, and then the list of numbers that lies below them.
    let bytes: Vec<u8> = [&secret[..]].iter().chain(words).chain(settings).flat_map(|b| b.iter().copied()).collect();
    let end = place as u64 + STACK as u64 - 64;
    let from = (end - bytes.len() as u64) & !15;
    let mut at = from + secret.len() as u64;
    let mut list = vec![words.len() as u64];
    for group in [words, settings] {
        for one in group {
            list.push(at);
            at += one.len() as u64;
        }
        list.push(0);
    }
    let [table, one, count] = p.parts;
    let user = super::calls::USER;
    for (what, value) in [(3, table), (4, one), (5, count), (6, PAGE as u64), (7, 0), (9, p.first), (11, user), (12, user), (13, user), (14, user), (17, 100), (23, 0), (25, from), (0, 0)] {
        list.extend([what, value]);
    }
    let stack = (from - 8 * list.len() as u64) & !15;
    if stack < place as u64 + STACK as u64 / 2 {
        return None;
    }
    // SAFETY: all of it is in our new memory.
    unsafe {
        (from as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        (stack as *mut u64).copy_from_nonoverlapping(list.as_ptr(), list.len());
    }
    Some(stack)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program with one part of code and one of data.
    fn program() -> Vec<u8> {
        let mut f = vec![0; 0x300];
        f[..6].copy_from_slice(b"\x7FELF\x02\x01");
        let mut set = |at: usize, size: usize, value: u64| f[at..at + size].copy_from_slice(&value.to_le_bytes()[..size]);
        for (at, size, value) in [(16, 2, 3), (18, 2, 62), (24, 8, 0x1234), (32, 8, 64), (54, 2, 56), (56, 2, 2)] {
            set(at, size, value);
        }
        for (at, all) in [(64, [1 | 5 << 32, 0, 0x1000, 0, 0x250, 0x250]), (120, [1 | 6 << 32, 0x250, 0x2250, 0, 0x10, 0x5000])] {
            all.iter().enumerate().for_each(|(n, v)| set(at + 8 * n, 8, *v));
        }
        f
    }

    #[test]
    fn a_program_is_read_and_a_damaged_one_is_not() {
        let good = program();
        let (p, parts) = read(&good).unwrap();
        assert_eq!((p.first, p.parts), (BASE + 0x1234, [BASE + 0x1040, 56, 2]));
        assert_eq!(parts[1], Part { from: 0x250, there: 0x10, at: BASE + 0x2250, size: 0x5000, rights: right::READ | right::WRITE });
        assert!(read(&good[..0x25F]).is_none(), "the end is missing");
        for (at, value, what) in [
            (0, 1, "not ELF"), (18, 3, "another processor"), (16, 1, "no program"), (64, 3, "it needs a loader"), (68, 7, "code that can change"),
            (25, 0x20, "the start is in the data"), (137, 0x12, "two parts on one page"), (143, 0xFF, "far away"), (79, 0xFF, "behind the file"), (103, 0xFF, "too large"), (39, 0xFF, "no table"), (57, 0xFF, "too many parts"),
        ] {
            let mut bad = good.clone();
            bad[at] = value;
            assert!(read(&bad).is_none(), "{what}");
        }
        // Whatever is in it, this never breaks.
        for at in 0..176 {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = read(&bad);
            }
        }
    }
}
