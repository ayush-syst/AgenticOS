//! The processor's tables that say which address means which place in the memory, and what may be
//! done there. There are four steps of tables. Each table has 512 entries.
use crate::pages::PAGE;
use core::sync::atomic::{Ordering, fence};

pub const LARGE_PAGE: usize = 512 * PAGE;

pub const PRESENT: u64 = 1;
pub const WRITE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
/// Writes are collected and go out together: for the screen. It is our own meaning of this bit, see
/// `cpu::start`.
pub const COLLECT: u64 = 1 << 3;
/// Every access goes out to the device at once.
pub const DEVICE: u64 = 1 << 3 | 1 << 4;
const LARGE: u64 = 1 << 7;
pub const NO_RUN: u64 = 1 << 63;
const PLACE: u64 = 0x000F_FFFF_FFFF_F000;

pub type Table = [u64; 512];

/// # Safety
/// `table` gives a pointer to the table at this place, and `empty` gives the place of an empty table
/// that nobody else has.
pub unsafe trait Memory {
    /// Nobody uses this table any more.
    fn give(&mut self, at: u64);
    fn table(&self, at: u64) -> *mut Table;
    fn empty(&mut self) -> Option<u64>;
}

fn entry(address: u64, step: u32) -> usize {
    (address >> (12 + 9 * step)) as usize & 511
}

/// From now on, `address` means `place`. `size` is `PAGE` or `LARGE_PAGE`.
pub fn map(m: &mut impl Memory, root: u64, address: u64, place: u64, size: usize, may: u64) -> Result<(), &'static str> {
    let last = match size {
        PAGE => 0,
        LARGE_PAGE => 1,
        _ => return Err("there are no pages of this size"),
    };
    if !(address | place).is_multiple_of(size as u64) {
        return Err("a page has to begin at a full page");
    }
    let mut at = root;
    for step in (last + 1..4).rev() {
        let old = unsafe { (*m.table(at))[entry(address, step)] };
        if old & LARGE != 0 && old & PRESENT != 0 {
            return Err("there is a large page already");
        }
        // The last table decides what is allowed. The others only pass it on.
        let next = if old & PRESENT != 0 { old & PLACE } else { m.empty().ok_or("no memory is left for a table")? };
        // Another processor can use these tables now, so a new one must be empty before it is found.
        fence(Ordering::Release);
        // SAFETY: `at` is a table of ours.
        unsafe { (*m.table(at))[entry(address, step)] = next | PRESENT | WRITE | (old | may) & USER };
        at = next;
    }
    // SAFETY: the same.
    let to = unsafe { &mut (*m.table(at))[entry(address, last)] };
    if *to & PRESENT != 0 {
        return Err("this address has a page already");
    }
    fence(Ordering::Release); // the same for what is in the page
    *to = place | may | PRESENT | if last == 1 { LARGE } else { 0 };
    Ok(())
}

/// How many new tables `map` needs for a small page at this address.
pub fn missing(m: &impl Memory, root: u64, address: u64) -> usize {
    let mut at = root;
    for step in (1..4).rev() {
        // SAFETY: `at` is a table of ours.
        let found = unsafe { (*m.table(at))[entry(address, step)] };
        if found & PRESENT == 0 {
            return step as usize;
        }
        at = found & PLACE;
    }
    0
}

/// This address means nothing any more. Says which place it meant.
pub fn unmap(m: &mut impl Memory, root: u64, address: u64) -> Option<u64> {
    let mut at = root;
    for step in (0..4).rev() {
        // SAFETY: `at` is a table of ours.
        let found = unsafe { &mut (*m.table(at))[entry(address, step)] };
        if *found & PRESENT == 0 || *found & LARGE != 0 && step > 0 {
            return None;
        }
        at = *found & PLACE;
        if step == 0 {
            *found = 0;
        }
    }
    Some(at)
}

/// Gives back all tables for the lower half of all addresses, and the first table. The pages
/// themselves belong to somebody else.
pub fn give_all(m: &mut impl Memory, root: u64) {
    fn below(m: &mut impl Memory, at: u64, step: u32, count: usize) {
        for n in 0..if step == 0 { 0 } else { count } {
            // SAFETY: `at` is a table of ours.
            let found = unsafe { (*m.table(at))[n] };
            if found & PRESENT != 0 && found & LARGE == 0 {
                below(m, found & PLACE, step - 1, 512);
            }
        }
        m.give(at);
    }
    below(m, root, 3, 256);
}

/// What an address means, and what may be done there.
pub fn look(m: &impl Memory, root: u64, address: u64) -> Option<(u64, u64)> {
    let (mut at, mut may) = (root, WRITE | USER);
    for step in (0..4).rev() {
        // SAFETY: `at` is a table of ours.
        let found = unsafe { (*m.table(at))[entry(address, step)] };
        if found & PRESENT == 0 {
            return None;
        }
        may = may & found | (may | found) & NO_RUN;
        if step == 0 || found & LARGE != 0 {
            let inside = address & ((PAGE as u64) << (9 * step)).wrapping_sub(1);
            return Some((found & PLACE & !((PAGE as u64) << (9 * step)).wrapping_sub(1) | inside, may));
        }
        at = found & PLACE;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Table 0 is at place 0, table 1 at place 4096, and so on.
    struct Few(Vec<Box<Table>>, usize, Vec<u64>);

    // SAFETY: every table lies in its own box.
    unsafe impl Memory for Few {
        fn give(&mut self, at: u64) {
            assert!(!self.2.contains(&at));
            self.2.push(at);
        }
        fn table(&self, at: u64) -> *mut Table {
            (&raw const *self.0[at as usize / PAGE]).cast_mut()
        }
        fn empty(&mut self) -> Option<u64> {
            self.1 += 1;
            (self.1 < self.0.len()).then_some((self.1 * PAGE) as u64)
        }
    }

    #[test]
    fn everything_comes_back() {
        let m = &mut few(20);
        assert_eq!(m.empty(), Some(4096));
        let root = 4096;
        for (address, tables) in [(0x40_0000, 3), (0x40_1000, 0), (0x60_0000, 1), (0x4000_0000, 2)] {
            let before = m.1;
            assert_eq!(missing(m, root, address), tables);
            map(m, root, address, 0x7000, PAGE, USER).unwrap();
            assert_eq!(m.1 - before, tables, "{address:x}");
        }
        map(m, root, 0x7FFF_0000_0000, 0x8000, PAGE, USER).unwrap();
        assert_eq!(unmap(m, root, 0x40_0000), Some(0x7000));
        assert_eq!((unmap(m, root, 0x40_0000), look(m, root, 0x40_0000)), (None, None));
        assert!(look(m, root, 0x7FFF_0000_0000).is_some());
        map(m, root, 0x40_0000, 0x9000, PAGE, USER).unwrap();
        give_all(m, root);
        assert_eq!(m.2.len(), m.1, "each table once");
    }

    fn few(count: usize) -> Few {
        Few((0..count).map(|_| Box::new([0; 512])).collect(), 0, vec![])
    }

    #[test]
    fn an_address_means_the_place_that_was_said() {
        let m = &mut few(20);
        let high = 0xFFFF_8000_0000_0000;
        map(m, 0, high, 0x20_0000, LARGE_PAGE, WRITE | NO_RUN).unwrap();
        map(m, 0, 0x40_0000, 0x7000, PAGE, USER).unwrap();
        map(m, 0, 0x40_1000, 0x3000, PAGE, USER | WRITE | NO_RUN).unwrap();
        assert_eq!(look(m, 0, high + 0x12_3456), Some((0x32_3456, WRITE | NO_RUN)));
        assert_eq!(look(m, 0, 0x40_0123), Some((0x7123, USER)));
        assert_eq!(look(m, 0, 0x40_1000), Some((0x3000, USER | WRITE | NO_RUN)));
        for nothing in [0, 0x40_2000, high + 0x20_0000, high - 1] {
            assert_eq!(look(m, 0, nothing), None, "{nothing:x}");
        }
    }

    #[test]
    fn mistakes_are_errors() {
        let m = &mut few(4);
        map(m, 0, 0x1000, 0x1000, PAGE, 0).unwrap();
        assert!(map(m, 0, 0x1000, 0x2000, PAGE, 0).is_err(), "twice");
        assert!(map(m, 0, 0x2001, 0x2000, PAGE, 0).is_err(), "not at a full page");
        assert!(map(m, 0, 0x2000, 0x2000, 5, 0).is_err(), "an unknown size");
        assert!(map(m, 0, 1 << 40, 0x2000, PAGE, 0).is_err(), "no memory for the tables");
        let m = &mut few(9);
        map(m, 0, 0, 0, LARGE_PAGE, 0).unwrap();
        assert!(map(m, 0, 0x1000, 0x1000, PAGE, 0).is_err(), "inside a large page");
    }
}
