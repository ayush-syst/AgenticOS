//! Reads a model file in the "GGUF" format of llama.cpp: a list of facts, a list of tables, and
//! then the tables themselves. It reads only forwards, so the file can also be a whole disk.
use std::collections::HashMap;
use std::io::{self, Read};

#[derive(Debug, Clone, PartialEq)]
pub enum Fact {
    Whole(u64),
    Fraction(f64),
    Text(String),
    List(Vec<Fact>),
}

pub struct Entry {
    pub name: String,
    /// The first one is the number of columns.
    pub shape: Vec<usize>,
    pub kind: u32,
    /// Where it starts, counted from the end of the lists.
    pub at: u64,
}

pub struct Lists {
    pub facts: HashMap<String, Fact>,
    /// In the order in which they lie in the file.
    pub tables: Vec<Entry>,
}

/// Counts what was read, so that we know the place.
pub struct Counted<R> {
    pub from: R,
    pub count: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(to)?;
        self.count += n as u64;
        Ok(n)
    }
}

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// Nothing in a good file is larger, and a broken one must not use up the memory.
const MOST: u64 = 1 << 24;

fn number<const N: usize>(from: &mut impl Read) -> io::Result<u64> {
    let mut b = [0; 8];
    from.read_exact(&mut b[..N])?;
    Ok(u64::from_le_bytes(b))
}

fn count(from: &mut impl Read) -> io::Result<usize> {
    let n = number::<8>(from)?;
    if n > MOST { Err(wrong("a list is too long")) } else { Ok(n as usize) }
}

fn text(from: &mut impl Read) -> io::Result<String> {
    let mut b = vec![0; count(from)?];
    from.read_exact(&mut b)?;
    String::from_utf8(b).map_err(|_| wrong("a text is no text"))
}

fn fact(from: &mut impl Read, kind: u64, deep: bool) -> io::Result<Fact> {
    Ok(match kind {
        0 | 1 | 7 => Fact::Whole(number::<1>(from)?),
        2 | 3 => Fact::Whole(number::<2>(from)?),
        4 | 5 => Fact::Whole(number::<4>(from)?),
        6 => Fact::Fraction(f32::from_bits(number::<4>(from)? as u32).into()),
        10 | 11 => Fact::Whole(number::<8>(from)?),
        12 => Fact::Fraction(f64::from_bits(number::<8>(from)?)),
        8 => Fact::Text(text(from)?),
        9 if !deep => {
            let kind = number::<4>(from)?;
            Fact::List((0..count(from)?).map(|_| fact(from, kind, true)).collect::<io::Result<_>>()?)
        }
        _ => return Err(wrong("a fact of an unknown kind")),
    })
}

/// Reads both lists, and goes on to the place where the tables begin.
pub fn lists(from: &mut Counted<impl Read>) -> io::Result<Lists> {
    let mut mark = [0; 4];
    from.read_exact(&mut mark)?;
    if &mark != b"GGUF" || number::<4>(from)? != 3 {
        return Err(wrong("this is no model file"));
    }
    let (tables, facts) = (count(from)?, count(from)?);
    let facts = (0..facts)
        .map(|_| {
            let name = text(from)?;
            let kind = number::<4>(from)?;
            Ok((name, fact(from, kind, false)?))
        })
        .collect::<io::Result<_>>()?;
    let mut tables = (0..tables)
        .map(|_| {
            let name = text(from)?;
            let directions = number::<4>(from)?;
            if directions > 4 {
                return Err(wrong("a table with too many directions"));
            }
            let shape = (0..directions).map(|_| count(from)).collect::<io::Result<_>>()?;
            Ok(Entry { name, shape, kind: number::<4>(from)? as u32, at: number::<8>(from)? })
        })
        .collect::<io::Result<Vec<_>>>()?;
    tables.sort_by_key(|t| t.at);
    let start = from.count.next_multiple_of(32);
    skip(from, start)?;
    Ok(Lists { facts, tables })
}

/// Reads on to this place.
pub fn skip(from: &mut Counted<impl Read>, to: u64) -> io::Result<()> {
    let left = to.checked_sub(from.count).ok_or_else(|| wrong("two tables in one place"))?;
    if io::copy(&mut from.take(left), &mut io::sink())? == left { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

impl Lists {
    pub fn whole(&self, name: &str) -> Result<usize, String> {
        match self.facts.get(name) {
            Some(Fact::Whole(n)) => Ok(*n as usize),
            _ => Err(format!("{name} is missing")),
        }
    }

    pub fn fraction(&self, name: &str) -> Result<f32, String> {
        match self.facts.get(name) {
            Some(Fact::Fraction(n)) => Ok(*n as f32),
            _ => Err(format!("{name} is missing")),
        }
    }

    pub fn list(&self, name: &str) -> Result<&[Fact], String> {
        match self.facts.get(name) {
            Some(Fact::List(l)) => Ok(l),
            _ => Err(format!("{name} is missing")),
        }
    }

    pub fn texts(&self, name: &str) -> Result<Vec<&str>, String> {
        self.list(name)?.iter().map(|f| if let Fact::Text(t) = f { Ok(&**t) } else { Err(format!("{name} is no list of texts")) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_file_is_read_and_a_broken_one_is_an_error() {
        let text = |t: &str| [&(t.len() as u64).to_le_bytes()[..], t.as_bytes()].concat();
        let four = |n: u32| n.to_le_bytes().to_vec();
        let eight = |n: u64| n.to_le_bytes().to_vec();
        let file = [
            b"GGUF".to_vec(), four(3), eight(1), eight(3), //
            text("a.count"), four(4), four(7), //
            text("a.size"), four(6), four(1.5f32.to_bits()), //
            text("a.words"), four(9), four(8), eight(2), text("tea"), text("rain"), //
            text("t"), four(2), eight(2), eight(3), four(0), eight(32),
        ].concat();
        let read = |file: &[u8]| lists(&mut Counted { from: file, count: 0 }).map_err(|e| e.to_string());
        let whole = [&file[..], &[0; 40]].concat();
        let l = read(&whole).unwrap();
        assert_eq!((l.whole("a.count"), l.fraction("a.size"), l.texts("a.words")), (Ok(7), Ok(1.5), Ok(vec!["tea", "rain"])));
        assert_eq!((&*l.tables[0].name, &l.tables[0].shape[..], l.tables[0].at), ("t", &[2, 3][..], 32));
        assert!(l.whole("a.size").is_err() && l.texts("other").is_err());
        for end in 0..file.len() {
            assert!(read(&file[..end]).is_err(), "cut at {end}");
        }
        let mut huge = whole.clone();
        huge[16..24].fill(0xFF);
        assert!(read(&huge).is_err());
    }
}
