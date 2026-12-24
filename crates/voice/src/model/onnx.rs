//! Reads a speech model in the ONNX format. The file is a "protocol buffer": each entry has a
//! number and its bytes, and an entry can hold entries again. The numbers come from the public
//! description "onnx.proto".
use super::{Data, Setting, Tensor};

pub struct Node {
    pub kind: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub settings: Vec<(String, Setting)>,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub fixed: Vec<(String, Tensor)>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

enum Entry<'a> {
    Number(i64),
    Bytes(&'a [u8]),
}

impl<'a> Entry<'a> {
    fn bytes(self) -> &'a [u8] {
        if let Entry::Bytes(b) = self { b } else { &[] }
    }

    fn text(self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }

    fn number(self) -> i64 {
        if let Entry::Number(n) = self { n } else { 0 }
    }

    /// One number, or many in one piece.
    fn numbers(self) -> Vec<i64> {
        let mut rest = match self {
            Entry::Number(n) => return vec![n],
            Entry::Bytes(b) => b,
        };
        std::iter::from_fn(|| number(&mut rest)).collect()
    }

    fn float(self) -> f32 {
        self.bytes().first_chunk().map_or(0.0, |b| f32::from_le_bytes(*b))
    }
}

/// Seven bits in each byte. The top bit says that more follow.
fn number(rest: &mut &[u8]) -> Option<i64> {
    let mut n = 0_u64;
    for shift in (0..64).step_by(7) {
        let (first, more) = rest.split_first()?;
        *rest = more;
        n |= u64::from(first & 127) << shift;
        if *first < 128 {
            return Some(n as i64);
        }
    }
    None
}

fn entries(mut rest: &[u8]) -> Result<Vec<(i64, Entry<'_>)>, String> {
    let mut out = vec![];
    while !rest.is_empty() {
        let mut one = || {
            let key = number(&mut rest)?;
            let size = match key & 7 {
                0 => return Some((key >> 3, Entry::Number(number(&mut rest)?))),
                1 => 8,
                2 => usize::try_from(number(&mut rest)?).ok()?,
                5 => 4,
                _ => return None,
            };
            let (bytes, more) = rest.split_at_checked(size)?;
            rest = more;
            Some((key >> 3, Entry::Bytes(bytes)))
        };
        out.push(one().ok_or("it ends too early")?);
    }
    Ok(out)
}

fn tensor(bytes: &[u8]) -> Result<(String, Tensor), String> {
    let (mut name, mut shape, mut kind, mut raw) = (String::new(), vec![], 0, &[][..]);
    for (n, e) in entries(bytes)? {
        match n {
            1 => shape.extend(e.numbers().into_iter().map(|d| d as usize)),
            2 => kind = e.number(),
            8 => name = e.text(),
            9 => raw = e.bytes(),
            _ => (),
        }
    }
    let data = match kind {
        1 => Data::F(raw.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect()),
        3 => Data::S(raw.iter().map(|b| *b as i8).collect()),
        6 => Data::I(raw.as_chunks().0.iter().map(|b| i32::from_le_bytes(*b).into()).collect()),
        7 => Data::I(raw.as_chunks().0.iter().map(|b| i64::from_le_bytes(*b)).collect()),
        9 => Data::I(raw.iter().map(|b| (*b).into()).collect()),
        other => return Err(format!("numbers of the kind {other}")),
    };
    let t = Tensor { shape, data };
    let size = t.shape.iter().try_fold(1_usize, |n, d| n.checked_mul(*d));
    if size == Some(t.size()) { Ok((name, t)) } else { Err("a grid with the wrong size".into()) }
}

fn node(bytes: &[u8]) -> Result<Node, String> {
    let mut node = Node { kind: String::new(), inputs: vec![], outputs: vec![], settings: vec![] };
    for (n, e) in entries(bytes)? {
        match n {
            1 => node.inputs.push(e.text()),
            2 => node.outputs.push(e.text()),
            4 => node.kind = e.text(),
            5 => {
                let (mut name, mut value, mut list) = (String::new(), None, vec![]);
                for (n, e) in entries(e.bytes())? {
                    match n {
                        1 => name = e.text(),
                        2 => value = Some(Setting::F(e.float())),
                        3 => value = Some(Setting::I(e.number())),
                        5 => value = Some(Setting::Grid(tensor(e.bytes())?.1)),
                        8 => list.extend(e.numbers()),
                        _ => (), // texts: they say only what we expect
                    }
                }
                node.settings.push((name, value.unwrap_or(Setting::List(list))));
            }
            _ => (),
        }
    }
    Ok(node)
}

pub fn read(file: &[u8]) -> Result<Graph, String> {
    let graph = entries(file)?.into_iter().find(|(n, _)| *n == 7).ok_or("there is no graph")?.1;
    let mut out = Graph::default();
    let name = |e: Entry| entries(e.bytes()).map(|l| l.into_iter().find(|(n, _)| *n == 1).map_or(String::new(), |(_, e)| e.text()));
    for (n, e) in entries(graph.bytes())? {
        match n {
            1 => out.nodes.push(node(e.bytes())?),
            5 => out.fixed.push(tensor(e.bytes())?),
            11 => out.inputs.push(name(e)?),
            12 => out.outputs.push(name(e)?),
            _ => (),
        }
    }
    Ok(out)
}
