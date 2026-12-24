//! What all "virtio" devices of a virtual machine have in common: how they start, and one list of
//! orders in memory that both sides see.
use crate::machine::Shared;
use crate::{Answer, Handle, now, sleep, wait};
use core::sync::atomic::{Ordering, fence};
use os_core::abi::{NEVER, Wait, error, news};
use os_core::pages::PAGE;

/// Orders are in the first page, the device's answers in the second. Behind them is room for data.
pub const SHARED: usize = 16 * PAGE;
pub const DATA: usize = 2 * PAGE;
const ANSWERS: usize = PAGE;
const MOST: u16 = 64;
/// Where the list of new orders begins, behind the orders.
const NEW: usize = 16 * MOST as usize;

pub struct Virtio {
    device: Shared,
    pub shared: Shared,
    /// Where the shared memory is for the device.
    at: u64,
    pub event: Handle,
    common: usize,
    bell: usize,
    own: usize,
    /// So many orders fit.
    pub room: u16,
    /// So many orders are out, and so many answers we have seen.
    out: u16,
    seen: u16,
    pub features: u64,
}

/// One piece of an order: where, how long, and if the device writes there.
pub type Piece = (usize, usize, bool);

impl Virtio {
    /// `wanted`: which of its abilities we use.
    pub fn start([memory, event, shared]: [Handle; 3], [common, notify, factor, own, at]: [u64; 5], wanted: u64) -> Answer<Virtio> {
        let device = Shared::new(&memory)?;
        let shared = Shared::new(&shared)?;
        let mut v = Virtio { device, shared, at, event, common: common as usize, bell: 0, own: own as usize, room: 0, out: 0, seen: 0, features: 0 };
        // An older driver may have ended in the middle of something. Forget all that.
        v.set(20, 0u8);
        let until = now() + 10_000_000_000;
        while v.get::<u8>(20) != 0 {
            if now() > until {
                return Err(error::TIME);
            }
            sleep(1_000_000);
        }
        // SAFETY of the order: the device looks there again only after its start.
        v.shared.write(0, &[0; DATA]);
        v.set(20, 3u8);
        let there = [0u32, 1].map(|n| {
            v.set(0, n);
            u64::from(v.get::<u32>(4))
        });
        v.features = (there[0] | there[1] << 32) & (wanted | 1 << 32);
        for n in [0u32, 1] {
            v.set(8, n);
            v.set(12, (v.features >> (32 * n)) as u32);
        }
        v.set(20, 11u8);
        if v.features >> 32 & 1 == 0 || v.get::<u8>(20) & 8 == 0 {
            return Err(error::VALUE);
        }
        v.set(16, u16::MAX);
        v.set(22, 0u16);
        v.room = v.get::<u16>(24).min(MOST);
        if v.room == 0 {
            return Err(error::VALUE);
        }
        v.set(24, v.room);
        v.set(26, 0u16);
        for (to, from) in [(32, 0), (40, NEW), (48, ANSWERS)] {
            let place = at + from as u64;
            v.set(to, place as u32);
            v.set(to + 4, (place >> 32) as u32);
        }
        v.bell = notify as usize + v.get::<u16>(30) as usize * factor as usize;
        v.set(28, 1u16);
        v.set(20, 15u8);
        Ok(v)
    }

    fn get<T: Copy>(&self, at: usize) -> T {
        self.device.get(self.common + at)
    }

    fn set<T: Copy>(&self, at: usize, value: T) {
        self.device.set(self.common + at, value);
    }

    /// Something that only this kind of device has.
    pub fn own<T: Copy>(&self, at: usize) -> T {
        self.device.get(self.own + at)
    }

    /// Puts an order at place `first` of the list, and the next places if it has more pieces.
    pub fn order(&mut self, first: u16, pieces: &[Piece]) {
        for (n, (from, size, write)) in pieces.iter().enumerate() {
            let at = 16 * (first as usize + n);
            let last = n + 1 == pieces.len();
            self.shared.set(at, self.at + *from as u64);
            self.shared.set(at + 8, *size as u32);
            self.shared.set(at + 12, u16::from(!last) | u16::from(*write) << 1);
            self.shared.set(at + 14, first + n as u16 + 1);
        }
        self.shared.set(NEW + 4 + 2 * (self.out % self.room) as usize, first);
        self.out = self.out.wrapping_add(1);
        // The device must see the order before it sees that there is one.
        fence(Ordering::SeqCst);
        self.shared.set(NEW + 2, self.out);
        fence(Ordering::SeqCst);
        self.device.set(self.bell, 0u16);
    }

    /// The place in the list of an order that is done.
    pub fn done(&mut self) -> Option<u16> {
        if self.shared.get::<u16>(ANSWERS + 2) == self.seen {
            return None;
        }
        fence(Ordering::SeqCst);
        let n = self.shared.get::<u32>(ANSWERS + 4 + 8 * (self.seen % self.room) as usize);
        self.seen = self.seen.wrapping_add(1);
        u16::try_from(n).ok().filter(|n| *n < self.room)
    }

    /// From now on, only a new interrupt counts. Look for answers after this.
    pub fn quiet(&self) {
        let _ = ask!(SET, self.event.0, 0);
    }

    /// Sleeps until an order is done.
    pub fn finish(&mut self) -> u16 {
        loop {
            self.quiet();
            if let Some(n) = self.done() {
                return n;
            }
            let _ = wait(&mut [Wait { handle: self.event.0, want: news::SET, got: 0 }], NEVER);
        }
    }
}
