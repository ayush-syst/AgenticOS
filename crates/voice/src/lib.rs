//! Hearing and speaking. No sound and no text leaves this computer.
//!
//! The microphone goes to a small speech model on this computer (`ears`). When its files are
//! missing or broken, the old speech engine of Windows takes over (`old`).
mod ears;
mod mic;
mod old;
mod sound;
mod words;

pub use ears::FILES;

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::HSTRING;

fn start_com() {
    // SAFETY: allowed any number of times on a thread. The result only says "already done".
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// What the window shows while the user talks.
#[derive(Debug, Clone, Default)]
pub struct Live {
    /// The microphone is on.
    pub ready: bool,
    pub words: String,
    /// From 0 (silent) to 1 (loud).
    pub level: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    pub words: String,
    /// What the user can do about bad sound.
    pub advice: Option<String>,
}

/// Listens until `release` is set, but at most one minute. The microphone is off right after that.
/// `changed` is called when there is something new in `live`.
pub fn listen(release: &AtomicBool, live: &Mutex<Live>, changed: impl Fn() + Sync) -> Result<Heard, String> {
    let show = |edit: &dyn Fn(&mut Live)| edit(&mut live.lock().unwrap_or_else(PoisonError::into_inner));
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    std::thread::scope(|s| {
        let (show, changed) = (&show, &changed);
        // The microphone has its own thread, so no word gets lost while the ears wake up.
        let mic = s.spawn(move || {
            let ready = || {
                show(&|l| l.ready = true);
                changed();
            };
            mic::record(release, ready, |piece| {
                show(&|l| l.level = sound::level(piece));
                let _ = tx.send(piece.to_vec());
            })
        });
        let mut all = vec![];
        let new = ears::Ears::load(&ears::folder()).and_then(|e| {
            e.follow(&rx, &mut all, |words| {
                show(&|l| l.words = words::fix_names(&words));
                changed();
            })
        });
        all.extend(rx.iter().flatten()); // only when the ears gave up early
        mic.join().map_err(|_| "The microphone stopped working.")??;
        let advice = sound::measure(&all);
        let (words, note) = match new {
            Ok(w) => (w, None),
            Err(why) => (old::read(&all)?, Some(format!("I used the weak speech engine of Windows, because my own ears did not start: {why}"))),
        };
        let words = words::fix_names(&words);
        Ok(Heard { advice: note.or(advice.advice(!words.is_empty()).map(Into::into)), words })
    })
}

/// Says the text aloud. Returns when done, or soon after `stop` is set.
pub fn speak(text: &str, stop: &AtomicBool) -> Result<(), String> {
    start_com();
    // SAFETY: `voice` and the text live through the calls.
    let go = || unsafe {
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.Speak(&HSTRING::from(text), (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, None)?;
        while voice.WaitUntilDone(50).is_ok() && voice.SpeakCompleteEvent().0 as usize != 0 {
            let mut s = SPVOICESTATUS::default();
            voice.GetStatus(&mut s, null_mut())?;
            if s.dwRunningState == SPRS_DONE.0 as u32 {
                break;
            }
            if stop.load(Ordering::SeqCst) {
                voice.Speak(None, (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32, None)?;
                break;
            }
        }
        Ok(())
    };
    go().map_err(|e: windows::core::Error| format!("I can't speak: {}", e.message()))
}

#[cfg(test)]
mod tests;
