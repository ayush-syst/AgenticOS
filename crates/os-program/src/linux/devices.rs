//! The screen, the keyboard, the mouse and the power button, as Linux shows them to a program.
use super::talk::{Stream, Talk};
use super::{Answer, What, linux, no};
use crate::Lock;
use crate::clients::Picture;
use crate::input::{BUTTON, POWER};
use crate::manager::{GIVEN_UP, find};
use os_core::abi::error;

/// "/dev/input/event0" and so on.
const DEVICES: [&str; 3] = ["keys0", "mouse0", "power0"];
pub const FOLDER: &str = "/dev/input/event";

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
                0 => (1..=127).for_each(has),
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
