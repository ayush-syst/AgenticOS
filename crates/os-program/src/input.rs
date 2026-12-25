//! The drivers for the keyboard of a PC, and for the mouse of a virtual machine. Whoever listens gets
//! (kind, code, value) as in Linux: kind 1 is a key or a button (1: down, 0: up), kind 3 is a place
//! (code 0: across, 1: down) from 0 to 32767.
use crate::machine::Ports;
use crate::manager::{Service, serve};
use crate::virtio::{DATA, Virtio};
use crate::{Answer, Handle, now, pack, send};
use alloc::vec;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;
use os_core::abi::{Wait, error, news};

pub const KEY: u64 = 1;
pub const PLACE: u64 = 3;
/// The left button of the mouse, and the power button.
pub const BUTTON: u64 = 0x110;
pub const POWER: u64 = 116;
pub const SLEEP: u64 = 142;

struct Keys {
    ports: Ports,
    event: Handle,
    listeners: Listeners,
    /// The byte before said that this is one of the additional keys.
    more: bool,
}

/// The additional keys, and their numbers in Linux.
const MORE: [(u8, u64); 17] = [
    (0x1C, 96), (0x1D, 97), (0x35, 98), (0x38, 100), (0x47, 102), (0x48, 103), (0x49, 104), (0x4B, 105),
    (0x4D, 106), (0x4F, 107), (0x50, 108), (0x51, 109), (0x52, 110), (0x53, 111), (0x5B, 125), (0x5D, 127), (0x5F, SLEEP),
];

/// What the byte of the keyboard means. All others have the same numbers as in Linux.
fn key(more: &mut bool, byte: u8) -> Option<[u64; 3]> {
    if byte == 0xE0 {
        *more = true;
        return None;
    }
    let (code, down) = (byte & 0x7F, u64::from(byte < 0x80));
    let code = if core::mem::take(more) { MORE.iter().find(|m| m.0 == code)?.1 } else { code.into() };
    (code != 0).then_some([KEY, code, down])
}

impl Keys {
    fn write(&self, at: u16, value: u8) {
        let until = now() + 100_000_000;
        while self.ports.get(4, 1) & 2 != 0 && now() < until {}
        self.ports.set(at, 1, value.into());
    }

    fn read(&self) -> Option<u8> {
        let state = self.ports.get(4, 1);
        // Only ones: there is no such chip.
        (state != 0xFF && state & 1 != 0).then(|| self.ports.get(0, 1) as u8)
    }

    fn read_soon(&self) -> Option<u8> {
        let until = now() + 100_000_000;
        loop {
            let byte = self.read();
            if byte.is_some() || now() > until {
                return byte;
            }
        }
    }
}

pub fn keys(control: &Handle, ports: Handle, event: Handle) -> Answer<()> {
    let k = &mut Keys { ports: Ports(ports), event, listeners: Listeners::default(), more: false };
    if k.ports.get(4, 1) == 0xFF {
        return Err(error::EMPTY);
    }
    while k.read().is_some() {}
    // The keyboard, its interrupts and the old numbers of keys are on. The old mouse is off.
    k.write(4, 0x20);
    let now = k.read_soon().unwrap_or(0x45);
    k.write(4, 0x60);
    k.write(0, now & !0x12 | 0x41);
    k.write(4, 0xA7);
    k.write(4, 0xAE);
    serve(control, k)
}

/// Who hears of what happens.
#[derive(Default)]
struct Listeners {
    /// The one who may be the only one ("alone"), as long as it listens. While the computer sleeps, the
    /// house hears the keys and nobody else does: so the one that wakes it is no part of a password.
    alone: Option<u32>,
    /// What did not fit into the channels of those who are busy. It goes out when there is room.
    late: Vec<(u32, Vec<u64>)>,
}

/// So many numbers wait for one listener. They fit into one message. Whoever is away for longer misses the
/// rest.
const MOST_LATE: usize = 3 * 2000;

impl Listeners {
    fn comes(&mut self, who: &Handle, may: &str) {
        if may == "alone" {
            self.alone = Some(who.0);
        } else if self.alone == Some(who.0) {
            self.alone = None; // the one before it had this number
        }
    }

    fn gone(&mut self, who: &Handle) {
        self.late.retain(|l| l.0 != who.0);
    }

    fn of<'a>(&self, all: &'a [Handle]) -> &'a [Handle] {
        all.iter().position(|h| Some(h.0) == self.alone).map_or(all, |n| &all[n..=n])
    }

    fn tell(&mut self, clients: &[Handle], all: &[u64]) {
        if all.is_empty() {
            return;
        }
        for one in self.of(clients) {
            if let Some((_, late)) = self.late.iter_mut().find(|l| l.0 == one.0) {
                if late.len() + all.len() <= MOST_LATE {
                    late.extend(all);
                }
            } else if send(one, &pack(all), vec![]) == Err(error::FULL) {
                self.late.push((one.0, all.to_vec()));
            }
        }
    }

    fn room(&self) -> Vec<Wait> {
        self.late.iter().map(|l| Wait { handle: l.0, want: news::ROOM, got: 0 }).collect()
    }

    fn again(&mut self) {
        // The handles belong to `serve`, so they must not be closed here.
        self.late.retain(|(to, all)| send(&ManuallyDrop::new(Handle(*to)), &pack(all), vec![]) == Err(error::FULL));
    }
}

impl Service for Keys {
    fn event(&self) -> Option<&Handle> {
        Some(&self.event)
    }

    fn happened(&mut self, clients: &[Handle]) {
        let _ = ask!(SET, self.event.0, 0);
        let mut all = vec![];
        while let Some(byte) = self.read() {
            all.extend(key(&mut self.more, byte).into_iter().flatten());
        }
        self.listeners.tell(clients, &all);
    }

    fn comes(&mut self, who: &Handle, may: &str) {
        self.listeners.comes(who, may);
    }

    fn gone(&mut self, who: &Handle) {
        self.listeners.gone(who);
    }

    fn also(&self) -> Vec<Wait> {
        self.listeners.room()
    }

    fn turn(&mut self) -> Answer<()> {
        self.listeners.again();
        Ok(())
    }
}

/// The power button. `true`: nobody has heard of it yet.
struct Power(Handle, bool, Listeners);

pub fn power(control: &Handle, event: Handle) -> Answer<()> {
    serve(control, &mut Power(event, false, Listeners::default()))
}

impl Power {
    fn tell(&mut self, clients: &[Handle]) {
        self.2.tell(clients, &[KEY, POWER, 1, KEY, POWER, 0]);
        self.1 = clients.is_empty();
        if !self.1 {
            let _ = ask!(SET, self.0.0, 0);
        }
    }
}

impl Service for Power {
    /// As long as nobody has heard of it, the event stays set. So when somebody presses again, the
    /// kernel turns the computer off.
    fn event(&self) -> Option<&Handle> {
        (!self.1).then_some(&self.0)
    }

    fn happened(&mut self, clients: &[Handle]) {
        self.tell(clients);
    }

    fn comes(&mut self, who: &Handle, may: &str) {
        self.2.comes(who, may);
        if self.1 {
            self.tell(core::slice::from_ref(who));
        }
    }

    fn gone(&mut self, who: &Handle) {
        self.2.gone(who);
    }

    fn also(&self) -> Vec<Wait> {
        self.2.room()
    }

    fn turn(&mut self) -> Answer<()> {
        self.2.again();
        Ok(())
    }
}

struct Mouse(Virtio, Listeners);

/// Each thing that happened has 8 bytes.
const SIZE: usize = 8;

pub fn mouse(control: &Handle, given: [Handle; 3], parts: [u64; 5]) -> Answer<()> {
    let mut v = Virtio::start(given, parts, 0, 1)?;
    for n in 0..v.room {
        v.order(n, &[(DATA + SIZE * n as usize, SIZE, true)]);
    }
    serve(control, &mut Mouse(v, Listeners::default()))
}

impl Service for Mouse {
    fn event(&self) -> Option<&Handle> {
        Some(&self.0.event)
    }

    fn happened(&mut self, clients: &[Handle]) {
        self.0.quiet();
        let mut all = vec![];
        while let Some(n) = self.0.done() {
            let at = DATA + SIZE * n as usize;
            let (kind, code, value) = (self.0.shared.get::<u16>(at), self.0.shared.get::<u16>(at + 2), self.0.shared.get::<u32>(at + 4));
            if [KEY, PLACE].contains(&kind.into()) {
                all.extend([u64::from(kind), code.into(), value.into()]);
            }
            self.0.order(n, &[(at, SIZE, true)]);
        }
        self.1.tell(clients, &all);
    }

    fn gone(&mut self, who: &Handle) {
        self.1.gone(who);
    }

    fn also(&self) -> Vec<Wait> {
        self.1.room()
    }

    fn turn(&mut self) -> Answer<()> {
        self.1.again();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_of_the_keyboard_are_keys() {
        let more = &mut false;
        let all: Vec<_> = [0x1E, 0x9E, 0xE0, 0x48, 0xE0, 0xC8, 0x48, 0xE0, 0x01, 0x01, 0xE0, 0x5F, 0x80, 0x00].iter().filter_map(|b| key(more, *b)).collect();
        assert_eq!(all, [[1, 30, 1], [1, 30, 0], [1, 103, 1], [1, 103, 0], [1, 72, 1], [1, 1, 1], [1, 142, 1]]);
    }
}
