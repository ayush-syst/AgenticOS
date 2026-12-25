//! The screen, the keyboard, the mouse and the power button, as Linux shows them to a program.
use super::talk::{Stream, Talk};
use super::{Answer, What, linux, no};
use crate::{Lock, files, pack, receive, send, sleep, sound, unpack};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use crate::clients::Picture;
use crate::input::{BUTTON, POWER, SLEEP};
use crate::manager::{GIVEN_UP, find};
use os_core::abi::error;

/// "/dev/input/event0" and so on.
const DEVICES: [&str; 3] = ["keys0", "mouse0", "power0"];
pub const FOLDER: &str = "/dev/input/event";

/// "/dev/snd/pcmC0D0p" is the speaker of the first card.
pub const SOUND: &str = "/dev/snd/pcmC";

/// A speaker or a microphone, as Linux ("ALSA") shows it.
pub struct Sound {
    card: usize,
    end: u64,
    /// 0: nobody chose a kind of sound yet.
    channels: AtomicU64,
}

/// So long we wait before we ask again.
const SOON: u64 = 5_000_000;

impl Sound {
    /// The driver answers at once.
    fn call(&self, numbers: &[u64; 4], bytes: &[u8]) -> Answer<Vec<u8>> {
        let l = linux();
        let mut all = pack(numbers);
        all.extend(bytes);
        l.sound.with(|lines| {
            if lines.len() <= self.card {
                lines.resize_with(self.card + 1, || None);
            }
            let line = &mut lines[self.card];
            if line.is_none() {
                *line = find(&l.manager, &crate::format!("sound{}", self.card)).map_err(not_there)?.into_iter().next();
            }
            let to = line.as_ref().ok_or(no::BROKEN)?;
            match send(to, &all, vec![]).and_then(|()| receive(to)) {
                Ok(mut m) => match unpack::<1>(&m.bytes).map(|([code], _)| code as i64) {
                    Some(0) => Ok(m.bytes.split_off(8)),
                    Some(error::EMPTY) => Err(no::NOT_FOUND),
                    Some(error::FULL) => Err(16), // it is in use
                    Some(error::VALUE) => Err(no::WRONG),
                    _ => Err(no::BROKEN),
                },
                Err(_) => {
                    // It ended. The next one does not know what we wanted.
                    *line = None;
                    Err(no::BROKEN)
                }
            }
        })
    }

    /// Another file of this program may have this end. Only the one that chose a kind of sound uses it.
    fn ready(&self) -> Answer<()> {
        if self.channels.load(Ordering::Relaxed) == 0 { Err(77) } else { Ok(()) }
    }

    pub fn read(&self, to: &mut [u8]) -> Answer {
        self.ready()?;
        loop {
            let got = self.call(&[sound::READ, self.end, to.len() as u64, 0], b"")?;
            if !got.is_empty() || to.is_empty() {
                to[..got.len()].copy_from_slice(&got);
                return Ok(got.len() as u64);
            }
            sleep(SOON);
        }
    }

    pub fn write(&self, from: &[u8]) -> Answer {
        self.ready()?;
        let mut done = 0;
        while done < from.len() {
            let part = &from[done..from.len().min(done + files::MOST)];
            let took = unpack::<1>(&self.call(&[sound::WRITE, self.end, 0, 0], part)?).ok_or(no::BROKEN)?.0[0];
            if took == 0 {
                sleep(SOON);
            }
            done += took as usize;
        }
        Ok(done as u64)
    }

    /// What the program wants to know or to have changed. `at`: (place, size) of a part of its question.
    pub fn ask(&self, what: u64, at: &mut dyn FnMut(u64, u64) -> Answer<&'static mut [u8]>) -> Answer {
        let mut number = |place| Ok::<_, i64>(u32::from_le_bytes(at(place, 4)?.try_into().map_err(|_| no::WRONG)?));
        match what & 0xFFFF_FFFF {
            // Which kinds of sound are fine: see `Wish` in `voice/src/os_linux.rs`. There are 4 bytes, 8
            // lists of 32 bytes, and then the smallest and the largest number for each range.
            0xC260_4111 => {
                let range = |n: u64| 260 + 12 * n;
                let (channels, speed) = (number(range(2))?, number(range(3))?);
                // Plain reading and writing, and whole numbers with 16 bits.
                if number(4)? & 1 << 3 == 0 || number(36)? & 1 << 2 == 0 {
                    return Err(no::WRONG);
                }
                self.close()?;
                self.call(&[sound::OPEN, self.end, speed.into(), channels.into()], b"")?;
                self.channels.store(channels.into(), Ordering::Relaxed);
                Ok(0)
            }
            // "Prepare": it is ready since the choice above.
            0x4140 => self.ready().map(|()| 0),
            // "Drop": silence now.
            0x4143 => self.close(),
            // How much nobody heard yet, for each side.
            0x8008_4121 => {
                self.ready()?;
                let left = unpack::<1>(&self.call(&[sound::LEFT, self.end, 0, 0], b"")?).ok_or(no::BROKEN)?.0[0];
                at(0, 8)?.copy_from_slice(&(left / (2 * self.channels.load(Ordering::Relaxed))).to_le_bytes());
                Ok(0)
            }
            _ => Err(no::NOT_A_SCREEN),
        }
    }

    fn close(&self) -> Answer {
        if self.channels.swap(0, Ordering::Relaxed) != 0 {
            self.call(&[sound::CLOSE, self.end, 0, 0], b"")?;
        }
        Ok(0)
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub struct Screen(Lock<Picture<'static>>);

fn not_there(e: i64) -> i64 {
    match e {
        error::EMPTY | GIVEN_UP => no::NOT_FOUND,
        error::RIGHT => no::ACCESS,
        _ => no::BROKEN,
    }
}

/// `None`: this is no device.
pub fn open(path: &[u8]) -> Option<Answer<What>> {
    if path == b"/dev/fb0" {
        return Some(Picture::new(&linux().manager).map(|p| What::Screen(Screen(Lock::new(p)))).map_err(not_there));
    }
    if let Some(name) = path.strip_prefix(SOUND.as_bytes()) {
        // "0D0c": the first card, its microphone.
        let (card, end) = match name {
            [n @ b'0'..=b'9', b'D', b'0', b'p'] => (n - b'0', sound::SPEAKER),
            [n @ b'0'..=b'9', b'D', b'0', b'c'] => (n - b'0', sound::MICROPHONE),
            _ => return None,
        };
        let s = Sound { card: card.into(), end, channels: AtomicU64::new(0) };
        return Some(s.call(&[sound::INFO, end, 0, 0], b"").and_then(|there| {
            if unpack::<1>(&there).is_some_and(|([all], _)| all & end != 0) { Ok(What::Sound(s)) } else { Err(no::NOT_FOUND) }
        }));
    }
    let n = path.strip_prefix(FOLDER.as_bytes())?;
    let n: usize = core::str::from_utf8(n).ok()?.parse().ok()?;
    let line = find(&linux().manager, DEVICES.get(n)?).map_err(not_there).and_then(|all| all.into_iter().next().ok_or(no::BROKEN));
    Some(line.map(|to| What::Talk(Talk::of(Stream::device(to, n)))))
}

impl Screen {
    /// Both long answers about the screen. The numbers have 4 bytes each.
    pub fn facts(&self, what: u64) -> Option<([u32; 40], usize)> {
        let [width, height, _, red] = self.0.with(|p| p.form);
        let mut all = [0; 40];
        match what {
            // Width and height twice, the bits of a dot, and where red, green and blue are in it.
            0x4600 => {
                all[..4].copy_from_slice(&[width as u32, height as u32, width as u32, height as u32]);
                (all[6], all[8], all[9], all[11], all[12], all[14], all[15]) = (32, if red == 1 { 0 } else { 16 }, 8, 8, 8, if red == 1 { 16 } else { 0 }, 8);
                Some((all, 160))
            }
            // The size of all, and of one line. We have no gaps between the lines.
            0x4602 => {
                (all[6], all[12]) = (4 * (width * height) as u32, 4 * width as u32);
                Some((all, 80))
            }
            _ => None,
        }
    }

    pub fn write(&self, at: u64, from: &[u8]) -> Answer {
        self.0.with(|p| {
            let width = 4 * p.form[0] as usize;
            // SAFETY: the same memory as bytes, and all bytes are good dots.
            let all = unsafe { core::slice::from_raw_parts_mut(p.dots.as_mut_ptr().cast::<u8>(), 4 * p.dots.len()) };
            let at = usize::try_from(at).map_err(|_| no::WRONG)?;
            let to = all.get_mut(at..).filter(|to| !to.is_empty()).ok_or(no::NO_ROOM)?;
            let count = from.len().min(to.len());
            to[..count].copy_from_slice(&from[..count]);
            if count > 0 {
                let (first, last) = (at / width, (at + count - 1) / width);
                p.show([0, first, width / 4, last - first + 1]).map_err(|_| no::BROKEN)?;
            }
            Ok(count as u64)
        })
    }
}

/// What this device answers to a question about itself.
pub fn ask(device: usize, what: u64, to: &mut dyn FnMut(&[u8])) -> Answer {
    let size = (what >> 16 & 0x3FFF) as usize;
    match what & 0xC000_FFFF {
        // Which keys it has, one bit for each.
        0x8000_4521 => {
            let mut all = [0u8; 96];
            let mut has = |n: u64| all[n as usize / 8] |= 1 << (n % 8);
            match device {
                0 => (1..=127).chain([SLEEP]).for_each(has),
                1 => has(BUTTON),
                _ => has(POWER),
            }
            let size = size.min(all.len());
            to(&all[..size]);
            Ok(size as u64)
        }
        // The largest place, for the mouse only.
        0x8000_4540 | 0x8000_4541 if DEVICES[device] == "mouse0" => {
            let mut all = [0u8; 24];
            all[8..12].copy_from_slice(&0x7FFFu32.to_le_bytes());
            to(&all[..size.min(24)]);
            Ok(0)
        }
        _ => Err(no::WRONG),
    }
}
