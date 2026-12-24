//! Takes sound from the microphone: 16,000 numbers a second, one channel, from -1 to 1.
//! The sound stays in memory. It is never saved.
use crate::os::start_com;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Result as Win;

pub const RATE: usize = 16_000;
/// The microphone never stays open longer than this, even if the "let go" gets lost.
pub const LONGEST: Duration = Duration::from_secs(60);
const PIECE: Duration = Duration::from_millis(20);

/// Hands over pieces of sound until `release` is set. The microphone is off when this returns.
pub fn record(release: &AtomicBool, ready: impl FnOnce(), mut each: impl FnMut(&[f32])) -> Result<(), String> {
    if let Some(wav) = std::env::var_os("MASCOT_MIC") {
        return play(&read_wav(wav.as_ref())?, release, ready, each); // for tests
    }
    start_com();
    // SAFETY: plain COM calls on objects this function owns. `data` holds `n` frames until
    // ReleaseBuffer. Dropping the objects closes the microphone, also after an error.
    let go = || -> Win<()> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IAudioClient = all.GetDefaultAudioEndpoint(eCapture, eConsole)?.Activate(CLSCTX_ALL, None)?;
            // Windows converts from whatever the microphone gives.
            let how = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, how, 10_000_000, 0, &format(3, 32), None)?; // room for 1 s
            let sound: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            ready();
            let start = Instant::now();
            loop {
                let last = release.load(Ordering::SeqCst) || start.elapsed() > LONGEST;
                if last {
                    client.Stop()?;
                }
                while sound.GetNextPacketSize()? > 0 {
                    let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                    sound.GetBuffer(&mut data, &mut n, &mut flags, None, None)?;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                        each(&vec![0.0; n as usize]);
                    } else {
                        each(std::slice::from_raw_parts(data.cast(), n as usize));
                    }
                    sound.ReleaseBuffer(n)?;
                }
                if last {
                    return Ok(());
                }
                std::thread::sleep(PIECE);
            }
        }
    };
    go().map_err(|e| format!("I can't use the microphone. Check that one is connected and allowed in Windows Settings > Privacy > Microphone. ({})", e.message()))
}

/// `kind` is 1 for whole numbers and 3 for fractions.
pub fn format(kind: u16, bits: u16) -> WAVEFORMATEX {
    let block = bits / 8;
    WAVEFORMATEX { wFormatTag: kind, nChannels: 1, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * block as u32, nBlockAlign: block, wBitsPerSample: bits, cbSize: 0 }
}

/// A sound file in place of the microphone, at the same speed, then silence.
fn play(sound: &[f32], release: &AtomicBool, ready: impl FnOnce(), mut each: impl FnMut(&[f32])) -> Result<(), String> {
    let piece = RATE / 50;
    ready();
    let start = Instant::now();
    let mut at = 0;
    while !release.load(Ordering::SeqCst) && start.elapsed() < LONGEST {
        while at < (start.elapsed().as_secs_f32() * RATE as f32) as usize {
            let mut p: Vec<f32> = sound.iter().skip(at).take(piece).copied().collect();
            p.resize(piece, 0.0);
            each(&p);
            at += piece;
        }
        std::thread::sleep(PIECE);
    }
    Ok(())
}

/// Reads a WAV file with 16 bits, one channel and 16,000 or 48,000 numbers a second.
pub fn read_wav(file: &std::path::Path) -> Result<Vec<f32>, String> {
    let b = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let bad = || format!("{} is not a WAV file I can read.", file.display());
    let find = |name: &[u8]| b.windows(4).position(|w| w == name);
    let head = find(b"fmt ").and_then(|i| b.get(i + 8..i + 24)).ok_or_else(bad)?;
    let rate = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if head[0] != 1 || head[2] != 1 || head[14] != 16 || !rate.is_multiple_of(RATE) || rate == 0 {
        return Err(bad());
    }
    let sound = find(b"data").and_then(|i| b.get(i + 8..)).ok_or_else(bad)?;
    let all: Vec<f32> = sound.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f32 / 32768.0).collect();
    let step = rate / RATE;
    Ok(all.chunks_exact(step).map(|c| c.iter().sum::<f32>() / step as f32).collect())
}
