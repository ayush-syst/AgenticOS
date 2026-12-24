//! Our own kernel as the firmware put it into the memory ("PE" format): its parts, and how it can
//! move to another address.
use crate::number;

#[derive(Debug, PartialEq)]
pub struct Part {
    pub at: usize,
    pub size: usize,
    pub write: bool,
    pub run: bool,
}

fn head(image: &[u8]) -> Option<usize> {
    let at = number::<4>(image, 0x3C)? as usize;
    // "PE", and then the mark for 64 bits.
    (number::<4>(image, at)? == 0x4550 && number::<2>(image, at + 24)? == 0x20B).then_some(at)
}

pub fn parts(image: &[u8]) -> Option<impl Iterator<Item = Part>> {
    let at = head(image)?;
    let (count, first) = (number::<2>(image, at + 6)? as usize, at + 24 + number::<2>(image, at + 20)? as usize);
    let list = image.get(first..first + 40 * count)?;
    Some(list.as_chunks::<40>().0.iter().map(|s| {
        let n = |at| number::<4>(s, at).unwrap_or(0);
        Part { at: n(12) as usize, size: n(8) as usize, write: n(36) >> 31 & 1 == 1, run: n(36) >> 29 & 1 == 1 }
    }))
}

/// How much memory the program needs, where it wants to be, and where it begins.
pub struct Size {
    pub all: usize,
    pub base: u64,
    pub first: usize,
}

pub fn size(image: &[u8]) -> Option<Size> {
    let at = head(image)?;
    let n = |to| number::<4>(image, at + 24 + to).map(|n| n as usize);
    Some(Size { all: n(56)?, base: number::<8>(image, at + 24 + 24)?, first: n(16)? })
}

/// Puts the program from a file into the memory `to`, which is all zero, as it will be at `address`.
pub fn spread(file: &[u8], to: &mut [u8], address: u64) -> Option<()> {
    let at = head(file)?;
    let (count, first) = (number::<2>(file, at + 6)? as usize, at + 24 + number::<2>(file, at + 20)? as usize);
    let heads = first + 40 * count;
    to.get_mut(..heads)?.copy_from_slice(file.get(..heads)?);
    for s in file.get(first..heads)?.as_chunks::<40>().0 {
        let n = |at| number::<4>(s, at).map(|n| n as usize);
        let size = n(8)?.min(n(16)?);
        to.get_mut(n(12)?..n(12)?.checked_add(size)?)?.copy_from_slice(file.get(n(20)?..n(20)?.checked_add(size)?)?);
    }
    let base = size(file)?.base;
    moved(to, address.wrapping_sub(base))
}

/// Changes all addresses inside the image, because it goes on running `by` bytes further.
pub fn moved(image: &mut [u8], by: u64) -> Option<()> {
    let at = head(image)?;
    let (mut at, size) = (number::<4>(image, at + 24 + 112 + 40)? as usize, number::<4>(image, at + 24 + 112 + 44)? as usize);
    let end = at + size;
    while at + 8 <= end {
        let (page, size) = (number::<4>(image, at)? as usize, number::<4>(image, at + 4)? as usize);
        if size < 8 {
            return None;
        }
        for n in (at + 8..at + size).step_by(2) {
            let one = number::<2>(image, n)? as usize;
            match one >> 12 {
                0 => {} // it only fills up the list
                10 => {
                    let to = page + (one & 0xFFF);
                    let new = number::<8>(image, to)?.wrapping_add(by);
                    image.get_mut(to..to + 8)?.copy_from_slice(&new.to_le_bytes());
                }
                _ => return None,
            }
        }
        at += size;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_image_is_read_and_moved() {
        let mut i = vec![0; 0x3000];
        let mut set = |at: usize, bytes: &[u8]| i[at..at + bytes.len()].copy_from_slice(bytes);
        set(0x3C, &[0x40]);
        set(0x40, b"PE\0\0");
        set(0x46, &[2]);
        set(0x54, &[0xF0]);
        set(0x58, &[0x0B, 2]);
        set(0x58 + 152, &0x2000u32.to_le_bytes()); // the list of addresses
        set(0x58 + 156, &12u32.to_le_bytes());
        set(0x148 + 8, &0x123u32.to_le_bytes());
        set(0x148 + 12, &0x1000u32.to_le_bytes());
        set(0x148 + 36, &0x6000_0020u32.to_le_bytes());
        set(0x170 + 8, &0x10u32.to_le_bytes());
        set(0x170 + 12, &0x2000u32.to_le_bytes());
        set(0x170 + 36, &0xC000_0040u32.to_le_bytes());
        set(0x1008, &0x40_1234u64.to_le_bytes());
        set(0x2000, &0x1000u32.to_le_bytes());
        set(0x2004, &12u32.to_le_bytes());
        set(0x2008, &0xA008u16.to_le_bytes());
        let all: Vec<Part> = parts(&i).unwrap().collect();
        assert_eq!(all, [Part { at: 0x1000, size: 0x123, write: false, run: true }, Part { at: 0x2000, size: 0x10, write: true, run: false }]);
        moved(&mut i, 0xFFFF_FFFF_0000_0000).unwrap();
        assert_eq!(number::<8>(&i, 0x1008), Some(0xFFFF_FFFF_0040_1234));
        // The same as a file, with both parts next to each other.
        let mut file = i[..0x200].to_vec();
        file.extend(&i[0x1000..0x1200]);
        file.extend(&i[0x2000..0x2010]);
        let mut set = |at: usize, n: u32| file[at..at + 4].copy_from_slice(&n.to_le_bytes());
        [(0x58 + 56, 0x3000), (0x58 + 24, 0x40_0000), (0x58 + 16, 0x1000)].iter().for_each(|(at, n)| set(*at, *n));
        [(0x148 + 16, 0x200), (0x148 + 20, 0x200), (0x170 + 16, 0x10), (0x170 + 20, 0x400)].iter().for_each(|(at, n)| set(*at, *n));
        let s = size(&file).unwrap();
        assert_eq!((s.all, s.base, s.first), (0x3000, 0x40_0000, 0x1000));
        let mut to = vec![0; s.all];
        spread(&file, &mut to, 0x50_0000).unwrap();
        assert_eq!(number::<8>(&to, 0x1008), Some(0xFFFF_FFFF_0050_1234));
        assert!((0..file.len()).all(|end| spread(&file[..end], &mut vec![0; s.all], 0).is_none()));
        assert!(spread(&file, &mut vec![0; 0x2000], 0).is_none(), "too little room");
        i[0x2009] = 0x30; // an unknown kind
        assert_eq!(moved(&mut i, 1), None);
        assert!(parts(&i[..0x100]).is_none() && parts(&[]).is_none());
    }
}
