//! The large tables of the model, with 4 or 6 bits for each number, and row times column with them.
//! The file has one row after the other. Here 8 rows lie side by side, because the processor can
//! then do 8 sums in one step. The form in the file is that of llama.cpp ("Q4_K" and "Q6_K").
use crate::team::{Open, Team};
use std::arch::x86_64::*;

/// So many numbers of a row share a scale.
pub const PART: usize = 256;
pub const ROWS: usize = 8;

/// 256 columns of 8 rows. A number is `bits * scale * d - min * dmin`.
#[repr(C, align(32))]
#[derive(Clone)]
pub struct Four {
    bits: [[u8; 32]; 32],
    scales: [[u8; ROWS]; 8],
    /// For two neighbours: both numbers of a row side by side.
    mins: [[u8; 2 * ROWS]; 4],
    d: [f32; ROWS],
    dmin: [f32; ROWS],
}

/// A number is `(bits - 32) * scale * d`.
#[repr(C, align(32))]
#[derive(Clone)]
pub struct Six {
    low: [[u8; 32]; 32],
    high: [[u8; 32]; 16],
    scales: [[i8; ROWS]; 16],
    d: [f32; ROWS],
}

pub enum Parts {
    Four(Vec<Four>),
    Six(Vec<Six>),
}

pub struct Table {
    pub rows: usize,
    pub columns: usize,
    parts: Parts,
}

/// Which form a table has in the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    Four,
    Six,
}

impl Form {
    /// Bytes for 256 numbers.
    pub fn bytes(self) -> usize {
        match self {
            Form::Four => 144,
            Form::Six => 210,
        }
    }
}

fn half(b: &[u8]) -> f32 {
    let bits = u16::from_le_bytes([b[0], b[1]]);
    let (sign, power, rest) = (f32::from_bits(u32::from(bits >> 15) << 31 | 1f32.to_bits()), (bits >> 10) & 31, f32::from(bits & 1023));
    sign * if power == 0 { rest * 2f32.powi(-24) } else { (1024.0 + rest) * 2f32.powi(i32::from(power) - 25) }
}

impl Four {
    /// `raw` gives the 144 bytes of each row.
    fn new<'a>(raw: impl Fn(usize) -> &'a [u8]) -> Four {
        let mut out = Four { bits: [[0; 32]; 32], scales: [[0; ROWS]; 8], mins: [[0; 2 * ROWS]; 4], d: [0.0; ROWS], dmin: [0.0; ROWS] };
        for r in 0..ROWS {
            let raw = raw(r);
            (out.d[r], out.dmin[r]) = (half(&raw[..2]), half(&raw[2..4]));
            let (s, bits) = (&raw[4..16], &raw[16..]);
            for k in 0..4 {
                let (a, b, c) = (s[k], s[4 + k], s[8 + k]);
                (out.scales[k][r], out.scales[4 + k][r]) = (a & 63, c & 15 | a >> 6 << 4);
                out.mins[k / 2][2 * r + k % 2] = b & 63;
                out.mins[2 + k / 2][2 * r + k % 2] = c >> 4 | b >> 6 << 4;
            }
            for column in 0..PART {
                let byte = bits[column / 64 * 32 + column % 32];
                let x = if column % 64 < 32 { byte & 15 } else { byte >> 4 };
                // In a part of 32 columns, the second 16 are the upper half of the bytes.
                let to = &mut out.bits[column / 32 * 4 + column % 16 / 4][4 * r + column % 4];
                *to |= if column % 32 < 16 { x } else { x << 4 };
            }
        }
        out
    }

    fn one(&self, r: usize, column: usize) -> f32 {
        let (byte, part) = (self.bits[column / 32 * 4 + column % 16 / 4][4 * r + column % 4], column / 32);
        let x = if column % 32 < 16 { byte & 15 } else { byte >> 4 };
        f32::from(x) * f32::from(self.scales[part][r]) * self.d[r] - f32::from(self.mins[part / 2][2 * r + part % 2]) * self.dmin[r]
    }
}

impl Six {
    fn new<'a>(raw: impl Fn(usize) -> &'a [u8]) -> Six {
        let mut out = Six { low: [[0; 32]; 32], high: [[0; 32]; 16], scales: [[0; ROWS]; 16], d: [0.0; ROWS] };
        for r in 0..ROWS {
            let raw = raw(r);
            let (low, high, scales) = (&raw[..128], &raw[128..192], &raw[192..208]);
            out.d[r] = half(&raw[208..]);
            (0..16).for_each(|s| out.scales[s][r] = scales[s] as i8);
            for column in 0..PART {
                let at = column / 128 * 64 + column % 64;
                let l = if column % 128 < 64 { low[at] & 15 } else { low[at] >> 4 };
                let h = high[column / 128 * 32 + column % 32] >> (column % 128 / 32 * 2) & 3;
                let (four, place) = (column / 4, 4 * r + column % 4);
                out.low[four / 2][place] |= l << (four % 2 * 4);
                out.high[four / 4][place] |= h << (four % 4 * 2);
            }
        }
        out
    }

    fn one(&self, r: usize, column: usize) -> f32 {
        let (four, place) = (column / 4, 4 * r + column % 4);
        let x = self.low[four / 2][place] >> (four % 2 * 4) & 15 | (self.high[four / 4][place] >> (four % 4 * 2) & 3) << 4;
        (f32::from(x) - 32.0) * f32::from(self.scales[column / 16][r]) * self.d[r]
    }
}

/// 256 fractions as whole numbers from -127 to 127 with one scale.
#[repr(C, align(32))]
#[derive(Clone)]
pub struct Bytes {
    q: [i8; PART],
    /// The sum of each 16.
    sums: [i16; 16],
    scale: f32,
}

#[target_feature(enable = "avx2,fma")]
fn to_bytes(x: &[f32], out: &mut [Bytes]) {
    for (x, out) in x.as_chunks::<PART>().0.iter().zip(out) {
        let mut tops = [0f32; 8];
        for x in x.as_chunks::<8>().0 {
            tops.iter_mut().zip(x).for_each(|(t, x)| *t = t.max(x.abs()));
        }
        let top = tops.iter().fold(0f32, |a, b| a.max(*b));
        out.scale = top / 127.0;
        let turn = if top > 0.0 { 127.0 / top } else { 0.0 };
        for ((x, q), sum) in x.as_chunks::<16>().0.iter().zip(out.q.as_chunks_mut::<16>().0).zip(&mut out.sums) {
            let mut whole = [0i32; 16];
            // SAFETY: always between -127 and 127. "Not a number" would be some whole number, too.
            whole.iter_mut().zip(x).for_each(|(w, x)| *w = unsafe { (x * turn).round_ties_even().to_int_unchecked() });
            q.iter_mut().zip(&whole).for_each(|(q, w)| *q = *w as i8);
            *sum = whole.iter().sum::<i32>() as i16;
        }
    }
}

/// Many lines of fractions, ready for `Table::times`.
pub struct Lines {
    bytes: Vec<Bytes>,
    parts: usize,
}

impl Lines {
    pub fn new(team: &mut Team, x: &[f32], columns: usize) -> Lines {
        let parts = columns / PART;
        let mut bytes = vec![Bytes { q: [0; PART], sums: [0; 16], scale: 0.0 }; x.len() / PART];
        // SAFETY: nobody makes a table without these abilities, see `Table::new`.
        team.pieces(&mut bytes, parts * 4, |n, to| unsafe { to_bytes(&x[n * columns * 4..], to) });
        Lines { bytes, parts }
    }

    fn line(&self, n: usize) -> &[Bytes] {
        &self.bytes[n * self.parts..][..self.parts]
    }

    pub fn count(&self) -> usize {
        self.bytes.len() / self.parts
    }
}

/// True when this processor can do the wide steps. It is so since about 2013.
pub fn can() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
}

impl Table {
    /// From the rows as they are in the file.
    pub fn new(team: &mut Team, form: Form, rows: usize, columns: usize, raw: &[u8]) -> Result<Table, String> {
        let line = columns / PART * form.bytes();
        if !columns.is_multiple_of(PART) || !rows.is_multiple_of(ROWS) || raw.len() != rows * line {
            return Err(format!("a table of {rows} times {columns} in {} bytes", raw.len()));
        }
        if !can() {
            return Err("this processor is too old".into());
        }
        let wide = columns / PART;
        let at = |n: usize, r: usize| &raw[(n / wide * ROWS + r) * line + n % wide * form.bytes()..][..form.bytes()];
        fn fill<T: Send + Clone>(team: &mut Team, count: usize, wide: usize, empty: T, new: impl Fn(usize) -> T + Sync) -> Vec<T> {
            let mut all = vec![empty; count];
            team.pieces(&mut all, wide * 4, |n, to| to.iter_mut().enumerate().for_each(|(k, to)| *to = new(n * wide * 4 + k)));
            all
        }
        let count = rows / ROWS * wide;
        let zero = [0; 210];
        let parts = match form {
            Form::Four => Parts::Four(fill(team, count, wide, Four::new(|_| &zero[..144]), |n| Four::new(|r| at(n, r)))),
            Form::Six => Parts::Six(fill(team, count, wide, Six::new(|_| &zero), |n| Six::new(|r| at(n, r)))),
        };
        Ok(Table { rows, columns, parts })
    }

    /// One row as fractions.
    pub fn row(&self, r: usize) -> Vec<f32> {
        let wide = self.columns / PART;
        let one = |c: usize| match &self.parts {
            Parts::Four(p) => p[r / ROWS * wide + c / PART].one(r % ROWS, c % PART),
            Parts::Six(p) => p[r / ROWS * wide + c / PART].one(r % ROWS, c % PART),
        };
        (0..self.columns).map(one).collect()
    }

    /// Each line times each row: `out` gets one line of `rows` numbers for each line of `x`.
    pub fn times(&self, team: &mut Team, x: &Lines, out: &mut Vec<f32>) {
        let (lines, wide) = (x.count(), self.columns / PART);
        assert_eq!(x.parts, wide);
        out.clear();
        out.resize(lines * self.rows, 0.0);
        /// So many groups of rows are one job.
        const JOB: usize = 16;
        let to = Open::new(out);
        team.each((self.rows / ROWS).div_ceil(JOB), &|job| {
            for group in (job * JOB..self.rows / ROWS).take(JOB) {
                for first in (0..lines).step_by(4) {
                    let mut sums = [[0f32; ROWS]; 4];
                    let some = 4.min(lines - first);
                    // SAFETY: `new` made this table, so the processor has these abilities.
                    unsafe {
                        match &self.parts {
                            Parts::Four(p) => some_lines(some, |n| x.line(first + n), &mut sums, &p[group * wide..][..wide]),
                            Parts::Six(p) => some_lines(some, |n| x.line(first + n), &mut sums, &p[group * wide..][..wide]),
                        }
                    }
                    for (n, sums) in sums[..some].iter().enumerate() {
                        // SAFETY: only this job has these rows, and each line has its own place.
                        unsafe { to.piece((first + n) * self.rows + group * ROWS, ROWS) }.copy_from_slice(sums);
                    }
                }
            }
        });
    }
}

trait Group: Sized {
    /// 8 rows times `N` lines.
    ///
    /// # Safety
    /// The processor has AVX2 and FMA.
    unsafe fn times<const N: usize>(group: &[Self], x: [&[Bytes]; N], out: &mut [[f32; ROWS]; 4]);
}

/// # Safety
/// The processor has AVX2 and FMA.
unsafe fn some_lines<'a, G: Group>(count: usize, x: impl Fn(usize) -> &'a [Bytes], out: &mut [[f32; ROWS]; 4], group: &[G]) {
    // SAFETY: the caller promised it.
    unsafe {
        match count {
            1 => G::times(group, [x(0)], out),
            2 => G::times(group, [x(0), x(1)], out),
            3 => G::times(group, [x(0), x(1), x(2)], out),
            _ => G::times(group, [x(0), x(1), x(2), x(3)], out),
        }
    }
}

/// Four numbers of the line, for all 8 rows.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn four_of(x: &Bytes, at: usize) -> __m256i {
    let (four, _) = x.q.as_chunks::<4>();
    _mm256_set1_epi32(i32::from_le_bytes(four[at].map(|b| b as u8)))
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn load(b: &[u8; 32]) -> __m256i {
    // SAFETY: there are 32 bytes.
    unsafe { _mm256_loadu_si256(b.as_ptr().cast()) }
}

impl Group for Four {
    #[target_feature(enable = "avx2,fma")]
    unsafe fn times<const N: usize>(group: &[Four], x: [&[Bytes]; N], out: &mut [[f32; ROWS]; 4]) {
        let low = _mm256_set1_epi8(15);
        let mut all = [_mm256_setzero_ps(); N];
        for (n, g) in group.iter().enumerate() {
            let x = x.map(|x| &x[n]);
            let (mut sums, mut less) = ([_mm256_setzero_si256(); N], [_mm256_setzero_si256(); N]);
            for part in 0..8 {
                // 16 products of at most 15 * 127 fit into 16 bits.
                let mut small = [_mm256_setzero_si256(); N];
                for v in 0..4 {
                    let bits = load(&g.bits[part * 4 + v]);
                    let (a, b) = (_mm256_and_si256(bits, low), _mm256_and_si256(_mm256_srli_epi16(bits, 4), low));
                    for (small, x) in small.iter_mut().zip(x) {
                        let two = _mm256_add_epi16(_mm256_maddubs_epi16(a, four_of(x, part * 8 + v)), _mm256_maddubs_epi16(b, four_of(x, part * 8 + 4 + v)));
                        *small = _mm256_add_epi16(*small, two);
                    }
                }
                let scale = _mm256_cvtepu8_epi32(_mm_set_epi64x(0, i64::from_le_bytes(g.scales[part])));
                let scale = _mm256_or_si256(scale, _mm256_slli_epi32(scale, 16));
                sums.iter_mut().zip(small).for_each(|(s, small)| *s = _mm256_add_epi32(*s, _mm256_madd_epi16(small, scale)));
            }
            for (two, mins) in g.mins.iter().enumerate() {
                // SAFETY: there are 16 bytes.
                let mins = _mm256_cvtepu8_epi16(unsafe { _mm_loadu_si128(mins.as_ptr().cast()) });
                for (less, x) in less.iter_mut().zip(x) {
                    let of = |k: usize| i32::from(x.sums[4 * two + k] + x.sums[4 * two + k + 1]);
                    *less = _mm256_add_epi32(*less, _mm256_madd_epi16(mins, _mm256_set1_epi32(of(0) & 0xFFFF | of(2) << 16)));
                }
            }
            // SAFETY: there are 8 numbers.
            let (d, dmin) = unsafe { (_mm256_loadu_ps(g.d.as_ptr()), _mm256_loadu_ps(g.dmin.as_ptr())) };
            for (k, all) in all.iter_mut().enumerate() {
                let one = _mm256_fnmadd_ps(_mm256_cvtepi32_ps(less[k]), dmin, _mm256_mul_ps(_mm256_cvtepi32_ps(sums[k]), d));
                *all = _mm256_fmadd_ps(one, _mm256_set1_ps(x[k].scale), *all);
            }
        }
        // SAFETY: there are 8 numbers.
        out.iter_mut().zip(all).for_each(|(out, all)| unsafe { _mm256_storeu_ps(out.as_mut_ptr(), all) });
    }
}

impl Group for Six {
    #[target_feature(enable = "avx2,fma")]
    unsafe fn times<const N: usize>(group: &[Six], x: [&[Bytes]; N], out: &mut [[f32; ROWS]; 4]) {
        let (low, h0, h1) = (_mm256_set1_epi8(15), _mm256_set1_epi8(3), _mm256_set1_epi8(12));
        let h2 = _mm256_set1_epi8(48);
        let mut all = [_mm256_setzero_ps(); N];
        for (n, g) in group.iter().enumerate() {
            let x = x.map(|x| &x[n]);
            let mut sums = [_mm256_setzero_si256(); N];
            for part in 0..16 {
                let (l0, l1, h) = (load(&g.low[2 * part]), load(&g.low[2 * part + 1]), load(&g.high[part]));
                let up = |l| _mm256_and_si256(_mm256_srli_epi16(l, 4), low);
                let a = _mm256_or_si256(_mm256_and_si256(l0, low), _mm256_slli_epi16(_mm256_and_si256(h, h0), 4));
                let b = _mm256_or_si256(up(l0), _mm256_slli_epi16(_mm256_and_si256(h, h1), 2));
                let c = _mm256_or_si256(_mm256_and_si256(l1, low), _mm256_and_si256(h, h2));
                let d = _mm256_or_si256(up(l1), _mm256_and_si256(_mm256_srli_epi16(h, 2), h2));
                let scale = _mm256_cvtepi8_epi32(_mm_set_epi64x(0, i64::from_le_bytes(g.scales[part].map(|s| s as u8))));
                let scale = _mm256_blend_epi16(scale, _mm256_slli_epi32(scale, 16), 0b1010_1010);
                for (sum, x) in sums.iter_mut().zip(x) {
                    let of = |bits, k| _mm256_maddubs_epi16(bits, four_of(x, part * 4 + k));
                    // 4 products of at most 63 * 127 fit into 16 bits.
                    let (ab, cd) = (_mm256_add_epi16(of(a, 0), of(b, 1)), _mm256_add_epi16(of(c, 2), of(d, 3)));
                    // The bits are 32 too large, so 32 times the sum of the line goes away.
                    let less = _mm256_set1_epi16(-16 * x.sums[part]);
                    let three = _mm256_add_epi32(_mm256_madd_epi16(ab, scale), _mm256_madd_epi16(cd, scale));
                    *sum = _mm256_add_epi32(*sum, _mm256_add_epi32(three, _mm256_madd_epi16(less, scale)));
                }
            }
            // SAFETY: there are 8 numbers.
            let d = unsafe { _mm256_loadu_ps(g.d.as_ptr()) };
            for (k, all) in all.iter_mut().enumerate() {
                *all = _mm256_fmadd_ps(_mm256_mul_ps(_mm256_cvtepi32_ps(sums[k]), d), _mm256_set1_ps(x[k].scale), *all);
            }
        }
        // SAFETY: there are 8 numbers.
        out.iter_mut().zip(all).for_each(|(out, all)| unsafe { _mm256_storeu_ps(out.as_mut_ptr(), all) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team;

    /// The same bytes read as the description of the form says it, number by number.
    fn plain(form: Form, raw: &[u8]) -> Vec<f32> {
        let mut out = vec![0.0; PART];
        if form == Form::Four {
            let (d, dmin, s, bits) = (half(raw), half(&raw[2..]), &raw[4..16], &raw[16..]);
            for (n, out) in out.iter_mut().enumerate() {
                let (part, k) = (n / 32, n / 32 % 4);
                let (scale, min) = if part < 4 { (s[k] & 63, s[4 + k] & 63) } else { (s[8 + k] & 15 | s[k] >> 6 << 4, s[8 + k] >> 4 | s[4 + k] >> 6 << 4) };
                let byte = bits[n / 64 * 32 + n % 32];
                let x = if n % 64 < 32 { byte & 15 } else { byte >> 4 };
                *out = d * f32::from(scale) * f32::from(x) - dmin * f32::from(min);
            }
        } else {
            for (n, out) in out.iter_mut().enumerate() {
                let (l, h) = (raw[n / 128 * 64 + n % 64], raw[128 + n / 128 * 32 + n % 32]);
                let x = (if n % 128 < 64 { l & 15 } else { l >> 4 }) | (h >> (n % 128 / 32 * 2) & 3) << 4;
                *out = half(&raw[208..]) * f32::from(raw[192 + n / 16] as i8) * (f32::from(x) - 32.0);
            }
        }
        out
    }

    #[test]
    fn halves_are_read_right() {
        for (bits, value) in [(0x3C00u16, 1.0), (0xC000, -2.0), (0x3555, 0.333_251_95), (1, 5.960_464_5e-8), (0, 0.0)] {
            assert_eq!(half(&bits.to_le_bytes()), value);
        }
    }

    #[test]
    fn the_wide_steps_are_the_plain_ones() {
        let mut seed = 1u32;
        let mut chance = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for (form, rows, columns, lines) in [(Form::Four, 24, 512, 7), (Form::Six, 16, 768, 6), (Form::Four, 8, 256, 1), (Form::Six, 8, 256, 1)] {
            let size = form.bytes();
            let mut raw: Vec<u8> = (0..rows * columns / PART * size).map(|_| chance()).collect();
            for part in raw.chunks_exact_mut(size) {
                // A sensible scale, about 0.01.
                let places: &[usize] = if form == Form::Four { &[1, 3] } else { &[209] };
                places.iter().for_each(|p| part[*p] = 0x21);
            }
            let x: Vec<f32> = (0..lines * columns).map(|n| if n < 256 { 1.0 } else { f32::from(chance()) - 128.0 }).collect();
            let table: Vec<f32> = raw.chunks_exact(size).flat_map(|part| plain(form, part)).collect();
            team::with(2, |team| {
                let t = Table::new(team, form, rows, columns, &raw).unwrap();
                assert_eq!((0..rows).flat_map(|r| t.row(r)).collect::<Vec<_>>(), table);
                let mut out = vec![];
                let x2 = Lines::new(team, &x, columns);
                t.times(team, &x2, &mut out);
                for (n, got) in out.iter().enumerate() {
                    let (line, row) = (n / rows, n % rows);
                    let pairs = || x[line * columns..][..columns].iter().zip(&table[row * columns..][..columns]);
                    let want: f64 = pairs().map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
                    // The bytes of the line are rounded, so the largest possible fault is known.
                    let room: f64 = pairs().map(|(_, b)| f64::from(b.abs())).sum::<f64>() * 0.51 * 128.0 / 127.0;
                    assert!((f64::from(*got) - want).abs() <= room.max(1e-3), "{form:?} line {line} row {row}: {got} and not {want}");
                    if line == 0 && columns == 256 {
                        assert!((f64::from(*got) - want).abs() <= want.abs() * 1e-5 + 1e-2, "all ones are exact: {got} and not {want}");
                    }
                }
            });
        }
        team::with(1, |team| assert!(Table::new(team, Form::Four, 8, 256, &[0; 5]).is_err()));
    }
}
