//! Hearing and speaking on the appliance. The sound comes straight from the kernel and goes
//! straight to it. Our own ears (`own`) turn it into words, and our own voice (`speech`) turns words
//! into sound. Everything stays in memory.
use crate::sound::{self, RATE};
use crate::{Heard, Live, own, speech, words};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

pub const READY: bool = true;
/// Where the image has the speech model.
const EARS: &str = "/ears";
const VOICE: &str = "/voice";
/// The microphone never stays open longer than this, even if the "let go" gets lost.
const LONGEST: Duration = Duration::from_secs(60);

/// Listens until `release` is set, but at most one minute. The microphone is off right after that. What
/// it heard before still counts, also if the computer was too busy to take it.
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
            let (mut mic, times) = microphone()?;
            show(&|l| l.ready = true);
            let (start, mut raw) = (Instant::now(), vec![0; RATE / 50 * times * 2]);
            // So many pieces are left to take after the end.
            let mut rest = None;
            while rest != Some(0) {
                if rest.is_none() && (release.load(Ordering::SeqCst) || start.elapsed() > LONGEST) {
                    rest = Some(left(&mic) / (RATE / 50 * times));
                    continue;
                }
                rest = rest.map(|n| n - 1);
                if let Err(e) = mic.read_exact(&mut raw) {
                    // "Broken pipe" means that some sound was lost, because the computer was busy.
                    if e.kind() != io::ErrorKind::BrokenPipe {
                        return Err(format!("The microphone stopped working: {e}"));
                    }
                    if rest.is_some() {
                        break;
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

/// Says the text aloud. Returns when done, or soon after `stop` is set.
pub fn speak(text: &str, stop: &AtomicBool) -> Result<(), String> {
    let quiet = || stop.load(Ordering::SeqCst);
    // The next part is made while the speaker still says the one before.
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(1);
    std::thread::scope(|s| {
        let voice = s.spawn(move || {
            speech::Mouth::load(VOICE.as_ref())?.say(text, |part| !quiet() && tx.send(speech::at_rate(part, SPEAKER)).is_ok());
            Ok(())
        });
        let mut speaker = None;
        loop {
            let part = match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(part) => part,
                // On a busy computer, the next part can be late. A speaker that has nothing to say stops, and
                // then some sound can get lost. So it gets a little silence whenever it is nearly done.
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((speaker, (_, channels))) = &mut speaker
                        && !quiet()
                        && left(speaker) < SPEAKER / 5
                    {
                        play(speaker, &vec![0; SPEAKER / 50 * 2 * *channels]).map_err(stopped)?;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if speaker.is_none() {
                speaker = Some(open('p', &[(SPEAKER, 2), (SPEAKER, 1)], "speaker")?);
            }
            let Some((speaker, (_, channels))) = &mut speaker else { unreachable!() };
            for piece in part.chunks(SPEAKER / 50) {
                if quiet() {
                    break;
                }
                let one = |x: &f32| ((x * 32767.0) as i16).to_le_bytes().repeat(*channels);
                play(speaker, &piece.iter().flat_map(one).collect::<Vec<_>>()).map_err(stopped)?;
            }
        }
        // The kernel still has some sound that nobody heard yet. At the end of it, it gives an error.
        while let Some((speaker, _)) = &speaker
            && !quiet()
            && left(speaker) > 0
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some((speaker, _)) = &speaker {
            let _ = tell(speaker, DROP, std::ptr::null_mut());
        }
        voice.join().map_err(|_| "The voice stopped working.")?
    })
}

fn stopped(e: io::Error) -> String {
    format!("The speaker stopped working: {e}")
}

/// So many numbers for each side wait in the kernel: for the speaker, or from the microphone. 0 after an
/// error, too.
fn left(device: &File) -> usize {
    let mut left: libc::c_long = 0;
    let good = tell(device, LEFT, (&raw mut left).cast()).is_ok();
    if good { left.max(0) as usize } else { 0 }
}

fn play(speaker: &mut File, sound: &[u8]) -> io::Result<()> {
    match speaker.write_all(sound) {
        // "Broken pipe" means that the speaker had nothing to say for a moment.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
            tell(speaker, PREPARE, std::ptr::null_mut())?;
            speaker.write_all(sound)
        }
        other => other,
    }
}

// ---- The kernel's sound interface, from its header "sound/asound.h".

const PREPARE: libc::Ioctl = 0x4140;
const DROP: libc::Ioctl = 0x4143;
const LEFT: libc::Ioctl = 0x8008_4121u32 as libc::Ioctl;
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
/// Numbers of sound in one second, for each side. Every speaker takes this.
const SPEAKER: usize = 48_000;

/// The first microphone, with one channel. Also how many of its numbers make one of ours.
fn microphone() -> Result<(File, usize), String> {
    let (mic, (speed, _)) = open('c', &[1, 3, 2, 6].map(|times| (RATE * times, 1)), "microphone")?;
    Ok((mic, speed / RATE))
}

/// The first device that takes one of these speeds and numbers of channels, and which one it took.
fn open(end: char, kinds: &[(usize, usize)], name: &str) -> Result<(File, (usize, usize)), String> {
    let mut all: Vec<PathBuf> = fs::read_dir("/dev/snd").into_iter().flatten().flatten().map(|f| f.path()).collect();
    // "pcmC0D0c": card 0, device 0, capture. "p" at the end is for playing.
    all.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("pcm") && n.to_string_lossy().ends_with(end)));
    all.sort();
    let mut why = format!("I find no {name}.");
    for path in &all {
        let device = match OpenOptions::new().read(end == 'c').write(end == 'p').open(path) {
            Ok(device) => device,
            Err(e) => {
                why = format!("I can't open the {name}: {e}");
                continue;
            }
        };
        for (speed, channels) in kinds {
            let mut wish = Wish { flags: 0, kinds: [[!0; 8]; 8], ranges: [[0, !0, 0]; 21], rest: [!0, 0, 0, 0, 0, 0], size: 0, later: [0; 64] };
            // Plain reading and writing, whole numbers with 16 bits, and nothing special.
            for (kind, bit) in [(0, 3), (1, 2), (2, 0)] {
                wish.kinds[kind] = [1 << bit, 0, 0, 0, 0, 0, 0, 0];
            }
            wish.ranges[CHANNELS] = [*channels as u32, *channels as u32, 0];
            wish.ranges[SPEED] = [*speed as u32, *speed as u32, 0];
            wish.ranges[PERIOD_TIME] = [20_000, 100_000, 0]; // in millionths of a second
            let set = tell(&device, SET, (&raw mut wish).cast()).and_then(|()| tell(&device, PREPARE, std::ptr::null_mut()));
            match set {
                Ok(()) => return Ok((device, (*speed, *channels))),
                Err(e) => why = format!("The {name} has a kind of sound that I can't use: {e}"),
            }
        }
    }
    Err(why)
}

fn tell(device: &File, what: libc::Ioctl, wish: *mut libc::c_void) -> io::Result<()> {
    // SAFETY: `wish` is empty for PREPARE and DROP. For LEFT it is one long number. For SET it is a
    // `Wish`, which has the size and the form that the kernel expects (see the test).
    if unsafe { libc::ioctl(device.as_raw_fd(), what, wish) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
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
        assert!(open('p', &[(SPEAKER, 2)], "speaker").is_err_and(|e| e == "I find no speaker."));
    }

    /// Inside the appliance the tests run as the user of the agent's service. There is a sound card,
    /// and only the window may use it.
    #[test]
    fn the_service_of_the_appliance_can_not_listen_or_speak() {
        if std::env::var("MASCOTD").is_ok_and(|m| m == "/mascot") {
            let heard = listen(&AtomicBool::new(false), &Mutex::default(), || ());
            assert_eq!(heard.err().as_deref(), Some("I can't open the microphone: Permission denied (os error 13)"));
            let speaker = open('p', &[(SPEAKER, 2), (SPEAKER, 1)], "speaker").err();
            assert_eq!(speaker.as_deref(), Some("I can't open the speaker: Permission denied (os error 13)"));
        }
    }

    #[test]
    fn without_a_voice_it_says_so() {
        if !fs::exists(VOICE).unwrap() {
            assert!(speak("Hello.", &AtomicBool::new(false)).is_err_and(|e| e.contains("is missing")));
        }
    }

    #[test]
    fn the_wish_has_the_size_that_the_kernel_expects() {
        assert_eq!(size_of::<Wish>(), 608);
        assert_eq!(std::mem::offset_of!(Wish, size), 536);
        // Reads and writes, the size, the letter "A" and the number 0x11.
        assert_eq!(LEFT as u32, 2 << 30 | 8 << 16 | u32::from(b'A') << 8 | 0x21);
        assert_eq!(SET as u32, 3 << 30 | 608 << 16 | u32::from(b'A') << 8 | 0x11);
    }
}
