//! The firmware's lists about the computer ("ACPI"): where the clock and the power button are.
use crate::number;

/// Finds a list by its name. `bytes` gives this many bytes at a place in the memory.
pub fn find<'a>(root: u64, name: &[u8; 4], mut bytes: impl FnMut(u64, usize) -> &'a [u8]) -> Option<&'a [u8]> {
    if !bytes(root, 8).starts_with(b"RSD PTR ") {
        return None;
    }
    let first = number::<8>(bytes(root, 36), 24)?;
    // A list says how long it is. A wrong one must not lead us through the whole memory.
    let mut list = |at: u64| {
        let size = number::<4>(bytes(at, 8), 4)? as usize;
        (36..1 << 20).contains(&size).then(|| bytes(at, size))
    };
    let all = list(first)?;
    all.get(36..)?.as_chunks::<8>().0.iter().filter_map(|at| list(u64::from_le_bytes(*at))).find(|l| l.starts_with(name))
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
        // The main list goes on where there is no memory.
        assert!(find(0, b"FACP", |at, size| if size == 52 { &[] } else { bytes(at, size) }).is_none());
        assert!(find(0, b"NONE", bytes).is_none() && find(8, b"FACP", bytes).is_none());
    }
}
