//! The firmware's lists about the computer ("ACPI"): where the clock and the power button are.
use crate::number;

/// A list says how long it is. A wrong one must not lead us through the whole memory.
fn list<'a>(at: u64, bytes: &mut impl FnMut(u64, usize) -> &'a [u8]) -> Option<&'a [u8]> {
    let size = number::<4>(bytes(at, 8), 4)? as usize;
    (36..1 << 20).contains(&size).then(|| bytes(at, size)).filter(|l| l.len() == size)
}

/// All lists. `bytes` gives this many bytes at a place in the memory.
fn all<'a>(root: u64, mut bytes: impl FnMut(u64, usize) -> &'a [u8]) -> Option<impl Iterator<Item = &'a [u8]>> {
    if !bytes(root, 8).starts_with(b"RSD PTR ") {
        return None;
    }
    let first = number::<8>(bytes(root, 36), 24)?;
    Some(list(first, &mut bytes)?.get(36..)?.as_chunks::<8>().0.iter().filter_map(move |at| list(u64::from_le_bytes(*at), &mut bytes)))
}

/// Finds a list by its name.
pub fn find<'a>(root: u64, name: &[u8; 4], bytes: impl FnMut(u64, usize) -> &'a [u8]) -> Option<&'a [u8]> {
    all(root, bytes)?.find(|l| l.starts_with(name))
}

/// Puts all lists with code into `to`, the main one ("DSDT") first. How many there are.
pub fn code<'a>(root: u64, to: &mut [&'a [u8]], mut bytes: impl FnMut(u64, usize) -> &'a [u8]) -> usize {
    // Only this list says where the main one is, in a new way or in the old one.
    let main = find(root, b"FACP", &mut bytes).and_then(|l| number::<8>(l, 140).filter(|at| *at != 0).or_else(|| number::<4>(l, 40)));
    let main = main.and_then(|at| list(at, &mut bytes)).filter(|l| l.starts_with(b"DSDT"));
    let Some(main) = main else { return 0 };
    let others = all(root, bytes).into_iter().flatten().filter(|l| l.starts_with(b"SSDT"));
    to.iter_mut().zip([main].into_iter().chain(others)).map(|(to, l)| *to = l).count()
}

/// The numbers of all processors that one can use ("MADT").
pub fn processors(list: &[u8]) -> impl Iterator<Item = u32> {
    let mut rest = list.get(44..).unwrap_or_default();
    core::iter::from_fn(move || {
        loop {
            let (one, more) = rest.split_at_checked((*rest.get(1)?).max(2).into())?;
            rest = more;
            let n = |at| number::<4>(one, at).unwrap_or(0) as u32;
            match one[0] {
                0 if n(4) & 1 == 1 => return Some(one[3].into()),
                9 if n(8) & 1 == 1 => return Some(n(4)),
                _ => {}
            }
        }
    })
}

/// Which old interrupt line arrives where ("MADT").
#[derive(Debug, PartialEq)]
pub struct Lines {
    /// The place of the chip that collects them.
    pub at: u64,
    /// Where each line arrives, if it is quick: it says something only once.
    pub to: [Option<u8>; 16],
}

impl Lines {
    pub fn read(list: &[u8]) -> Option<Lines> {
        let mut lines = Lines { at: 0, to: core::array::from_fn(|n| Some(n as u8)) };
        let mut rest = list.get(44..)?;
        while let [kind, size, ..] = *rest
            && size >= 2
        {
            let (one, more) = rest.split_at_checked(size.into())?;
            let n = |at| number::<4>(one, at).unwrap_or(0) as u32;
            match kind {
                // Only the first chip has the old lines.
                1 if n(8) == 0 => lines.at = n(4).into(),
                2 => {
                    let quick = number::<2>(one, 8)? >> 2 & 3 != 3;
                    *lines.to.get_mut(usize::from(one[3]))? = u8::try_from(n(4)).ok().filter(|to| quick && *to < 24);
                }
                _ => {}
            }
            rest = more;
        }
        (lines.at != 0).then_some(lines)
    }
}

/// Numbers of ports ("FADT").
#[derive(Debug, PartialEq)]
pub struct Power {
    /// What has happened. The same bits say in `wanted` what the computer has to notice.
    pub happened: u16,
    pub wanted: u16,
    pub control: u16,
    /// It counts 3,579,545 times in a second, up to this number.
    pub clock: u16,
    pub clock_end: u32,
    /// This value to this port gives us the control.
    pub ours: (u16, u8),
}

pub const BUTTON: u16 = 1 << 8;
pub const CLOCK: u32 = 3_579_545;

impl Power {
    pub fn read(list: &[u8]) -> Option<Power> {
        let port = |at: usize| number::<4>(list, at).map(|n| n as u16);
        let happened = port(56)?;
        let clock = port(76)?;
        let long = number::<4>(list, 112)? >> 8 & 1 == 1;
        (happened != 0 && clock != 0).then_some(Power {
            happened,
            wanted: happened + number::<1>(list, 88)? as u16 / 2,
            control: port(64)?,
            clock,
            clock_end: if long { u32::MAX } else { 0xFF_FFFF },
            ours: (port(48)?, number::<1>(list, 52)? as u8),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_lines_arrive_where_the_list_says() {
        let mut list = vec![0; 44];
        list.extend([0, 8, 0, 0, 1, 0, 0, 0]); // a processor
        list.extend([1, 12, 0, 0, 0, 0, 0xC0, 0xFE, 0, 0, 0, 0]);
        list.extend([1, 12, 0, 0, 0, 0, 0xD0, 0xFE, 24, 0, 0, 0]);
        list.extend([2, 10, 0, 0, 2, 0, 0, 0, 0, 0]);
        list.extend([2, 10, 0, 9, 9, 0, 0, 0, 13, 0]); // a slow one
        let lines = Lines::read(&list).unwrap();
        assert_eq!((lines.at, lines.to[0], lines.to[1], lines.to[9], lines.to[12]), (0xFEC0_0000, Some(2), Some(1), None, Some(12)));
        for end in 0..list.len() {
            let _ = Lines::read(&list[..end]);
        }
        list.extend([7, 0]); // it has no size
        assert!(Lines::read(&list).is_some());
        assert_eq!(Lines::read(&list[..52]), None);
    }

    #[test]
    fn processors_that_are_there_count() {
        let mut list = vec![0; 44];
        list.extend([0, 8, 0, 7, 1, 0, 0, 0]);
        list.extend([0, 8, 1, 8, 0, 0, 0, 0]); // turned off
        list.extend([1, 12, 0, 0, 0, 0, 0xC0, 0xFE, 0, 0, 0, 0]);
        list.extend([0, 8, 2, 9, 3, 0, 0, 0]);
        list.extend([9, 16, 0, 0, 44, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]); // the new kind
        assert_eq!(processors(&list).collect::<Vec<_>>(), [7, 9, 300]);
        for end in 0..list.len() {
            assert!(processors(&list[..end]).count() < 3);
        }
        list.extend([0, 0, 0, 0]); // no size: it still ends
        assert_eq!(processors(&list).count(), 3);
    }

    #[test]
    fn the_right_list_is_found() {
        let mut m = vec![0; 0x400];
        let mut set = |at: usize, bytes: &[u8]| m[at..at + bytes.len()].copy_from_slice(bytes);
        set(0, b"RSD PTR ");
        set(24, &0x40u64.to_le_bytes());
        set(0x40, b"XSDT");
        set(0x44, &(36u32 + 16).to_le_bytes());
        set(0x40 + 36, &0x100u64.to_le_bytes());
        set(0x40 + 44, &0x200u64.to_le_bytes());
        set(0x100, b"OTHR");
        set(0x104, &36u32.to_le_bytes());
        set(0x200, b"FACP");
        set(0x204, &120u32.to_le_bytes());
        for (at, value) in [(48, 0xB2), (56, 0x600), (64, 0x604), (76, 0x608), (112, 1u32 << 8)] {
            set(0x200 + at, &value.to_le_bytes());
        }
        set(0x200 + 52, &[2]);
        set(0x200 + 88, &[4]);
        let bytes = |at: u64, size: usize| &m[at as usize..at as usize + size];
        let list = find(0, b"FACP", bytes).unwrap();
        let power = Power { happened: 0x600, wanted: 0x602, control: 0x604, clock: 0x608, clock_end: u32::MAX, ours: (0xB2, 2) };
        assert_eq!(Power::read(list), Some(power));
        assert_eq!(Power::read(&list[..80]), None);
        // The lists with code: the main one, and one more. Without the main one, there are none.
        let mut m = m.clone();
        let mut set = |at: usize, bytes: &[u8]| m[at..at + bytes.len()].copy_from_slice(bytes);
        set(0x100, b"SSDT");
        set(0x200 + 40, &0x300u32.to_le_bytes());
        set(0x300, b"DSDT");
        set(0x304, &40u32.to_le_bytes());
        let with_code = |m: &[u8]| {
            let mut all = [&[][..]; 3];
            let count = code(0, &mut all, |at, size| &m[at as usize..at as usize + size]);
            all[..count].iter().map(|l| (l[0], l.len())).collect::<Vec<_>>()
        };
        assert_eq!(with_code(&m), [(b'D', 40), (b'S', 36)]);
        m[0x300] = 0;
        assert_eq!(with_code(&m), []);
        // The main list goes on where there is no memory.
        assert!(find(0, b"FACP", |at, size| if size == 52 { &[] } else { bytes(at, size) }).is_none());
        assert!(find(0, b"NONE", bytes).is_none() && find(8, b"FACP", bytes).is_none());
    }
}
