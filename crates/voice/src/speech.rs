//! The voice of the appliance: "Kitten TTS 2 Nano" (Apache 2.0), and our own code runs it (`model`).
//! How the parts work together comes from the public source of Kitten TTS.
use crate::model::{Data, Model, Tensor};
use crate::read::{self, Reader};
use std::collections::HashMap;
use std::path::Path;

/// What it needs from the folder "voice".
pub const FILES: [&str; 6] = ["speak.onnx", "voices.npz", "signs.json", read::FILES[0], read::FILES[1], read::FILES[2]];

/// Numbers of sound in one second, as the voice makes them.
pub const RATE: usize = 24_000;
/// The clearest of the ten in the file: our ears got only 2 of 128 words wrong.
const PERSON: &str = "danny.npy";
/// How somebody speaks: one row for each length of a text.
const ROWS: usize = 510;
const WIDTH: usize = 256;
const EDGE: i64 = 0;
const END: i64 = 10;

pub struct Mouth {
    model: Model,
    /// The number of each sign.
    signs: HashMap<char, i64>,
    person: Vec<f32>,
    pub reader: Reader,
}

impl Mouth {
    pub fn load(folder: &Path) -> Result<Mouth, String> {
        if let Some(missing) = FILES.iter().find(|f| !folder.join(f).is_file()) {
            return Err(format!("{missing} is missing."));
        }
        let read = |name: &str| std::fs::read(folder.join(name)).map_err(|e| format!("{name}: {e}"));
        let signs = serde_json::from_slice(&read(FILES[2])?).map_err(|e| format!("{} is damaged: {e}", FILES[2]))?;
        let person = person(&read(FILES[1])?).ok_or("The file with the voices is damaged.")?;
        Ok(Mouth { reader: Reader::load(folder)?, model: Model::load(&folder.join(FILES[0]))?, signs, person })
    }

    /// Says a text, one part after the other. Ends when `part` gives false.
    pub fn say(&self, text: &str, mut part: impl FnMut(&[f32]) -> bool) {
        for (n, signs) in self.reader.signs(text).iter().enumerate() {
            let mut sound = self.sound(signs, n == 0);
            sound.extend([0.0; RATE * 3 / 20]); // a breath
            if !part(&sound) {
                return;
            }
        }
    }

    fn sound(&self, signs: &str, first: bool) -> Vec<f32> {
        let signs = signs.chars().filter_map(|c| self.signs.get(&c).copied());
        let ids: Vec<i64> = [EDGE].into_iter().chain(signs).chain([END, EDGE]).collect();
        let row = (ids.len() - 1).min(ROWS - 1);
        let style = Tensor::new(&[1, WIDTH], Data::F(self.person[row * WIDTH..][..WIDTH].to_vec()));
        let ids = Tensor::new(&[1, ids.len()], Data::I(ids));
        let out = self.model.run(vec![("input_ids", ids), ("style", style), ("speed", Tensor::new(&[1], Data::F(vec![1.0])))]);
        let (sound, times) = (out[0].f(), out[1].i());
        // The silence before and after belongs to the edges, and only the first one stays.
        let one = sound.len() / times.iter().sum::<i64>().max(1) as usize;
        let edge = |t: Option<&i64>| (t.map_or(0, |t| t - 1).max(0) as usize) * one;
        let (from, to) = (if first { 0 } else { edge(times.first()) }, sound.len() - edge(times.last()));
        let mut sound: Vec<f32> = sound.get(from..to).unwrap_or(sound).iter().map(|x| x.clamp(-1.0, 1.0)).collect();
        // Soft edges, so that nothing clicks.
        let (soft, n) = (120.min(sound.len() / 8), sound.len());
        for k in 0..soft {
            sound[k] *= k as f32 / soft as f32;
            sound[n - 1 - k] *= k as f32 / soft as f32;
        }
        sound
    }
}

/// Finds the numbers in the archive. It only stores its files, and does not press them together.
fn person(file: &[u8]) -> Option<Vec<f32>> {
    let name = file.windows(PERSON.len()).position(|w| w == PERSON.as_bytes())?;
    let start = name + file.get(name..)?.windows(6).position(|w| w == b"\x93NUMPY")?;
    let head = u16::from_le_bytes(*file.get(start + 8..)?.first_chunk()?) as usize;
    let numbers = file.get(start + 10 + head..)?.get(..ROWS * WIDTH * 4)?;
    Some(numbers.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

/// The sound with another number of points in one second, and with straight lines between ours.
pub fn at_rate(sound: &[f32], rate: usize) -> Vec<f32> {
    let point = |n: usize| {
        let (at, rest) = (n * RATE / rate, (n * RATE % rate) as f32 / rate as f32);
        let next = sound.get(at + 1).unwrap_or(&sound[at]);
        sound[at] + (next - sound[at]) * rest
    };
    (0..sound.len() * rate / RATE).map(point).collect()
}
