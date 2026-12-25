//! The right to use devices, and the list of devices on the PCI bus. Only the first program has it.
use crate::{Answer, Handle, map};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{BUTTON, MESSAGE_LINE, right};
use os_core::pages::PAGE;

/// Memory that others also read and write: a device, or another program.
pub struct Shared {
    at: *mut u8,
    size: usize,
}

impl Shared {
    pub fn new(memory: &Handle) -> Answer<Shared> {
        let size = crate::size(memory)?;
        Ok(Shared { at: map(memory, size, right::READ | right::WRITE)?, size })
    }

    fn place<T>(&self, at: usize) -> *mut T {
        assert!(at.is_multiple_of(align_of::<T>()) && at.checked_add(size_of::<T>()).is_some_and(|end| end <= self.size), "outside: {at:x}");
        self.at.wrapping_add(at).cast()
    }

    /// Only for numbers.
    pub fn get<T: Copy>(&self, at: usize) -> T {
        // SAFETY: `place` has checked it, and all bytes are good numbers.
        unsafe { self.place::<T>(at).read_volatile() }
    }

    pub fn set<T: Copy>(&self, at: usize, value: T) {
        // SAFETY: the same.
        unsafe { self.place::<T>(at).write_volatile(value) }
    }

    pub fn read(&self, at: usize, to: &mut [u8]) {
        assert!(at.checked_add(to.len()).is_some_and(|end| end <= self.size));
        // SAFETY: just checked. Whoever changes it at the same time only makes other numbers of it.
        unsafe { self.at.add(at).copy_to_nonoverlapping(to.as_mut_ptr(), to.len()) }
    }

    pub fn write(&self, at: usize, from: &[u8]) {
        assert!(at.checked_add(from.len()).is_some_and(|end| end <= self.size));
        // SAFETY: the same.
        unsafe { self.at.add(at).copy_from_nonoverlapping(from.as_ptr(), from.len()) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: nobody can use it without us.
        let _ = unsafe { crate::unmap(self.at, self.size) };
    }
}

pub struct Ports(pub Handle);

impl Ports {
    pub fn get(&self, at: u16, size: u8) -> u32 {
        ask!(IN, self.0.0, at, size).unwrap_or(u64::MAX) as u32
    }

    pub fn set(&self, at: u16, size: u8, value: u32) {
        let _ = ask!(OUT, self.0.0, at, size, value);
    }
}

pub struct Machine(pub Handle);

impl Machine {
    pub fn ports(&self, first: u16, count: u16) -> Answer<Ports> {
        ask!(PORTS, self.0.0, first, count).map(|h| Ports(Handle(h as u32)))
    }

    pub fn device(&self, place: u64, size: u64) -> Answer<Handle> {
        ask!(DEVICE, self.0.0, place, size).map(|h| Handle(h as u32))
    }

    /// Memory in one piece for a device, and its place.
    pub fn shared(&self, size: usize) -> Answer<(Handle, u64)> {
        let mut place = 0u64;
        let h = ask!(SHARED, self.0.0, size, &raw mut place)?;
        Ok((Handle(h as u32), place))
    }

    /// One of the old interrupt lines.
    pub fn line(&self, line: u8) -> Answer<Handle> {
        ask!(INTERRUPT, self.0.0, line, 0).map(|h| Handle(h as u32))
    }

    /// The power button.
    pub fn button(&self) -> Answer<Handle> {
        ask!(INTERRUPT, self.0.0, BUTTON, 0).map(|h| Handle(h as u32))
    }

    /// All lists of the firmware that have code, only to read.
    pub fn lists(&self) -> Answer<Handle> {
        Handle(ask!(LISTS, self.0.0)? as u32).copy(right::READ | right::COPY | right::GIVE)
    }

    /// An interrupt that comes as a message: this value to this address.
    fn message(&self) -> Answer<(Handle, [u64; 2])> {
        let mut to = [0u64; 2];
        let h = ask!(INTERRUPT, self.0.0, MESSAGE_LINE, to.as_mut_ptr())?;
        Ok((Handle(h as u32), to))
    }
}

impl Machine {
    /// The date and time of the computer's own clock, in seconds since 1970. It goes on without power.
    pub fn date(&self) -> Answer<u64> {
        let ports = self.ports(0x70, 2)?;
        let get = |n: u32| {
            ports.set(0, 1, n);
            ports.get(1, 1) as u8
        };
        // It changes its numbers one after the other, so two looks must be the same.
        let look = || [0, 2, 4, 7, 8, 9, 0x0B].map(get);
        let mut last = look();
        for _ in 0..100_000 {
            let new = look();
            if new == last && get(0x0A) & 0x80 == 0 {
                return Ok(seconds(new));
            }
            last = new;
        }
        Err(os_core::abi::error::TIME)
    }
}

/// Seconds, minutes, hours, day, month, year without the century, and how these are written.
fn seconds([s, m, h, day, month, year, how]: [u8; 7]) -> u64 {
    let n = |b: u8| u64::from(if how & 4 == 0 { (b >> 4) * 10 + (b & 15) } else { b });
    let mut hour = n(h & 0x7F);
    if how & 2 == 0 {
        hour = hour % 12 + if h & 0x80 != 0 { 12 } else { 0 };
    }
    let (year, month) = (2000 + n(year), n(month));
    // The year begins in March here, so the day that some years have more is the last one.
    let (y, late) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * late + 2) / 5 + n(day) - 1 - 719_468;
    ((days * 24 + hour) * 60 + n(m)) * 60 + n(s)
}

/// The two ports that lead to the settings of all PCI devices.
pub struct Pci(Ports);

/// One device: its number on the bus.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Device(u32);

impl Pci {
    pub fn new(m: &Machine) -> Answer<Pci> {
        m.ports(0xCF8, 8).map(Pci)
    }

    fn get(&self, d: Device, at: u32) -> u32 {
        self.0.set(0, 4, 1 << 31 | d.0 | at & 0xFC);
        self.0.get(4, 4)
    }

    fn set(&self, d: Device, at: u32, value: u32) {
        self.0.set(0, 4, 1 << 31 | d.0 | at & 0xFC);
        self.0.set(4, 4, value);
    }

    pub fn all(&self) -> Vec<Device> {
        let (mut found, mut buses, mut seen) = (vec![], vec![0], 0);
        while let Some(bus) = buses.get(seen).copied() {
            seen += 1;
            for n in 0..32 {
                for part in 0..8 {
                    let d = Device(bus << 16 | n << 11 | part << 8);
                    let there = self.get(d, 0) & 0xFFFF != 0xFFFF;
                    let kind = self.get(d, 12) >> 16 & 0xFF;
                    if there {
                        found.push(d);
                        // A bridge to another bus.
                        let next = self.get(d, 24) >> 8 & 0xFF;
                        if kind & 0x7F == 1 && !buses.contains(&next) {
                            buses.push(next);
                        }
                    }
                    if part == 0 && (!there || kind & 0x80 == 0) {
                        break;
                    }
                }
            }
        }
        found
    }

    /// The kind of a "virtio" device, such as 2 for a disk.
    pub fn virtio(&self, d: Device) -> Option<u32> {
        let id = self.get(d, 0);
        match id >> 16 {
            _ if id & 0xFFFF != 0x1AF4 => None,
            0x1000..=0x103F => Some(self.get(d, 0x2C) >> 16),
            kind @ 0x1040..=0x107F => Some(kind - 0x1040),
            _ => None,
        }
    }

    /// Places of the additional settings with this number.
    fn more(&self, d: Device, id: u32) -> Vec<u32> {
        let mut found = vec![];
        let mut at = if self.get(d, 4) >> 20 & 1 == 1 { self.get(d, 0x34) & 0xFC } else { 0 };
        for _ in 0..48 {
            if at == 0 {
                break;
            }
            let head = self.get(d, at);
            if head & 0xFF == id {
                found.push(at);
            }
            at = head >> 8 & 0xFC;
        }
        found
    }

    /// Place and size of a part of the device's memory.
    fn memory(&self, d: Device, n: u32) -> Option<(u64, u64)> {
        let at = 0x10 + 4 * n;
        let low = self.get(d, at);
        if n > 5 || low & 1 == 1 {
            return None; // ports
        }
        let long = low >> 1 & 3 == 2;
        let place = u64::from(low & !15) | if long { u64::from(self.get(d, at + 4)) << 32 } else { 0 };
        // The device says its size when we write only ones. Meanwhile it must not use its memory.
        let on = self.get(d, 4) & 0xFFFF;
        self.set(d, 4, on & !7);
        self.set(d, at, u32::MAX);
        let size = u64::from((!(self.get(d, at) & !15)).wrapping_add(1));
        self.set(d, at, low);
        self.set(d, 4, on);
        (place != 0 && size != 0).then_some((place, size))
    }

    /// Whether the device may use the memory of the computer. Without this, it is quiet.
    pub fn may_work(&self, d: Device, may: bool) {
        self.set(d, 4, self.get(d, 4) & 0xFFFF & !4 | 2 | if may { 4 } else { 0 });
    }

    /// Its first interrupt comes as a message.
    fn interrupts(&self, m: &Machine, d: Device) -> Option<Handle> {
        let at = *self.more(d, 0x11).first()?;
        let list = self.get(d, at + 4);
        let (place, size) = self.memory(d, list & 7)?;
        self.may_work(d, false);
        let memory = Shared::new(&m.device(place, size.next_multiple_of(PAGE as u64)).ok()?).ok()?;
        let (event, [to, value]) = m.message().ok()?;
        let list = (list & !7) as usize;
        for (n, value) in [to as u32, (to >> 32) as u32, value as u32, 0].into_iter().enumerate() {
            memory.set(list + 4 * n, value);
        }
        self.set(d, at, self.get(d, at) & 0x3FFF_FFFF | 1 << 31);
        Some(event)
    }

    /// All that a driver for this device needs: its memory, its interrupt, and where the parts are.
    /// `shared`: so much memory it gets that the device uses, too.
    pub fn open(&self, m: &Machine, d: Device, shared: usize) -> Option<(Vec<Handle>, [u64; 5])> {
        let mut parts = [None; 5];
        let mut factor = 0;
        for at in self.more(d, 9) {
            let kind = self.get(d, at) >> 24;
            let one = (self.get(d, at + 4) & 0xFF, self.get(d, at + 8));
            if let Some(part) = parts.get_mut(kind as usize) {
                part.get_or_insert(one);
                if kind == 2 {
                    factor = self.get(d, at + 16);
                }
            }
        }
        let [_, common, notify, _, own] = parts;
        let (common, notify, own) = (common?, notify?, own?);
        if common.0 != notify.0 || common.0 != own.0 {
            return None; // no device that we know does this
        }
        let (place, size) = self.memory(d, common.0)?;
        let event = self.interrupts(m, d)?;
        let memory = m.device(place, size.next_multiple_of(PAGE as u64)).ok()?;
        let (shared, at) = m.shared(shared).ok()?;
        Some((vec![memory, event, shared], [common.1.into(), notify.1.into(), factor.into(), own.1.into(), at]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right() {
        assert_eq!(seconds([0, 0, 0, 1, 1, 0, 6]), 946_684_800, "the year 2000");
        assert_eq!(seconds([0x59, 0x59, 0x23, 0x29, 0x02, 0x24, 2]), 1_709_251_199, "29 February 2024");
        assert_eq!(seconds([5, 30, 0x80 | 12, 25, 12, 26, 4]), 1_798_201_805, "noon");
        assert_eq!(seconds([5, 30, 12, 25, 12, 26, 4]), 1_798_158_605, "midnight");
    }
}
