//! Looks at the battery, and writes what it says to the place where Linux has it. It gets only the
//! firmware's lists to read, and no port or device.
use crate::aml::Names;
use crate::clients::Line;
use crate::files::{self, how};
use crate::manager::{Service, serve};
use crate::{Answer, Handle, format, map, now, pack, say, size, unpack};
use alloc::boxed::Box;
use alloc::vec::Vec;
use os_core::abi::{NEVER, SECOND, error, right};

/// So often it looks.
const OFTEN: u64 = 5 * SECOND;
const FOLDER: &str = "/sys/class/power_supply";

type Device = Vec<[u8; 4]>;

/// How full it is, and if it is getting less or more.
#[derive(Debug, PartialEq)]
struct State {
    percent: u64,
    says: &'static str,
}

fn batteries(n: &mut Names) -> Vec<Device> {
    n.devices("PNP0C0A", 0x0A0C_D041)
}

/// `None`: it is not there, or what it says makes no sense.
fn look(n: &mut Names, device: &Device) -> Option<State> {
    let known = |n: Option<&u64>| n.copied().filter(|n| *n < 0x7FFF_FFFF);
    // Without this answer, it is there.
    if n.numbers(device, b"_STA").is_some_and(|s| s.first().is_some_and(|s| s >> 4 & 1 == 0)) {
        return None;
    }
    // The newer answer has one more number at the start.
    let facts = n.numbers(device, b"_BIX").map(|mut all| all.split_off(all.len().min(1))).or_else(|| n.numbers(device, b"_BIF"))?;
    // What it could hold at the last time, or when it was new.
    let full = known(facts.get(2)).filter(|n| *n > 0).or(known(facts.get(1)).filter(|n| *n > 0))?;
    let now = n.numbers(device, b"_BST")?;
    let left = known(now.get(2))?;
    let percent = (left * 100 / full).min(100);
    let says = match now[0] & 3 {
        1 | 3 => "Discharging",
        2 => "Charging",
        _ if percent == 100 => "Full",
        _ => "Not charging",
    };
    Some(State { percent, says })
}

struct Battery {
    names: Names,
    all: Vec<Device>,
    files: Line<'static>,
    next: u64,
}

/// `lists`: all lists of the firmware that have code, one after the other.
pub fn run(control: &Handle, lists: &Handle, manager: Handle) -> Answer<()> {
    let size = size(lists)?;
    // SAFETY: the memory is so large, and nobody can write there any more.
    let lists = unsafe { core::slice::from_raw_parts(map(lists, size, right::READ)?, size) };
    let mut names = Names::new(parts(lists));
    let all = batteries(&mut names);
    say!("batteries: {}", all.len());
    let next = if all.is_empty() { NEVER } else { 0 };
    let files = Line::new(Box::leak(Box::new(manager)), "files0")?;
    serve(control, &mut Battery { names, all, files, next })
}

/// Each list says how long it is.
fn parts(mut all: &[u8]) -> impl Iterator<Item = &[u8]> {
    core::iter::from_fn(move || {
        let size = u32::from_le_bytes(*all.get(4..)?.first_chunk()?) as usize;
        let (one, rest) = all.split_at_checked(size.max(36))?;
        all = rest;
        Some(one)
    })
}

impl Battery {
    fn ask(&mut self, numbers: &[u64], text: &str) -> Answer<Vec<u8>> {
        let mut all = pack(numbers);
        all.extend(text.as_bytes());
        self.files.once(&all, alloc::vec![])
    }

    /// The new text is as long as the old one, so nobody sees half of it.
    fn write(&mut self, path: &str, text: &str) -> Answer<()> {
        let answer = self.ask(&[files::OPEN, how::WRITE | how::NEW, 0o644], path)?;
        let ([n, _], _) = unpack::<2>(&answer).ok_or(error::VALUE)?;
        self.ask(&[files::WRITE, n, 0], text)?;
        self.ask(&[files::CLOSE, n], "").map(drop)
    }

    fn tell(&mut self, n: usize, s: Option<&State>) -> Answer<()> {
        let folder = format!("{FOLDER}/BAT{n}");
        if let Some(s) = s {
            for (at, _) in folder.match_indices('/').skip(2).chain([(folder.len(), "")]) {
                // Any other error: it is there already, or the next step says why not.
                if let Err(error::CLOSED) = self.ask(&[files::FOLDER, 0o755], &folder[..at]) {
                    return Err(error::CLOSED);
                }
            }
            self.write(&format!("{folder}/capacity"), &format!("{:<4}", s.percent))?;
            self.write(&format!("{folder}/status"), &format!("{:<12}", s.says))?;
        }
        // This comes last. Before it, nobody takes the folder for a battery.
        self.write(&format!("{folder}/type"), if s.is_some() { "Battery" } else { "Nothing" })
    }
}

impl Service for Battery {
    fn until(&self) -> u64 {
        self.next
    }

    fn late(&mut self) {
        for n in 0..self.all.len() {
            let s = look(&mut self.names, &self.all[n]);
            if self.tell(n, s.as_ref()) == Err(error::CLOSED) && self.files.again().is_ok() {
                // The new program with the files has forgotten all that was only in memory.
                let _ = self.tell(n, s.as_ref());
            }
        }
        self.next = now() + OFTEN;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aml::tests::{list, long, method};

    fn number(n: u32) -> Vec<u8> {
        [&[0x0C][..], &n.to_le_bytes()].concat()
    }

    fn numbers(all: &[u32]) -> Vec<u8> {
        let all: Vec<u8> = all.iter().flat_map(|n| number(*n)).collect();
        [&[0x12][..], &long(&[&[(all.len() / 5) as u8], &all])].concat()
    }

    /// A list with one battery. It counts how often somebody looked.
    fn battery(there: &[u8], facts: &[u32], state: &[u32]) -> Vec<u8> {
        let looks = [&b"\x75LOOK\x70"[..], &numbers(state), b"\x60\x70\x74\x83\x88\x60\x0A\x02\0LOOK\0\x88\x60\x0A\x02\0\xA4\x60"].concat();
        let facts = [&b"\x08_BIF"[..], &numbers(facts)].concat();
        let device = long(&[b"BAT0\x08_HID\x0C\x41\xD0\x0C\x0A\x08LOOK\0\x08_STA", there, &facts, &method(b"_BST", 0, &looks)]);
        list(2, &[&[0x10], &long(&[b"\\_SB_", &[0x5B, 0x82], &device])])
    }

    fn first(all: &[u8]) -> Option<State> {
        let mut n = Names::new(parts(all));
        let device = batteries(&mut n).pop()?;
        look(&mut n, &device)
    }

    #[test]
    fn it_says_how_full_it_is() {
        let some = |percent, says| Some(State { percent, says });
        let facts = [0, 200, 100, 1, 12_000];
        let mut all = battery(&[0x0A, 0x1F], &facts, &[1, 10, 21, 12_000]);
        let size = all.len() as u32;
        all[4..8].copy_from_slice(&size.to_le_bytes());
        let mut n = Names::new(parts(&all));
        let device = batteries(&mut n).pop().unwrap();
        // It gets less each time, so the code really runs.
        assert_eq!([look(&mut n, &device), look(&mut n, &device)], [some(20, "Discharging"), some(19, "Discharging")]);

        let with = |there: &[u8], facts: &[u32], state: &[u32]| {
            let mut all = battery(there, facts, state);
            let size = all.len() as u32;
            all[4..8].copy_from_slice(&size.to_le_bytes());
            first(&all)
        };
        assert_eq!(with(&[0x0A, 0x1F], &facts, &[2, 10, 51, 0]), some(50, "Charging"));
        assert_eq!(with(&[0x0A, 0x1F], &facts, &[0, 10, 101, 0]), some(100, "Full"));
        assert_eq!(with(&[0x0A, 0x1F], &facts, &[0, 10, 999, 0]), some(100, "Full"));
        assert_eq!(with(&[0x0A, 0x1F], &[0, 200, u32::MAX], &[1, 10, 101, 0]), some(50, "Discharging"));
        // An empty list says nothing about being there.
        assert_eq!(with(&[0x12, 2, 0], &facts, &[1, 10, 21, 0]), some(20, "Discharging"));
        // It is not there, or it says nonsense.
        assert_eq!(with(&[0x0A, 0x0F], &facts, &[1, 10, 21, 0]), None);
        assert_eq!(with(&[0x0A, 0x1F], &[0, 0, 0], &[1, 10, 21, 0]), None);
        assert_eq!(with(&[0x0A, 0x1F], &[], &[1, 10, 21, 0]), None);
        assert_eq!(with(&[0x0A, 0x1F], &facts, &[1, 10, u32::MAX, 0]), None);
        assert_eq!(with(&[0x0A, 0x1F], &facts, &[1]), None);
    }

    #[test]
    fn a_damaged_list_does_no_harm() {
        let mut good = battery(&[0x0A, 0x1F], &[0, 100, 100], &[1, 10, 21, 0]);
        let size = good.len() as u32;
        good[4..8].copy_from_slice(&size.to_le_bytes());
        assert!(first(&good).is_some());
        for end in 0..good.len() {
            let _ = first(&good[..end]);
        }
        let mut x = 88_172_645_463_325_252_u64;
        let mut next = |most: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as usize % most
        };
        for _ in 0..3000 {
            let mut bad = good.clone();
            for _ in 0..=next(4) {
                bad[next(good.len())] = next(256) as u8;
            }
            let _ = first(&bad);
        }
    }
}
