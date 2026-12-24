//! Hearing on the appliance. The sound comes straight from the kernel, and our own ears (`own`)
//! turn it into words. Everything stays in memory. It can't speak yet: there is no voice.
use crate::sound::{self, RATE};
use crate::{Heard, Live, own, words};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

pub const READY: bool = true;
/// Where the image has the speech model.
const EARS: &str = "/ears";
/// The microphone never stays open longer than this, even if the "let go" gets lost.
const LONGEST: Duration = Duration::from_secs(60);

/// Listens until `release` is set, but at most one minute. The microphone is off right after that.
/// `changed` is called when there is something new in `live`.
pub fn listen(release: &AtomicBool, live: &Mutex<Live>, changed: impl Fn() + Sync) -> Result<Heard, String> {
    let show = |edit: &dyn Fn(&mut Live)| {
        edit(&mut live.lock().unwrap_or_else(PoisonError::into_inner));
        changed();
    };
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    std::thread::scope(|s| {
        let show = &show;
        // The microphone has its own thread, so no word gets lost while the ears wake up.
        let mic = s.spawn(move || {
            let (mut mic, times) = open()?;
            show(&|l| l.ready = true);
            let (start, mut raw) = (Instant::now(), vec![0; RATE / 50 * times * 2]);
            while !release.load(Ordering::SeqCst) && start.elapsed() < LONGEST {
                if let Err(e) = mic.read_exact(&mut raw) {
                    // "Broken pipe" means that some sound was lost, because the computer was busy.
                    if e.kind() != io::ErrorKind::BrokenPipe {
                        return Err(format!("The microphone stopped working: {e}"));
                    }
                    tell(&mic, PREPARE, std::ptr::null_mut()).map_err(|e| e.to_string())?;
                    continue;
                }
                let one = |c: &[[u8; 2]]| c.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).sum::<f32>() / times as f32;
                let piece: Vec<f32> = raw.as_chunks::<2>().0.chunks_exact(times).map(one).collect();
                show(&|l| l.level = sound::level(&piece));
                let _ = tx.send(piece);
            }
            Ok(())
        });
        let mut all = vec![];
        let heard = own::Ears::load(EARS.as_ref()).and_then(|e| e.follow(&rx, &mut all, |w| show(&|l| l.words = words::fix_names(&w))));
        drop(rx);
        mic.join().map_err(|_| "The microphone stopped working.")??;
        let words = words::fix_names(&heard?);
        Ok(Heard { advice: sound::measure(&all).advice(!words.is_empty()).map(Into::into), words })
    })
}

pub fn speak(_: &str, _: &AtomicBool) -> Result<(), String> {
    Err("I can't speak yet on this system.".into())
}

// ---- The kernel's sound interface, from its header "sound/asound.h".

const PREPARE: libc::Ioctl = 0x4140;
const SET: libc::Ioctl = 0xC260_4111u32 as libc::Ioctl;

/// `snd_pcm_hw_params`: which kinds of sound are fine for us. The kernel chooses one of them.
#[repr(C)]
struct Wish {
    flags: u32,
    /// Bits for: the way of reading, the kind of numbers, a detail of them. Then five for later.
    kinds: [[u32; 8]; 8],
    /// The smallest and the largest number, and bits about them. Then nine for later.
    ranges: [[u32; 3]; 21],
    rest: [u32; 6],
    size: libc::c_ulong,
    later: [u8; 64],
}
const CHANNELS: usize = 2;
const SPEED: usize = 3;
const PERIOD_TIME: usize = 4;

/// The first microphone, with one channel. Also how many of its numbers make one of ours.
fn open() -> Result<(File, usize), String> {
    let mut all: Vec<PathBuf> = fs::read_dir("/dev/snd").into_iter().flatten().flatten().map(|f| f.path()).collect();
    // "pcmC0D0c": card 0, device 0, capture.
    all.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("pcm") && n.to_string_lossy().ends_with('c')));
    all.sort();
    let mut why = "I find no microphone.".to_string();
    for path in &all {
        let mic = match OpenOptions::new().read(true).open(path) {
            Ok(mic) => mic,
            Err(e) => {
                why = format!("I can't open the microphone: {e}");
                continue;
            }
        };
        for times in [1, 3, 2, 6] {
            let mut wish = Wish { flags: 0, kinds: [[!0; 8]; 8], ranges: [[0, !0, 0]; 21], rest: [!0, 0, 0, 0, 0, 0], size: 0, later: [0; 64] };
            // Plain reading, whole numbers with 16 bits, and nothing special.
            for (kind, bit) in [(0, 3), (1, 2), (2, 0)] {
                wish.kinds[kind] = [1 << bit, 0, 0, 0, 0, 0, 0, 0];
            }
            let speed = (RATE * times) as u32;
            wish.ranges[CHANNELS] = [1, 1, 0];
            wish.ranges[SPEED] = [speed, speed, 0];
            wish.ranges[PERIOD_TIME] = [20_000, 100_000, 0]; // in millionths of a second
            let set = tell(&mic, SET, (&raw mut wish).cast()).and_then(|()| tell(&mic, PREPARE, std::ptr::null_mut()));
            match set {
                Ok(()) => return Ok((mic, times)),
                Err(e) => why = format!("The microphone gives a kind of sound that I can't use: {e}"),
            }
        }
    }
    Err(why)
}

fn tell(mic: &File, what: libc::Ioctl, wish: *mut libc::c_void) -> io::Result<()> {
    // SAFETY: `wish` is empty for PREPARE. For SET it is a `Wish`, which has the size and the form
    // that the kernel expects (see the test).
    if unsafe { libc::ioctl(mic.as_raw_fd(), what, wish) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_microphone_it_says_so() {
        if fs::read_dir("/dev/snd").is_ok_and(|d| d.count() > 0) {
            return; // this computer may have one
        }
        let heard = listen(&AtomicBool::new(false), &Mutex::default(), || ());
        assert_eq!(heard.err().as_deref(), Some("I find no microphone."));
    }

    #[test]
    fn the_wish_has_the_size_that_the_kernel_expects() {
        assert_eq!(size_of::<Wish>(), 608);
        assert_eq!(std::mem::offset_of!(Wish, size), 536);
        // Reads and writes, the size, the letter "A" and the number 0x11.
        assert_eq!(SET as u32, 3 << 30 | 608 << 16 | u32::from(b'A') << 8 | 0x11);
    }
}
