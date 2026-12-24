//! Our own ears, for the appliance: the same speech model "Moonshine v2 Small Streaming" as in the
//! Windows app, but our own code runs it (`model`). How the parts of the model work together comes
//! from the public source of Moonshine (MIT licence).
use crate::model::{Data, Model, Tensor};
use crate::sound::{Boost, RATE, loudness, measure};
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};

/// What it needs from the folder "ears".
pub const FILES: [&str; 7] = ["adapter.ort", "cross_kv.ort", "decoder_kv.ort", "encoder.ort", "frontend.model.ort", "frontend.weights.ort", "tokenizer.bin"];

/// The model takes the sound in pieces of this size: 80 milliseconds.
const PIECE: usize = 1280;
const SMALL: usize = 620;
const LARGE: usize = 1240;
/// One place of the sound for the encoder.
const WIDTH: usize = 620;
/// The encoder looks so far ahead and back. A place counts only when all of that was there.
const AHEAD: usize = 16;
const BACK: usize = 160;
/// Layers, heads and numbers of the decoder's memory.
const DEPTH: usize = 10;
const HEADS: usize = 8;
const HEAD: usize = 64;
const START: i64 = 1;
const END: i64 = 2;

pub struct Ears {
    front: Model,
    encoder: Model,
    adapter: Model,
    cross: Model,
    decoder: Model,
    words: Vec<Vec<u8>>,
}

/// One time of listening.
struct Stream<'a> {
    ears: &'a Ears,
    /// Sound that does not fill a piece yet.
    rest: Vec<f32>,
    /// What the first part of the model remembers between two pieces.
    state: Vec<Tensor>,
    features: Vec<f32>,
    /// What the decoder looks at, and how many places it has.
    memory: Vec<f32>,
    done: usize,
}

fn floats(shape: &[usize], data: Vec<f32>) -> Tensor {
    Tensor::new(shape, Data::F(data))
}

impl Ears {
    pub fn load(folder: &Path) -> Result<Ears, String> {
        if let Some(missing) = FILES.iter().find(|f| !folder.join(f).is_file()) {
            return Err(format!("{missing} is missing."));
        }
        let model = |name: &str| Model::load(&folder.join(name));
        let names = ["onnx::MatMul_128_add_tensor_add_tensor", "/weight/weight.0/Mul_output_0_add_tensor", "/weight/weight.0_1/Mul_output_0_add_tensor"];
        let mut front = model(FILES[4])?;
        names.into_iter().zip(model(FILES[5])?.run(vec![])).for_each(|(name, table)| front.fix(name, table));
        Ok(Ears {
            front,
            encoder: model(FILES[3])?,
            adapter: model(FILES[0])?,
            cross: model(FILES[1])?,
            decoder: model(FILES[2])?,
            words: words(&std::fs::read(folder.join(FILES[6])).map_err(|e| e.to_string())?),
        })
    }

    /// Turns the pieces of sound into words while they come in. `live` gets the words so far.
    /// `all` keeps the sound, for the check of its quality.
    pub fn follow(&self, pieces: &Receiver<Vec<f32>>, all: &mut Vec<f32>, live: impl Fn(String)) -> Result<String, String> {
        let (mut stream, mut boost) = (Stream::new(self), Boost::default());
        // The words before the last long pause, and where the sound after it begins.
        let (mut before, mut start, mut fresh) = (String::new(), all.len(), 0);
        let mut next = pieces.recv().ok();
        while let Some(p) = next {
            stream.add(&boost.apply(&p));
            fresh += p.len();
            all.extend(p);
            if pause(&all[start..]) {
                before = format!("{before} {}", stream.end(all.len() - start));
                (stream, start) = (Stream::new(self), all.len());
            }
            next = match pieces.try_recv() {
                Ok(p) => Some(p),
                // The user let go, so only the end counts.
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => {
                    if fresh > RATE * 2 / 5 {
                        fresh = 0;
                        stream.encode(false);
                        live(crate::words::tidy(&format!("{before} {}", stream.words(all.len() - start))));
                    }
                    pieces.recv().ok()
                }
            };
        }
        Ok(crate::words::tidy(&format!("{before} {}", stream.end(all.len() - start))))
    }
}

/// The model hears short parts better and faster. So a long talk is cut where the user breathes.
fn pause(part: &[f32]) -> bool {
    const BREATH: usize = RATE * 3 / 10;
    // Not at each piece, because measuring takes time.
    part.len() > RATE * 8 && part.len() % (RATE / 10) < RATE / 50 && {
        let quiet = measure(part).middle();
        part.len() > RATE * 30 || quiet.is_some_and(|q| part[part.len() - BREATH..].chunks(RATE / 50).all(|p| loudness(p) < q))
    }
}

impl<'a> Stream<'a> {
    fn new(ears: &'a Ears) -> Stream<'a> {
        let empty = |width: usize| floats(&[1, width, 4], vec![0.0; width * 4]);
        let zero = || Tensor::new(&[1], Data::I(vec![0]));
        let state = vec![floats(&[1, 79], vec![0.0; 79]), zero(), empty(SMALL), empty(LARGE), zero()];
        Stream { ears, rest: vec![], state, features: vec![], memory: vec![], done: 0 }
    }
}

impl Stream<'_> {
    fn add(&mut self, sound: &[f32]) {
        self.rest.extend(sound);
        let whole = self.rest.len() / PIECE * PIECE;
        for piece in self.rest.drain(..whole).collect::<Vec<_>>().as_chunks::<PIECE>().0 {
            let names = ["sample_buffer", "sample_len", "conv1_buffer", "conv2_buffer", "frame_count"];
            let mut inputs = vec![("audio_chunk", floats(&[1, PIECE], piece.to_vec()))];
            inputs.extend(names.into_iter().zip(std::mem::take(&mut self.state)));
            let mut out = self.ears.front.run(inputs);
            self.state = out.split_off(1);
            self.features.extend(out[0].f());
        }
    }

    /// All words of this part. `heard` is the size of its sound.
    fn end(&mut self, heard: usize) -> String {
        self.add(&[0.0; RATE / 2]); // room for the last word to end
        self.encode(true);
        self.words(heard)
    }

    fn encode(&mut self, last: bool) {
        let all = self.features.len() / WIDTH;
        let sure = if last { all } else { all.saturating_sub(AHEAD) };
        if sure <= self.done {
            return;
        }
        let from = self.done.saturating_sub(BACK);
        let window = floats(&[1, all - from, WIDTH], self.features[from * WIDTH..].to_vec());
        let out = self.ears.encoder.run(vec![("features", window)]);
        let new = out[0].f()[(self.done - from) * WIDTH..(sure - from) * WIDTH].to_vec();
        let place = Tensor::new(&[1], Data::I(vec![self.done as i64]));
        let out = self.ears.adapter.run(vec![("encoded", floats(&[1, sure - self.done, WIDTH], new)), ("pos_offset", place)]);
        self.memory.extend(out[0].f());
        self.done = sure;
    }

    /// The words of all the sound so far, one part of a word after the other.
    fn words(&self, heard: usize) -> String {
        if self.done == 0 {
            return String::new();
        }
        let memory = floats(&[1, self.done, HEADS * HEAD], self.memory.clone());
        let mut cross = self.ears.cross.run(vec![("memory", memory)]);
        let empty = || floats(&[DEPTH, 1, HEADS, 0, HEAD], vec![]);
        let (mut keys, mut values) = (empty(), empty());
        let (mut token, mut text) = (START, vec![]);
        // Nobody says more than this. Without an end, noise could become a long text.
        for _ in 0..(heard as f32 / RATE as f32 * 6.5).ceil() as usize {
            let (v, k) = (cross.pop().expect("two"), cross.pop().expect("two"));
            let inputs = vec![("token", Tensor::new(&[1, 1], Data::I(vec![token]))), ("k_self", keys), ("v_self", values), ("out_k_cross", k), ("out_v_cross", v)];
            let mut out = self.ears.decoder.run(inputs);
            cross = out.split_off(3);
            values = out.pop().expect("three");
            keys = out.pop().expect("three");
            let best = out[0].f().iter().enumerate().fold((0, f32::MIN), |b, (n, x)| if *x > b.1 { (n, *x) } else { b });
            token = best.0 as i64;
            if token == END {
                break;
            }
            text.extend(self.ears.words.get(best.0).into_iter().flatten());
        }
        String::from_utf8_lossy(&text).replace('\u{2581}', " ")
    }
}

/// The parts of words. Before each one is its length, in one or two bytes. Parts like "<s>" have
/// no sound.
fn words(file: &[u8]) -> Vec<Vec<u8>> {
    let (mut rest, mut out) = (file, vec![]);
    while let [first, after @ ..] = rest {
        let (size, after) = match (first, after) {
            (128.., [second, after @ ..]) => (*second as usize * 128 + *first as usize - 128, after),
            _ => (*first as usize, after),
        };
        let Some((word, after)) = after.split_at_checked(size) else { break };
        let silent = word.starts_with(b"<") && word.ends_with(b">") && word.len() > 2;
        out.push(if silent { vec![] } else { word.to_vec() });
        rest = after;
    }
    out
}
