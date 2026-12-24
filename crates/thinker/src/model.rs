//! The planning model LFM3 by Liquid AI: 24 layers that turn the words so far into the next one.
//! Some layers look at a few words directly before (a short filter), the others at all words
//! ("attention"). How it works is described in the public code of llama.cpp (`lfm3.cpp`).
use crate::file::{Counted, Entry, Fact, Lists, lists, skip};
use crate::table::{Form, Lines, Table};
use crate::team::{Open, Team};
use sha2::{Digest, Sha256};
use std::io::{self, Read};

/// The longest text, in word parts. More would need more memory and minutes.
pub const LONGEST: usize = 4096;
/// So many words go through the layers together.
const TOGETHER: usize = 32;

struct Attention {
    q: Table,
    k: Table,
    v: Table,
    out: Table,
    gate: Table,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
    /// How far this layer looks back.
    window: usize,
    /// For each pair of numbers: how fast it turns from word to word.
    speeds: Vec<f32>,
}

struct Filter {
    inside: Table,
    out: Table,
    /// `reach` numbers for each column. The first one is for the oldest word.
    weights: Vec<f32>,
}

enum Look {
    All(Box<Attention>),
    Near(Filter),
}

struct Layer {
    look: Look,
    before: Vec<f32>,
    after: Vec<f32>,
    before_work: Vec<f32>,
    after_work: Vec<f32>,
    gate: Table,
    up: Table,
    down: Table,
}

pub struct Model {
    layers: Vec<Layer>,
    words: Table,
    last: Vec<f32>,
    width: usize,
    heads: usize,
    /// Keys and values are shared by some heads.
    pairs: usize,
    head: usize,
    reach: usize,
    tiny: f32,
}

/// What the model keeps in mind of the words so far.
pub struct Mind {
    /// For each layer with attention: the keys and values, head after head for each word.
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
    near: Near,
    pub count: usize,
}

/// For each filter: what came in for the last few words.
pub type Near = Vec<Vec<f32>>;

/// Also makes the checksum of everything that goes by.
struct Checked<R> {
    from: R,
    sum: Sha256,
}

impl<R: Read> Read for Checked<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(to)?;
        self.sum.update(&to[..n]);
        Ok(n)
    }
}

/// Takes one table after the other out of the file.
struct Tables<'a, 'b, R> {
    from: Counted<Checked<R>>,
    start: u64,
    left: std::vec::IntoIter<Entry>,
    team: &'a mut Team<'b>,
    small: std::collections::HashMap<String, Vec<f32>>,
    large: std::collections::HashMap<String, Table>,
}

impl<R: Read> Tables<'_, '_, R> {
    fn all(&mut self) -> Result<(), String> {
        let mut raw = vec![];
        for e in self.left.by_ref() {
            let (columns, rows) = (*e.shape.first().unwrap_or(&1), e.shape.iter().skip(1).product::<usize>());
            let size = match e.kind {
                0 => columns * rows * 4,
                12 | 14 if columns % 256 == 0 => columns * rows / 256 * if e.kind == 12 { Form::Four } else { Form::Six }.bytes(),
                other => return Err(format!("{} has the unknown form {other}", e.name)),
            };
            if size > 1 << 30 {
                return Err(format!("{} is too large", e.name));
            }
            skip(&mut self.from, self.start + e.at).map_err(|e| e.to_string())?;
            raw.resize(size, 0);
            self.from.read_exact(&mut raw).map_err(|e| e.to_string())?;
            if e.kind == 0 {
                self.small.insert(e.name, raw.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
            } else {
                let form = if e.kind == 12 { Form::Four } else { Form::Six };
                let table = Table::new(self.team, form, rows, columns, &raw).map_err(|why| format!("{}: {why}", e.name))?;
                self.large.insert(e.name, table);
            }
        }
        Ok(())
    }

    fn table(&mut self, name: &str, rows: usize, columns: usize) -> Result<Table, String> {
        self.large.remove(name).filter(|t| (t.rows, t.columns) == (rows, columns)).ok_or_else(|| format!("{name} is missing or has another size"))
    }

    fn line(&mut self, name: &str, size: usize) -> Result<Vec<f32>, String> {
        self.small.remove(name).filter(|l| l.len() == size).ok_or_else(|| format!("{name} is missing or has another size"))
    }
}

impl Model {
    /// Reads the model and its lists. `size` bytes must have exactly this checksum (SHA-256), so
    /// nobody can give us another model or a damaged one.
    pub fn load(from: impl Read, size: u64, sum: &[u8; 32], team: &mut Team) -> Result<(Model, Lists), String> {
        let mut from = Counted { from: Checked { from: from.take(size), sum: Sha256::new() }, count: 0 };
        let mut l = lists(&mut from).map_err(|e| e.to_string())?;
        let entries = std::mem::take(&mut l.tables);
        let mut t = Tables { start: from.count, from, left: entries.into_iter(), team, small: Default::default(), large: Default::default() };
        t.all()?;
        skip(&mut t.from, size).map_err(|e| e.to_string())?;
        if t.from.from.sum.clone().finalize()[..] != sum[..] {
            return Err("its checksum is wrong".into());
        }
        let model = Model::build(&l, &mut t)?;
        Ok((model, l))
    }

    fn build<R: Read>(l: &Lists, t: &mut Tables<R>) -> Result<Model, String> {
        let whole = |name: &str| l.whole(&format!("lfm3.{name}"));
        let (width, wide, heads) = (whole("embedding_length")?, whole("feed_forward_length")?, whole("attention.head_count")?);
        let (head, reach) = (whole("attention.key_length")?, whole("shortconv.l_cache")?);
        let shared: Vec<usize> = l.list("lfm3.attention.head_count_kv")?.iter().map(|f| if let Fact::Whole(n) = f { *n as usize } else { 0 }).collect();
        let near: Vec<bool> = l.list("lfm3.attention.sliding_window_pattern")?.iter().map(|f| matches!(f, Fact::Whole(1))).collect();
        let pairs = shared.iter().copied().max().unwrap_or(0);
        let count = whole("block_count")?;
        if shared.len() != count || near.len() != count || pairs == 0 || !heads.is_multiple_of(pairs) || !head.is_multiple_of(16) || reach < 2 {
            return Err("its shape is unknown".into());
        }
        // The layers that see everything turn some of the numbers slower, or not at all.
        let slower = t.line("rope_freqs.weight", head / 2)?;
        let speeds = |base: f32, slower: Option<&[f32]>| -> Vec<f32> {
            (0..head / 2).map(|n| base.powf(-(2.0 * n as f32) / head as f32) / slower.map_or(1.0, |s| s[n])).collect()
        };
        let (far_base, near_base) = (l.fraction("lfm3.rope.freq_base")?, l.fraction("lfm3.rope.freq_base_swa")?);
        let window = whole("attention.sliding_window")?;
        let mut layers = vec![];
        for n in 0..count {
            let name = |what: &str| format!("blk.{n}.{what}.weight");
            let look = if shared[n] == 0 {
                Look::Near(Filter {
                    inside: t.table(&name("shortconv.in_proj"), 3 * width, width)?,
                    out: t.table(&name("shortconv.out_proj"), width, width)?,
                    weights: t.line(&name("shortconv.conv"), reach * width)?,
                })
            } else {
                Look::All(Box::new(Attention {
                    q: t.table(&name("attn_q"), heads * head, width)?,
                    k: t.table(&name("attn_k"), pairs * head, width)?,
                    v: t.table(&name("attn_v"), pairs * head, width)?,
                    out: t.table(&name("attn_output"), width, heads * head)?,
                    gate: t.table(&name("attn_gate"), heads, width)?,
                    q_norm: t.line(&name("attn_q_norm"), head)?,
                    k_norm: t.line(&name("attn_k_norm"), head)?,
                    window: if near[n] { window } else { usize::MAX },
                    speeds: if near[n] { speeds(near_base, None) } else { speeds(far_base, Some(&slower)) },
                }))
            };
            layers.push(Layer {
                look,
                before: t.line(&name("attn_norm"), width)?,
                after: t.line(&name("post_attention_norm"), width)?,
                before_work: t.line(&name("ffn_norm"), width)?,
                after_work: t.line(&name("post_ffw_norm"), width)?,
                gate: t.table(&name("ffn_gate"), wide, width)?,
                up: t.table(&name("ffn_up"), wide, width)?,
                down: t.table(&name("ffn_down"), width, wide)?,
            });
        }
        let count = l.list("tokenizer.ggml.tokens")?.len();
        Ok(Model {
            layers,
            words: t.table("token_embd.weight", count, width)?,
            last: t.line("output_norm.weight", width)?,
            tiny: l.fraction("lfm3.attention.layer_norm_rms_epsilon")?,
            width, heads, pairs, head, reach,
        })
    }

    pub fn mind(&self) -> Mind {
        let near = self.layers.iter().filter(|l| matches!(l.look, Look::Near(_))).map(|_| vec![0.0; (self.reach - 1) * self.width]).collect::<Vec<_>>();
        let far = self.layers.len() - near.len();
        Mind { keys: vec![vec![]; far], values: vec![vec![]; far], near, count: 0 }
    }

    /// Reads these words. Gives a number for each word of the language: how well it fits next.
    /// `go_on` is asked now and then. `None`: it said no, and then the mind is of no use any more.
    pub fn read(&self, team: &mut Team, mind: &mut Mind, words: &[u32], mut go_on: impl FnMut() -> bool) -> Option<Vec<f32>> {
        assert!(!words.is_empty() && mind.count + words.len() <= LONGEST);
        let mut last = vec![];
        for some in words.chunks(TOGETHER) {
            if !go_on() {
                return None;
            }
            last = self.some(team, mind, some);
        }
        normal(&mut last, &self.last, self.tiny);
        let mut out = vec![];
        let x = Lines::new(team, &last, self.width);
        self.words.times(team, &x, &mut out);
        Some(out)
    }

    /// Sends some words through all layers. Gives what comes out for the last one.
    fn some(&self, team: &mut Team, mind: &mut Mind, words: &[u32]) -> Vec<f32> {
        let mut x: Vec<f32> = words.iter().flat_map(|w| self.words.row(*w as usize)).collect();
        let (mut far, mut near) = (0, 0);
        let mut y = vec![];
        let (mut a, mut b) = (vec![], vec![]);
        for layer in &self.layers {
            y.clone_from(&x);
            self.normal(team, &mut y, &layer.before);
            match &layer.look {
                Look::Near(f) => {
                    self.filter(team, f, &mut mind.near[near], &mut y);
                    near += 1;
                }
                Look::All(l) => {
                    self.attention(team, l, mind.count, &mut mind.keys[far], &mut mind.values[far], &mut y);
                    far += 1;
                }
            }
            self.normal(team, &mut y, &layer.after);
            add(&mut x, &y);
            y.clone_from(&x);
            self.normal(team, &mut y, &layer.before_work);
            let lines = Lines::new(team, &y, self.width);
            layer.gate.times(team, &lines, &mut a);
            layer.up.times(team, &lines, &mut b);
            team.pieces(&mut a, layer.gate.rows, |n, a| {
                // SAFETY: every table was made on a processor with these abilities.
                unsafe { gate(a, &b[n * layer.gate.rows..]) }
            });
            let lines = Lines::new(team, &a, layer.down.columns);
            layer.down.times(team, &lines, &mut y);
            self.normal(team, &mut y, &layer.after_work);
            add(&mut x, &y);
        }
        mind.count += words.len();
        x.split_off(x.len() - self.width)
    }

    fn normal(&self, team: &mut Team, x: &mut [f32], scale: &[f32]) {
        team.pieces(x, self.width, |_, line| normal(line, scale, self.tiny));
    }

    fn filter(&self, team: &mut Team, f: &Filter, near: &mut Vec<f32>, x: &mut Vec<f32>) {
        let width = self.width;
        let mut three = vec![];
        let lines = Lines::new(team, x, width);
        f.inside.times(team, &lines, &mut three);
        // What came in before, and now the new words behind it.
        for line in three.chunks_exact(3 * width) {
            near.extend(line[..width].iter().zip(&line[2 * width..]).map(|(b, x)| b * x));
        }
        team.pieces(x, width, |n, to| {
            to.fill(0.0);
            for back in 0..self.reach {
                let old = &near[(n + back) * width..][..width];
                let weights = f.weights.chunks_exact(self.reach);
                to.iter_mut().zip(old).zip(weights).for_each(|((to, old), w)| *to += old * w[back]);
            }
            to.iter_mut().zip(&three[(3 * n + 1) * width..]).for_each(|(to, c)| *to *= c);
        });
        near.drain(..near.len() - (self.reach - 1) * width);
        let lines = Lines::new(team, x, width);
        f.out.times(team, &lines, x);
    }

    fn attention(&self, team: &mut Team, l: &Attention, before: usize, keys: &mut Vec<f32>, values: &mut Vec<f32>, x: &mut Vec<f32>) {
        let (head, pairs) = (self.head, self.pairs);
        let lines = Lines::new(team, x, self.width);
        let (mut q, mut k, mut v, mut gate) = (vec![], vec![], vec![], vec![]);
        l.q.times(team, &lines, &mut q);
        l.k.times(team, &lines, &mut k);
        l.v.times(team, &lines, &mut v);
        l.gate.times(team, &lines, &mut gate);
        for (all, norm) in [(&mut q, &l.q_norm), (&mut k, &l.k_norm)] {
            let line = all.len() / lines.count();
            team.pieces(all, line, |n, line| {
                let turns: Vec<(f32, f32)> = l.speeds.iter().map(|s| ((before + n) as f32 * s).sin_cos()).collect();
                for one in line.chunks_exact_mut(head) {
                    normal(one, norm, self.tiny);
                    let (a, b) = one.split_at_mut(head / 2);
                    for ((a, b), (sin, cos)) in a.iter_mut().zip(b).zip(&turns) {
                        (*a, *b) = (*a * cos - *b * sin, *a * sin + *b * cos);
                    }
                }
            });
        }
        keys.extend_from_slice(&k);
        values.extend_from_slice(&v);
        let mut out = vec![0.0; q.len()];
        let to = Open::new(&mut out);
        // One job is one head for one word.
        team.each(lines.count() * self.heads, &|job| {
            let (word, h) = (job / self.heads, job % self.heads);
            let (last, pair) = (before + word, h * pairs / self.heads);
            let q = &q[job * head..][..head];
            let first = (last + 1).saturating_sub(l.window);
            let place = |n: usize| (n * pairs + pair) * head;
            // SAFETY: only this job has this place, and every table was made on a processor with these abilities.
            unsafe {
                let to = to.piece(job * head, head);
                let mut fit: Vec<f32> = (first..=last).map(|n| product(q, &keys[place(n)..][..head]) / (head as f32).sqrt()).collect();
                share(&mut fit);
                fit.iter().enumerate().for_each(|(n, fit)| add_times(to, *fit, &values[place(first + n)..][..head]));
                let open = 1.0 / (1.0 + (-gate[job]).exp());
                to.iter_mut().for_each(|x| *x *= open);
            }
        });
        let lines = Lines::new(team, &out, self.heads * head);
        l.out.times(team, &lines, x);
    }
}

impl Mind {
    /// Goes back to the first words. `near` is what `near()` gave then.
    pub fn back(&mut self, model: &Model, count: usize, near: &Near) {
        assert!(count <= self.count);
        let size = count * model.pairs * model.head;
        self.keys.iter_mut().chain(&mut self.values).for_each(|l| l.truncate(size));
        self.near.clone_from(near);
        self.count = count;
    }

    pub fn near(&self) -> Near {
        self.near.clone()
    }
}

fn add(x: &mut [f32], y: &[f32]) {
    x.iter_mut().zip(y).for_each(|(x, y)| *x += y);
}

/// The numbers get the size 1 on average.
fn normal(x: &mut [f32], scale: &[f32], tiny: f32) {
    let (eights, _) = x.as_chunks::<8>();
    let mut sums = [0f32; 8];
    eights.iter().for_each(|x| sums.iter_mut().zip(x).for_each(|(s, x)| *s += x * x));
    let size = (sums.iter().sum::<f32>() / x.len() as f32 + tiny).sqrt().recip();
    x.iter_mut().zip(scale).for_each(|(x, s)| *x *= size * s);
}

/// Numbers become shares of 1.
fn share(x: &mut [f32]) {
    let top = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    x.iter_mut().for_each(|x| *x = (*x - top).exp());
    let sum: f32 = x.iter().sum();
    x.iter_mut().for_each(|x| *x /= sum);
}

#[target_feature(enable = "avx2,fma")]
fn product(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [[0f32; 8]; 4];
    for (a, b) in a.as_chunks::<32>().0.iter().zip(b.as_chunks::<32>().0) {
        for (k, (a, b)) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0).enumerate() {
            (0..8).for_each(|n| sums[k][n] = a[n].mul_add(b[n], sums[k][n]));
        }
    }
    let rest = a.len() / 32 * 32;
    sums.as_flattened().iter().sum::<f32>() + a[rest..].iter().zip(&b[rest..]).map(|(a, b)| a * b).sum::<f32>()
}

#[target_feature(enable = "avx2,fma")]
fn add_times(to: &mut [f32], x: f32, from: &[f32]) {
    to.iter_mut().zip(from).for_each(|(to, f)| *to = f.mul_add(x, *to));
}

/// `a` becomes `silu(a) * b`. The power of e is good to 6 digits.
#[target_feature(enable = "avx2,fma")]
fn gate(a: &mut [f32], b: &[f32]) {
    for (a, b) in a.as_chunks_mut::<8>().0.iter_mut().zip(b.as_chunks::<8>().0) {
        for (a, b) in a.iter_mut().zip(b) {
            *a = *a / (1.0 + power(-*a)) * b;
        }
    }
}

#[inline(always)]
fn power(x: f32) -> f32 {
    let x = x.clamp(-87.0, 87.0);
    let whole = (x * std::f32::consts::LOG2_E).round_ties_even();
    let rest = whole.mul_add(-1.428_606_8e-6, whole.mul_add(-0.693_145_75, x));
    let sum = rest.mul_add(1.0 / 720.0, 1.0 / 120.0);
    let sum = rest.mul_add(sum, 1.0 / 24.0);
    let sum = rest.mul_add(sum, 1.0 / 6.0);
    let sum = rest.mul_add(sum, 0.5);
    let sum = rest.mul_add(sum, 1.0);
    let sum = rest.mul_add(sum, 1.0);
    // SAFETY: `whole` is between -126 and 126.
    sum * f32::from_bits(((unsafe { whole.to_int_unchecked::<i32>() } + 127) as u32) << 23)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quick_steps_are_right() {
        for n in -860..860 {
            let x = n as f32 / 10.0;
            assert!((power(x) / x.exp() - 1.0).abs() < 1e-5, "{x}");
        }
        let line = |by: usize| (0..77).map(|n| (n * by % 13) as f32 - 6.0).collect::<Vec<f32>>();
        let (a, b) = (line(5), line(7));
        // SAFETY: the tests run on a new processor.
        let sum = unsafe { product(&a, &b) };
        assert_eq!(sum, a.iter().zip(&b).map(|(a, b)| a * b).sum::<f32>());
        let mut shares = vec![1.0, 2.0, 1000.0, 1000.0];
        share(&mut shares);
        assert_eq!(shares, [0.0, 0.0, 0.5, 0.5]);
    }
}
