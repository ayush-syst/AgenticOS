//! The driver for a network card of kind "virtio". It knows nothing but packets.
use crate::manager::{Service, serve};
use crate::virtio::{DATA, Virtio};
use crate::{Answer, Handle, send};
use alloc::vec;
use alloc::vec::Vec;

/// It tells us its own number, and about the cable.
const HAS_NUMBER: u64 = 1 << 5;
const HAS_CABLE: u64 = 1 << 16;

/// Each packet has its own place in the memory, in the first list or in the second.
const PLACE: usize = 2048;
const PLACES: usize = 64;
const BEGIN: usize = 2 * DATA;
pub const SHARED: usize = BEGIN + 2 * PLACES * PLACE;
/// Before each packet, the device wants to know things that we don't use.
const HEAD: usize = 12;
/// The largest packet, and the smallest one that can mean something.
pub const MOST: usize = 1514;
pub const LEAST: usize = 14;

struct Card {
    v: Virtio,
    /// Places where nobody waits to be sent.
    free: Vec<u16>,
    cable: bool,
}

/// A client gets each packet that comes, and sends its own. A message with `NEWS` bytes is no packet:
/// if there is a cable, and then the number of the card.
pub const NEWS: usize = 7;

pub fn run(control: &Handle, given: [Handle; 3], parts: [u64; 5]) -> Answer<()> {
    let mut v = Virtio::start(given, parts, HAS_NUMBER | HAS_CABLE, 2)?;
    let room = v.room.min(PLACES as u16);
    for n in 0..room {
        v.order_in(0, n, &[(place(0, n), PLACE, true)]);
    }
    let mut c = Card { v, free: (0..room).collect(), cable: false };
    c.cable = c.has_cable();
    serve(control, &mut c)
}

fn place(list: usize, n: u16) -> usize {
    BEGIN + (list * PLACES + n as usize) * PLACE
}

impl Card {
    fn has_cable(&self) -> bool {
        self.v.features & HAS_CABLE == 0 || self.v.own::<u16>(6) & 1 == 1
    }

    fn news(&self) -> Vec<u8> {
        let mut all = vec![self.cable.into()];
        // Without a number of its own, it gets one that nobody else sells.
        all.extend(if self.v.features & HAS_NUMBER != 0 { self.v.own::<[u8; 6]>(0) } else { [2, 0, 0, 0, 0, 1] });
        all
    }
}

impl Service for Card {
    fn event(&self) -> Option<&Handle> {
        Some(&self.v.event)
    }

    fn happened(&mut self, clients: &[Handle]) {
        self.v.quiet();
        // Whoever does not take the packets loses them. That is usual in a network.
        let tell = |bytes: &[u8]| clients.iter().for_each(|c| _ = send(c, bytes, vec![]));
        while let Some((n, size)) = self.v.done_in(0) {
            let at = place(0, n);
            if (HEAD + LEAST..=HEAD + MOST).contains(&size) {
                let mut packet = vec![0; size - HEAD];
                self.v.shared.read(at + HEAD, &mut packet);
                tell(&packet);
            }
            self.v.order_in(0, n, &[(at, PLACE, true)]);
        }
        let cable = self.has_cable();
        if cable != self.cable {
            self.cable = cable;
            tell(&self.news());
        }
    }

    fn comes(&mut self, who: &Handle, _: &str) {
        let _ = send(who, &self.news(), vec![]);
    }

    fn message(&mut self, _: &Handle, packet: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        while let Some((n, _)) = self.v.done_in(1) {
            self.free.push(n);
        }
        if (LEAST..=MOST).contains(&packet.len())
            && let Some(n) = self.free.pop()
        {
            let at = place(1, n);
            self.v.shared.write(at, &[0; HEAD]);
            self.v.shared.write(at + HEAD, packet);
            self.v.order_in(1, n, &[(at, HEAD + packet.len(), false)]);
        }
        None
    }
}
