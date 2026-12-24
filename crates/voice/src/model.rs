//! Runs a speech model: reads a file in the "ORT" format of ONNX Runtime and does its steps, one
//! after the other. It knows only the kinds of steps that our ears need. The meaning of each step
//! is in the public descriptions of ONNX and of ONNX Runtime ("com.microsoft").
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    F(Vec<f32>),
    I(Vec<i64>),
    U(Vec<u8>),
}
use Data::{F, I, U};

/// Numbers in a grid with any number of directions. True and false are whole numbers here.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Data,
}

impl Tensor {
    pub fn new(shape: &[usize], data: Data) -> Tensor {
        let t = Tensor { shape: shape.to_vec(), data };
        assert_eq!(t.size(), t.shape.iter().product::<usize>(), "{shape:?}");
        t
    }

    fn size(&self) -> usize {
        match &self.data {
            F(d) => d.len(),
            I(d) => d.len(),
            U(d) => d.len(),
        }
    }

    pub fn f(&self) -> &[f32] {
        let F(d) = &self.data else { panic!("fractions wanted") };
        d
    }

    fn i(&self) -> &[i64] {
        let I(d) = &self.data else { panic!("whole numbers wanted") };
        d
    }

    fn u(&self) -> &[u8] {
        let U(d) = &self.data else { panic!("bytes wanted") };
        d
    }
}

/// The same work for each kind of number.
macro_rules! each {
    ($data:expr, $d:ident => $work:expr) => {
        match $data {
            F($d) => F($work),
            I($d) => I($work),
            U($d) => U($work),
        }
    };
}

// ---- The file. It is a "FlatBuffer": tables that point to each other.

#[derive(Clone, Copy)]
struct Table<'a> {
    file: &'a [u8],
    at: usize,
}

fn four(file: &[u8], at: usize) -> Option<[u8; 4]> {
    file.get(at..)?.first_chunk().copied()
}

fn number(file: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(four(file, at)?) as usize)
}

fn long(file: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(*file.get(at..)?.first_chunk()?))
}

impl<'a> Table<'a> {
    /// The place of a field. `None`: it is not in this table.
    fn field(self, n: usize) -> Option<usize> {
        let list = self.at.checked_add_signed(-(i32::from_le_bytes(four(self.file, self.at)?) as isize))?;
        let short = |at: usize| Some(u16::from_le_bytes(*self.file.get(at..)?.first_chunk()?) as usize);
        let place = 4 + 2 * n;
        let offset = if place < short(list)? { short(list + place)? } else { 0 };
        (offset > 0).then_some(self.at + offset)
    }

    /// Where a field points to.
    fn follow(self, n: usize) -> Option<usize> {
        let at = self.field(n)?;
        Some(at + number(self.file, at)?)
    }

    fn table(self, n: usize) -> Option<Table<'a>> {
        Some(Table { at: self.follow(n)?, ..self })
    }

    fn bytes(self, n: usize, size: usize) -> &'a [u8] {
        let get = || {
            let at = self.follow(n)?;
            self.file.get(at + 4..)?.get(..number(self.file, at)?.checked_mul(size)?)
        };
        get().unwrap_or(&[])
    }

    fn text(self, n: usize) -> &'a str {
        std::str::from_utf8(self.bytes(n, 1)).unwrap_or("")
    }

    fn longs(self, n: usize) -> Vec<i64> {
        self.bytes(n, 8).as_chunks().0.iter().map(|b| i64::from_le_bytes(*b)).collect()
    }

    fn int(self, n: usize) -> usize {
        self.field(n).and_then(|at| number(self.file, at)).unwrap_or(0)
    }

    /// The places that a list of tables or texts points to.
    fn list(self, n: usize) -> Vec<Table<'a>> {
        let start = self.follow(n).unwrap_or(0) + 4;
        let points = self.bytes(n, 4).as_chunks::<4>().0.iter().enumerate();
        points.map(|(k, p)| Table { at: start + 4 * k + u32::from_le_bytes(*p) as usize, ..self }).collect()
    }

    fn texts(self, n: usize) -> Vec<&'a str> {
        let read = |t: Table<'a>| std::str::from_utf8(self.file.get(t.at + 4..)?.get(..number(self.file, t.at)?)?).ok();
        self.list(n).into_iter().map(|t| read(t).unwrap_or("")).collect()
    }

    fn tensor(self) -> Result<Tensor, String> {
        let shape: Vec<usize> = self.longs(2).into_iter().map(|d| d as usize).collect();
        let raw = self.bytes(4, 1);
        let data = match self.int(3) {
            1 => F(raw.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect()),
            2 => U(raw.to_vec()),
            3 => I(raw.iter().map(|b| (*b as i8).into()).collect()),
            6 => I(raw.as_chunks().0.iter().map(|b| i32::from_le_bytes(*b).into()).collect()),
            7 => I(raw.as_chunks().0.iter().map(|b| i64::from_le_bytes(*b)).collect()),
            9 => I(raw.iter().map(|b| (*b).into()).collect()),
            other => return Err(format!("numbers of the kind {other}")),
        };
        let t = Tensor { shape, data };
        let size = t.shape.iter().try_fold(1usize, |n, d| n.checked_mul(*d));
        if size == Some(t.size()) { Ok(t) } else { Err("a grid with the wrong size".into()) }
    }
}

// ---- The steps

enum Setting {
    I(i64),
    F(f32),
    List(Vec<i64>),
}

struct Step {
    kind: String,
    /// Places in the list of values. `None` is an input that is not given.
    inputs: Vec<Option<usize>>,
    outputs: Vec<usize>,
    settings: HashMap<String, Setting>,
    /// Values that nobody needs after this step.
    done: Vec<usize>,
    /// For the large tables of bytes: the sum of each column.
    sums: Vec<i32>,
}

impl Step {
    fn int(&self, name: &str, default: i64) -> i64 {
        if let Some(Setting::I(i)) = self.settings.get(name) { *i } else { default }
    }

    fn list(&self, name: &str) -> &[i64] {
        if let Some(Setting::List(l)) = self.settings.get(name) { l } else { &[] }
    }
}

type Value = Arc<Tensor>;

pub struct Model {
    steps: Vec<Step>,
    /// What the file holds. The other places are filled while it runs.
    fixed: Vec<Option<Value>>,
    inputs: HashMap<String, usize>,
    outputs: Vec<usize>,
}

impl Model {
    pub fn load(file: &Path) -> Result<Model, String> {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        Model::read(&bytes).map_err(|e| format!("{} is damaged: {e}", file.display()))
    }

    fn read(file: &[u8]) -> Result<Model, String> {
        if file.get(4..8) != Some(b"ORTM") {
            return Err("it is no model".into());
        }
        let root = Table { file, at: number(file, 0).unwrap_or(0) };
        let graph = root.table(1).and_then(|m| m.table(7)).ok_or("there is no graph")?;
        let mut names: HashMap<&str, usize> = HashMap::new();
        let mut fixed: Vec<Option<Value>> = vec![];
        for t in graph.list(0) {
            names.insert(t.text(0), fixed.len());
            fixed.push(Some(Arc::new(t.tensor()?)));
        }
        let mut place = |name| *names.entry(name).or_insert_with(|| {
            fixed.push(None);
            fixed.len() - 1
        });
        let inputs: HashMap<String, usize> = graph.texts(5).into_iter().map(|n| (n.to_string(), place(n))).collect();
        let mut open = vec![];
        for n in graph.list(2) {
            let mut settings = HashMap::new();
            for a in n.list(10) {
                let value = match a.int(2) {
                    1 => Setting::F(a.field(3).and_then(|at| four(file, at)).map_or(0.0, f32::from_le_bytes)),
                    2 => Setting::I(a.field(4).and_then(|at| long(file, at)).unwrap_or(0)),
                    7 => Setting::List(a.longs(9)),
                    _ => continue,
                };
                settings.insert(a.text(0).to_string(), value);
            }
            let inputs = n.texts(8).into_iter().map(|i| (!i.is_empty()).then(|| place(i))).collect();
            let outputs = n.texts(9).into_iter().map(&mut place).collect();
            open.push(Step { kind: n.text(5).into(), inputs, outputs, settings, done: vec![], sums: vec![] });
        }
        let outputs: Vec<usize> = graph.texts(6).into_iter().map(&mut place).collect();

        if open.is_empty() || outputs.is_empty() {
            return Err("it has no steps".into());
        }

        // The file has the steps in any order. A step can go when all its inputs are there.
        let mut there: Vec<bool> = fixed.iter().map(Option::is_some).collect();
        inputs.values().for_each(|i| there[*i] = true);
        let mut steps: Vec<Step> = vec![];
        while !open.is_empty() {
            let (ready, later): (Vec<_>, Vec<_>) = open.into_iter().partition(|s| s.inputs.iter().flatten().all(|i| there[*i]));
            if ready.is_empty() {
                return Err("a step has no input".into());
            }
            ready.iter().flat_map(|s| &s.outputs).for_each(|o| there[*o] = true);
            steps.extend(ready);
            open = later;
        }
        let mut kept: Vec<bool> = fixed.iter().map(Option::is_some).collect();
        outputs.iter().for_each(|o| kept[*o] = true);
        for s in steps.iter_mut().rev() {
            for i in s.inputs.iter().flatten().chain(&s.outputs) {
                if !std::mem::replace(&mut kept[*i], true) {
                    s.done.push(*i);
                }
            }
            let table = match &*s.kind {
                "DynamicQuantizeMatMul" | "MatMulIntegerToFloat" => s.inputs[1].and_then(|i| fixed[i].as_ref()).ok_or("a table is missing")?,
                _ => continue,
            };
            s.sums = vec![0; *table.shape.last().ok_or("a table is empty")?];
            for row in table.u().chunks_exact(s.sums.len()) {
                s.sums.iter_mut().zip(row).for_each(|(s, w)| *s += i32::from(*w));
            }
        }
        Ok(Model { steps, fixed, inputs, outputs })
    }

    /// An input that is the same each time.
    pub fn fix(&mut self, name: &str, value: Tensor) {
        self.fixed[self.inputs[name]] = Some(Arc::new(value));
    }

    pub fn run(&self, inputs: Vec<(&str, Tensor)>) -> Vec<Tensor> {
        let mut values = self.fixed.clone();
        for (name, t) in inputs {
            values[self.inputs[name]] = Some(Arc::new(t));
        }
        for s in &self.steps {
            let given: Vec<Option<&Tensor>> = s.inputs.iter().map(|i| i.and_then(|i| values[i].as_deref())).collect();
            for (place, t) in s.outputs.iter().zip(go(s, &given)) {
                values[*place] = Some(Arc::new(t));
            }
            s.done.iter().for_each(|i| values[*i] = None);
        }
        let mut out = |i: &usize| Arc::unwrap_or_clone(values[*i].take().expect("all steps ran"));
        self.outputs.iter().map(&mut out).collect()
    }
}

/// A direction can count from the end.
fn from_end(n: i64, all: usize) -> usize {
    if n < 0 { (n + all as i64) as usize } else { n as usize }
}

fn floats(t: &Tensor, f: impl Fn(f32) -> f32) -> Tensor {
    Tensor { shape: t.shape.clone(), data: F(t.f().iter().map(|x| f(*x)).collect()) }
}

/// Numbers before, at and after a direction.
fn around(shape: &[usize], axis: usize) -> (usize, usize, usize) {
    (shape[..axis].iter().product(), shape[axis], shape[axis + 1..].iter().product())
}

fn go(s: &Step, x: &[Option<&Tensor>]) -> Vec<Tensor> {
    let get = |n: usize| x.get(n).copied().flatten();
    let a = get(0).expect("every step has an input");
    let b = || get(1).expect("this step has two inputs");
    let axis = |default| from_end(s.int("axis", default), a.shape.len());
    let one = match &*s.kind {
        "Add" => math(a, b(), |x, y| x + y, |x, y| x + y),
        "Sub" => math(a, b(), |x, y| x - y, |x, y| x - y),
        "Mul" => math(a, b(), |x, y| x * y, |x, y| x * y),
        "Div" => math(a, b(), |x, y| x / y, |x, y| x / y),
        "Pow" => math(a, b(), f32::powf, |x, y| x.pow(y as u32)),
        "GreaterOrEqual" => math(a, b(), |x, y| f32::from(x >= y), |x, y| (x >= y).into()),
        "LessOrEqual" => math(a, b(), |x, y| f32::from(x <= y), |x, y| (x <= y).into()),
        "And" => math(a, b(), |x, y| x * y, |x, y| x & y),
        "Not" => Tensor { shape: a.shape.clone(), data: I(a.i().iter().map(|x| 1 - x).collect()) },
        "Einsum" => outer(a, b()),
        "Where" => choose(a, b(), get(2).expect("Where has three inputs")),
        "Neg" => floats(a, |x| -x),
        "Sqrt" => floats(a, f32::sqrt),
        "Sin" => floats(a, f32::sin),
        "Cos" => floats(a, f32::cos),
        "Asinh" => floats(a, f32::asinh),
        "Erf" => floats(a, erf),
        "QuickGelu" => floats(a, |x| x / (1.0 + (-x).exp())),
        "Clip" => {
            let (low, high) = (get(1).map_or(i64::MIN, |t| t.i()[0]), get(2).map_or(i64::MAX, |t| t.i()[0]));
            Tensor { shape: a.shape.clone(), data: I(a.i().iter().map(|x| *x.max(&low).min(&high)).collect()) }
        }
        "Cast" => {
            let data = match (&a.data, s.int("to", 1)) {
                (I(d), 1) => F(d.iter().map(|x| *x as f32).collect()),
                (same, _) => same.clone(),
            };
            Tensor { shape: a.shape.clone(), data }
        }
        "Range" => {
            let (to, step) = (b(), get(2).expect("Range has three inputs"));
            let data = match &a.data {
                F(d) => F((0..).map(|n| d[0] + n as f32 * step.f()[0]).take_while(|v| *v < to.f()[0]).collect()),
                _ => I((a.i()[0]..to.i()[0]).step_by(step.i()[0] as usize).collect()),
            };
            Tensor { shape: vec![match &data { F(d) => d.len(), I(d) => d.len(), U(d) => d.len() }], data }
        }
        "Shape" => {
            let end = |n, d| (from_end(s.int(n, d), a.shape.len())).min(a.shape.len());
            let part = &a.shape[end("start", 0)..end("end", a.shape.len() as i64)];
            Tensor::new(&[part.len()], I(part.iter().map(|d| *d as i64).collect()))
        }
        "Reshape" => {
            let mut shape: Vec<i64> = b().i().to_vec();
            if s.int("allowzero", 0) == 0 {
                shape.iter_mut().zip(&a.shape).filter(|(to, _)| **to == 0).for_each(|(to, from)| *to = *from as i64);
            }
            let known: i64 = shape.iter().filter(|d| **d >= 0).product();
            shape.iter_mut().filter(|d| **d < 0).for_each(|d| *d = a.size() as i64 / known.max(1));
            Tensor::new(&shape.iter().map(|d| *d as usize).collect::<Vec<_>>(), a.data.clone())
        }
        "Unsqueeze" => {
            let mut shape = a.shape.clone();
            let mut at: Vec<_> = b().i().iter().map(|n| from_end(*n, a.shape.len() + b().size())).collect();
            at.sort_unstable();
            at.into_iter().for_each(|n| shape.insert(n, 1));
            Tensor::new(&shape, a.data.clone())
        }
        "Squeeze" => {
            let at: Option<Vec<_>> = get(1).map(|t| t.i().iter().map(|n| from_end(*n, a.shape.len())).collect());
            let gone = |n: usize, d: usize| at.as_ref().map_or(d == 1, |l| l.contains(&n));
            let shape: Vec<_> = a.shape.iter().enumerate().filter(|(n, d)| !gone(*n, **d)).map(|(_, d)| *d).collect();
            Tensor::new(&shape, a.data.clone())
        }
        "Concat" => {
            let axis = axis(0);
            let all: Vec<&Tensor> = x.iter().flatten().copied().collect();
            let mut shape = a.shape.clone();
            shape[axis] = all.iter().map(|t| t.shape[axis]).sum();
            let (rows, _, _) = around(&a.shape, axis);
            let mut data = match &a.data { F(_) => F(vec![]), I(_) => I(vec![]), U(_) => U(vec![]) };
            for row in 0..rows {
                for t in &all {
                    let n = t.size() / rows;
                    match (&mut data, &t.data) {
                        (F(to), F(d)) => to.extend(&d[row * n..][..n]),
                        (I(to), I(d)) => to.extend(&d[row * n..][..n]),
                        (U(to), U(d)) => to.extend(&d[row * n..][..n]),
                        _ => panic!("different kinds of numbers"),
                    }
                }
            }
            Tensor::new(&shape, data)
        }
        "Slice" => {
            let mut out = a.clone();
            for n in 0..b().size() {
                let axis = get(3).map_or(n, |t| from_end(t.i()[n], a.shape.len()));
                assert!(get(4).is_none_or(|t| t.i()[n] == 1), "Slice with steps");
                let size = out.shape[axis] as i64;
                let place = |v: i64| (if v < 0 { v.saturating_add(size) } else { v }).clamp(0, size) as usize;
                let (from, to) = (place(b().i()[n]), place(get(2).expect("Slice has an end").i()[n]));
                out = part(&out, axis, from, to.max(from));
            }
            out
        }
        "Split" => {
            let (axis, n) = (axis(0), s.outputs.len());
            let size = a.shape[axis].div_ceil(n);
            return (0..n).map(|k| part(a, axis, k * size, ((k + 1) * size).min(a.shape[axis]))).collect();
        }
        "Gather" => {
            let axis = axis(0);
            let (rows, size, n) = around(&a.shape, axis);
            let places: Vec<usize> = (0..rows).flat_map(|r| b().i().iter().map(move |i| (r * size + from_end(*i, size)) * n)).collect();
            let shape = [&a.shape[..axis], &b().shape, &a.shape[axis + 1..]].concat();
            Tensor::new(&shape, each!(&a.data, d => pieces(d, places.into_iter(), n)))
        }
        "Transpose" => transpose(a, &s.list("perm").iter().map(|p| *p as usize).collect::<Vec<_>>()),
        "ReduceMean" => {
            let n = *a.shape.last().expect("not a single number");
            let mut shape = a.shape.clone();
            *shape.last_mut().expect("not a single number") = 1;
            Tensor::new(&shape, F(a.f().chunks_exact(n).map(|c| c.iter().sum::<f32>() / n as f32).collect()))
        }
        "Softmax" => softmax(a),
        "LayerNormalization" => normal(a.clone(), b().f(), get(2), s),
        "SkipLayerNormalization" => normal(math(a, b(), |x, y| x + y, |x, y| x + y), get(2).expect("a scale").f(), get(3), s),
        "MatMul" | "FusedMatMul" => {
            let alpha = if let Some(Setting::F(f)) = s.settings.get("alpha") { *f } else { 1.0 };
            multiply(a, b(), s.int("transB", 0) == 1, alpha)
        }
        "Conv" => conv(a, b(), get(2).expect("a bias").f(), s.list("strides")[0] as usize),
        "DequantizeLinear" => {
            let (scale, zero) = (b().f()[0], f32::from(get(2).map_or(0, |z| z.u()[0])));
            Tensor { shape: a.shape.clone(), data: F(a.u().iter().map(|x| (f32::from(*x) - zero) * scale).collect()) }
        }
        "DynamicQuantizeLinear" => {
            let (bytes, scale, zero) = to_bytes(a.f());
            return vec![Tensor::new(&a.shape, U(bytes)), Tensor::new(&[], F(vec![scale])), Tensor::new(&[], U(vec![zero]))];
        }
        "DynamicQuantizeMatMul" => {
            let (bytes, scale, zero) = to_bytes(a.f());
            multiply_bytes(&a.shape, &bytes, scale, zero, b(), get(2), get(3), get(4), &s.sums)
        }
        "MatMulIntegerToFloat" => {
            let zero = get(4).map_or(0, |z| z.u()[0]);
            multiply_bytes(&a.shape, a.u(), get(2).expect("a scale").f()[0], zero, b(), get(3), get(5), get(6), &s.sums)
        }
        other => panic!("I don't know the step {other}"),
    };
    vec![one]
}

/// Two grids, number by number. The smaller one repeats where its size is 1.
fn math(a: &Tensor, b: &Tensor, f: impl Fn(f32, f32) -> f32, i: impl Fn(i64, i64) -> i64) -> Tensor {
    let shape = common(&a.shape, &b.shape);
    let data = match (&a.data, &b.data) {
        (F(x), F(y)) => F(pairs(x, &a.shape, y, &b.shape, &shape, f)),
        (I(x), I(y)) => I(pairs(x, &a.shape, y, &b.shape, &shape, i)),
        _ => panic!("different kinds of numbers"),
    };
    Tensor::new(&shape, data)
}

fn common(a: &[usize], b: &[usize]) -> Vec<usize> {
    let n = a.len().max(b.len());
    let at = |s: &[usize], k: usize| (k + s.len()).checked_sub(n).map_or(1, |k| s[k]);
    (0..n).map(|k| if at(a, k) == 1 { at(b, k) } else { at(a, k) }).collect()
}

fn pairs<A: Copy, B: Copy, C>(a: &[A], sa: &[usize], b: &[B], sb: &[usize], shape: &[usize], f: impl Fn(A, B) -> C) -> Vec<C> {
    let n: usize = shape.iter().product();
    if a.len() == n && b.len() == n {
        return a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect();
    }
    if a.len() == n && !b.is_empty() && shape.ends_with(sb) {
        let mut out = Vec::with_capacity(n);
        a.chunks_exact(b.len()).for_each(|c| out.extend(c.iter().zip(b).map(|(x, y)| f(*x, *y))));
        return out;
    }
    let (wa, wb) = (repeat(sa, shape), repeat(sb, shape));
    wa.into_iter().zip(wb).map(|(x, y)| f(a[x], b[y])).collect()
}

/// For each place of the large grid, the place in the small one.
fn repeat(small: &[usize], shape: &[usize]) -> Vec<usize> {
    let mut out = vec![0];
    let mut width = vec![0; shape.len()];
    let mut step = 1;
    for (k, d) in small.iter().enumerate().rev() {
        if *d != 1 {
            width[k + shape.len() - small.len()] = step;
        }
        step *= d;
    }
    for (d, w) in shape.iter().zip(width) {
        out = out.iter().flat_map(|o| (0..*d).map(move |n| o + n * w)).collect();
    }
    out
}

fn choose(ask: &Tensor, yes: &Tensor, no: &Tensor) -> Tensor {
    let shape = common(&common(&ask.shape, &yes.shape), &no.shape);
    let (a, y, n) = (repeat(&ask.shape, &shape), repeat(&yes.shape, &shape), repeat(&no.shape, &shape));
    let one = |((a, y), n): ((usize, usize), usize)| if ask.i()[a] != 0 { yes.f()[y] } else { no.f()[n] };
    Tensor::new(&shape, F(a.into_iter().zip(y).zip(n).map(one).collect()))
}

/// Each number of the first with each number of the second.
fn outer(a: &Tensor, b: &Tensor) -> Tensor {
    Tensor::new(&[a.size(), b.size()], F(a.f().iter().flat_map(|x| b.f().iter().map(move |y| x * y)).collect()))
}

/// Pieces of the size `n` that begin at these places.
fn pieces<A: Copy>(from: &[A], places: impl ExactSizeIterator<Item = usize>, n: usize) -> Vec<A> {
    let mut out = Vec::with_capacity(places.len() * n);
    if n == 1 {
        out.extend(places.map(|p| from[p]));
    } else {
        places.for_each(|p| out.extend_from_slice(&from[p..p + n]));
    }
    out
}

fn part(t: &Tensor, axis: usize, from: usize, to: usize) -> Tensor {
    let (rows, size, n) = around(&t.shape, axis);
    let mut shape = t.shape.clone();
    shape[axis] = to - from;
    Tensor::new(&shape, each!(&t.data, d => pieces(d, (0..rows).map(|r| (r * size + from) * n), (to - from) * n)))
}

fn transpose(t: &Tensor, order: &[usize]) -> Tensor {
    let shape: Vec<usize> = order.iter().map(|o| t.shape[*o]).collect();
    let step = |o: &usize| t.shape[o + 1..].iter().product::<usize>();
    // Directions at the end that stay where they are move in one piece.
    let still = order.iter().enumerate().rev().take_while(|(k, o)| k == *o).count();
    let (outer, piece) = (order.len() - still, shape[order.len() - still..].iter().product::<usize>());
    let mut places = vec![0];
    for o in &order[..outer] {
        places = places.iter().flat_map(|p| (0..t.shape[*o]).map(move |n| p + n * step(o))).collect();
    }
    Tensor::new(&shape, each!(&t.data, d => pieces(d, places.into_iter(), piece)))
}

fn softmax(t: &Tensor) -> Tensor {
    let mut out = t.f().to_vec();
    for row in out.chunks_exact_mut((*t.shape.last().expect("not a single number")).max(1)) {
        let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        row.iter_mut().for_each(|x| *x = (*x - top).exp());
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|x| *x /= sum);
    }
    Tensor::new(&t.shape, F(out))
}

/// Each row gets the middle 0 and the width 1.
fn normal(mut t: Tensor, scale: &[f32], bias: Option<&Tensor>, s: &Step) -> Tensor {
    let tiny = if let Some(Setting::F(f)) = s.settings.get("epsilon") { *f } else { 1e-5 };
    let F(data) = &mut t.data else { panic!("fractions wanted") };
    for row in data.chunks_exact_mut(scale.len()) {
        let n = row.len() as f32;
        let middle = row.iter().sum::<f32>() / n;
        let width = (row.iter().map(|x| (x - middle) * (x - middle)).sum::<f32>() / n + tiny).sqrt();
        row.iter_mut().zip(scale).for_each(|(x, s)| *x = (*x - middle) / width * s);
        if let Some(b) = bias {
            row.iter_mut().zip(b.f()).for_each(|(x, b)| *x += b);
        }
    }
    t
}

/// Good to seven digits (Abramowitz and Stegun, 7.1.26).
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let sum = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    (1.0 - sum * (-x * x).exp()).copysign(x)
}

/// Fractions as numbers from 0 to 255, with one scale for all.
fn to_bytes(x: &[f32]) -> (Vec<u8>, f32, u8) {
    let (low, high) = x.iter().fold((0.0_f32, 0.0_f32), |(l, h), x| (l.min(*x), h.max(*x)));
    let scale = if high > low { (high - low) / 255.0 } else { 1.0 };
    let zero = (-low / scale).round_ties_even().clamp(0.0, 255.0);
    (x.iter().map(|x| ((x / scale).round_ties_even() + zero).clamp(0.0, 255.0) as u8).collect(), scale, zero as u8)
}

#[inline(always)]
fn add_times(to: &mut [f32], x: f32, row: &[f32]) {
    to.iter_mut().zip(row).for_each(|(t, r)| *t += x * r);
}

/// Eight sums at once, so that the processor can do them in one step.
#[inline(always)]
fn sum_of_products(a: &[f32], b: &[f32]) -> f32 {
    let ((a8, a), (b8, b)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut sums = [0.0_f32; 8];
    for (a, b) in a8.iter().zip(b8) {
        (0..8).for_each(|n| sums[n] += a[n] * b[n]);
    }
    sums.iter().sum::<f32>() + a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>()
}

/// Row times column, for the last two directions.
fn multiply(a: &Tensor, b: &Tensor, turned: bool, alpha: f32) -> Tensor {
    let ([.., rows, inner], [batch @ .., b1, b2]) = (&a.shape[..], &b.shape[..]) else { panic!("two directions wanted") };
    let columns = if turned { *b1 } else { *b2 };
    let shape = [&a.shape[..a.shape.len() - 1], &[columns]].concat();
    let mut out = vec![0.0; shape.iter().product()];
    if out.is_empty() || *inner == 0 {
        return Tensor::new(&shape, F(out));
    }
    // One table for all, or one for each batch.
    let size = b.size() / batch.iter().product::<usize>().max(1);
    for (n, (to, from)) in out.chunks_exact_mut(rows * columns).zip(a.f().chunks_exact(rows * inner)).enumerate() {
        let table = &b.f()[(n * size) % b.size()..][..size];
        fast_rows(to, from, table, columns, *inner, turned, alpha);
    }
    Tensor::new(&shape, F(out))
}

#[inline(always)]
fn rows(to: &mut [f32], from: &[f32], table: &[f32], columns: usize, inner: usize, turned: bool, alpha: f32) {
    if turned {
        // The table can be large, so it is read only once.
        for (c, row) in table.chunks_exact(inner).enumerate() {
            for (to, from) in to.chunks_exact_mut(columns).zip(from.chunks_exact(inner)) {
                to[c] = sum_of_products(from, row) * alpha;
            }
        }
        return;
    }
    for (to, from) in to.chunks_exact_mut(columns).zip(from.chunks_exact(inner)) {
        for (x, row) in from.iter().zip(table.chunks_exact(columns)) {
            add_times(to, x * alpha, row);
        }
    }
}

/// One direction, no padding.
fn conv(a: &Tensor, w: &Tensor, bias: &[f32], step: usize) -> Tensor {
    let ([1, channels, length], [outs, _, kernel]) = (&a.shape[..], &w.shape[..]) else { panic!("one sound wanted") };
    let count = if length < kernel { 0 } else { (length - kernel) / step + 1 };
    // What one place needs, in one row. Then it is row times column.
    let sound = a.f();
    let rows: Vec<f32> = (0..count).flat_map(|n| (0..*channels).flat_map(move |c| &sound[c * length + n * step..][..*kernel])).copied().collect();
    let mut out = vec![0.0; count * outs];
    fast_rows(&mut out, &rows, w.f(), *outs, channels * kernel, true, 1.0);
    out.chunks_exact_mut(*outs).for_each(|row| add_times(row, 1.0, bias));
    let out = transpose(&Tensor::new(&[count, *outs], F(out)), &[1, 0]);
    Tensor::new(&[1, *outs, count], out.data)
}

/// Row times column with bytes. Nearly all the time of the ears goes here.
#[allow(clippy::too_many_arguments)]
fn multiply_bytes(shape: &[usize], a: &[u8], scale: f32, zero: u8, table: &Tensor, scales: Option<&Tensor>, zeros: Option<&Tensor>, bias: Option<&Tensor>, sums: &[i32]) -> Tensor {
    let (inner, columns) = (table.shape[0], table.shape[1]);
    // One number for each column, also where the file has one for all.
    let spread = |t: &[f32]| t.iter().cycle().take(columns).copied().collect::<Vec<f32>>();
    let scales = spread(&scales.expect("a scale").f().iter().map(|s| s * scale).collect::<Vec<_>>());
    let bias = spread(bias.map_or(&[0.0], |b| b.f()));
    let zeros: Vec<i32> = zeros.map_or(&[0][..], |z| z.u()).iter().cycle().take(columns).map(|z| i32::from(*z)).collect();
    let zero = i32::from(zero);
    let mut out = vec![0.0; a.len() / inner * columns];
    let row = |to: &mut [f32], from: &[u8]| {
        let mut all = vec![0; columns];
        fast_bytes(&mut all, from, table.u());
        // (a - zero) * (w - z), summed: only a * w needs the large loop.
        let sum = from.iter().map(|x| i32::from(*x)).sum::<i32>() - inner as i32 * zero;
        let whole = all.iter().zip(sums).zip(&zeros).map(|((all, s), z)| (*all as i32).wrapping_sub(zero.wrapping_mul(*s)).wrapping_sub(z.wrapping_mul(sum)));
        to.iter_mut().zip(whole).zip(&scales).zip(&bias).for_each(|(((to, w), s), b)| *to = w as f32 * s + b);
    };
    let many = a.len() / inner;
    let threads = if many < 8 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) };
    let share = many.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (to, from) in out.chunks_mut(share * columns).zip(a.chunks(share * inner)) {
            let mut work = move || to.chunks_exact_mut(columns).zip(from.chunks_exact(inner)).for_each(|(to, from)| row(to, from));
            if threads == 1 { work() } else { drop(s.spawn(work)) }
        }
    });
    Tensor::new(&[&shape[..shape.len() - 1], &[columns]].concat(), F(out))
}

/// For each column: the sum of `from` times this column of the table.
fn fast_bytes(to: &mut [u32], from: &[u8], table: &[u8]) {
    // In parts, so that the sums stay in the fastest memory.
    const PART: usize = 2048;
    let columns = to.len();
    for (n, to) in to.chunks_mut(PART).enumerate() {
        let mut rows = from.as_chunks::<4>().0.iter().zip(table.chunks_exact(columns * 4));
        let rest = from.len() / 4 * 4;
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            for (x, four) in rows.by_ref() {
                let part = |r: usize| &four[r * columns + n * PART..][..to.len()];
                let parts = [part(0), part(1), part(2), part(3)];
                // SAFETY: this processor has AVX2.
                unsafe { four_rows(to, *x, parts) };
            }
        }
        for (x, four) in rows {
            x.iter().zip(four.chunks_exact(columns)).for_each(|(x, row)| one_row(to, *x, &row[n * PART..]));
        }
        from[rest..].iter().zip(table[rest * columns..].chunks_exact(columns)).for_each(|(x, row)| one_row(to, *x, &row[n * PART..]));
    }
}

fn one_row(to: &mut [u32], x: u8, row: &[u8]) {
    // 255 * 255 still fits.
    to.iter_mut().zip(row).for_each(|(t, w)| *t = t.wrapping_add(u16::from(x).wrapping_mul(u16::from(*w)).into()));
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn four_rows(to: &mut [u32], x: [u8; 4], rows: [&[u8]; 4]) {
    use std::arch::x86_64::*;
    let pair = |a: u8, b: u8| _mm256_set1_epi32(i32::from(a) | i32::from(b) << 16);
    let (first, second) = (pair(x[0], x[1]), pair(x[2], x[3]));
    let whole = to.len() / 16 * 16;
    for (n, to) in to[..whole].as_chunks_mut::<16>().0.iter_mut().enumerate() {
        // SAFETY: the slices give 16 bytes, or 8 numbers with 4 bytes each.
        unsafe {
            let load = |r: usize| _mm_loadu_si128(rows[r][n * 16..][..16].as_ptr().cast());
            let (a, b, c, d) = (load(0), load(1), load(2), load(3));
            // A pair of bytes that belong to one column, times the pair of numbers, summed.
            let times = |bytes: __m128i, pair: __m256i| _mm256_madd_epi16(_mm256_cvtepu8_epi16(bytes), pair);
            let low = _mm256_add_epi32(times(_mm_unpacklo_epi8(a, b), first), times(_mm_unpacklo_epi8(c, d), second));
            let high = _mm256_add_epi32(times(_mm_unpackhi_epi8(a, b), first), times(_mm_unpackhi_epi8(c, d), second));
            for (to, sum) in to.as_chunks_mut::<8>().0.iter_mut().zip([low, high]) {
                let to: *mut __m256i = to.as_mut_ptr().cast();
                _mm256_storeu_si256(to, _mm256_add_epi32(_mm256_loadu_si256(to), sum));
            }
        }
    }
    x.iter().zip(rows).for_each(|(x, row)| one_row(&mut to[whole..], *x, &row[whole..]));
}

/// The same code, but the compiler may use the wide steps of newer processors.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn wide_rows(to: &mut [f32], from: &[f32], table: &[f32], columns: usize, inner: usize, turned: bool, alpha: f32) {
    rows(to, from, table, columns, inner, turned, alpha);
}

fn fast_rows(to: &mut [f32], from: &[f32], table: &[f32], columns: usize, inner: usize, turned: bool, alpha: f32) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        // SAFETY: this processor has them.
        return unsafe { wide_rows(to, from, table, columns, inner, turned, alpha) };
    }
    rows(to, from, table, columns, inner, turned, alpha);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_sums_are_the_slow_sums() {
        for (inner, columns) in [(1, 1), (4, 16), (7, 37), (13, 2048 + 21)] {
            let from: Vec<u8> = (0..inner).map(|n| (255 - n * 19 % 256) as u8).collect();
            let table: Vec<u8> = (0..inner * columns).map(|n| (n * 31 % 257) as u8).collect();
            let mut to = vec![5; columns];
            fast_bytes(&mut to, &from, &table);
            let slow = |c: usize| 5 + (0..inner).map(|r| u32::from(from[r]) * u32::from(table[r * columns + c])).sum::<u32>();
            assert_eq!(to, (0..columns).map(slow).collect::<Vec<_>>());
        }
    }

    #[test]
    #[cfg(windows)] // only there the build server has the model
    fn a_damaged_file_is_an_error() {
        assert!(Model::read(b"").is_err() && Model::read(b"broken").is_err());
        let mut file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ears/frontend.model.ort")).unwrap();
        assert!(Model::read(&file).is_ok());
        file.truncate(9000);
        assert!(Model::read(&file).is_err());
    }
}
