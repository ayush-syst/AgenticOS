//! Understands the language in which the firmware describes the computer ("AML"), as far as a battery
//! needs it. The code comes from the maker of the computer, and is perhaps wrong. So it gets only so many
//! steps, and nothing that it does leaves this program: it has no port and no device.
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

type Word = [u8; 4];
type Path = Vec<Word>;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Nothing,
    Number(u64),
    Text(Vec<u8>),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    To(Place),
}
use Value::{Bytes, List, Number, Text};

/// Where a value is.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// What goes there is lost.
    Nowhere,
    /// The number of the call, and which one.
    Local(usize, usize),
    Given(usize, usize),
    Name(Path),
    Part(Box<Place>, usize),
    Here(Box<Value>),
}

#[derive(Clone)]
enum Thing {
    Value(Value),
    /// The code, and how many values it takes.
    Method(Reader, usize),
    /// Some bits of another value: where they begin, and how many.
    Bits(Place, usize, usize),
    Other(Path),
    Device,
    /// It is in a device or in the memory. We can't look there.
    Outside,
}

/// Why it does not go on.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Wrong,
    Outside,
    TooLong,
    Return(Value),
    Break,
    Continue,
}
use Stop::Wrong;

type Answer<T = Value> = Result<T, Stop>;

#[derive(Clone)]
struct Reader {
    all: Rc<[u8]>,
    at: usize,
    end: usize,
}

impl Reader {
    fn look(&self) -> Option<u8> {
        if self.at < self.end { self.all.get(self.at).copied() } else { None }
    }

    fn next(&mut self) -> Answer<u8> {
        let b = self.look().ok_or(Wrong)?;
        self.at += 1;
        Ok(b)
    }

    fn number(&mut self, bytes: usize) -> Answer<u64> {
        (0..bytes).try_fold(0, |n, i| Ok(n | u64::from(self.next()?) << (8 * i)))
    }

    fn length(&mut self) -> Answer<usize> {
        let first = usize::from(self.next()?);
        match first >> 6 {
            0 => Ok(first),
            more => (0..more).try_fold(first & 15, |n, i| Ok(n | usize::from(self.next()?) << (4 + 8 * i))),
        }
    }

    /// A part that says its own length. We go on behind it.
    fn part(&mut self) -> Answer<Reader> {
        let from = self.at;
        let end = from + self.length()?;
        if end < self.at || end > self.end {
            return Err(Wrong);
        }
        let part = Reader { all: self.all.clone(), at: self.at, end };
        self.at = end;
        Ok(part)
    }

    fn word(&mut self) -> Answer<Word> {
        let word = [self.next()?, self.next()?, self.next()?, self.next()?];
        let good = |b: &u8| matches!(b, b'A'..=b'Z' | b'_' | b'0'..=b'9');
        if is_first(word[0]) && word.iter().all(good) { Ok(word) } else { Err(Wrong) }
    }

    fn name(&mut self) -> Answer<Name> {
        let mut n = Name { root: false, up: 0, words: vec![] };
        while let Some(b @ (b'\\' | b'^')) = self.look() {
            self.at += 1;
            if b == b'\\' { n.root = true } else { n.up += 1 }
        }
        let count = match self.look().ok_or(Wrong)? {
            0 => {
                self.at += 1;
                0
            }
            0x2E => {
                self.at += 1;
                2
            }
            0x2F => {
                self.at += 1;
                self.next()?
            }
            _ => 1,
        };
        n.words = (0..count).map(|_| self.word()).collect::<Result<_, _>>()?;
        Ok(n)
    }
}

fn is_first(b: u8) -> bool {
    matches!(b, b'A'..=b'Z' | b'_')
}

struct Name {
    root: bool,
    up: usize,
    words: Path,
}

impl Name {
    /// The whole path, if one stands at `scope`.
    fn from(&self, scope: &[Word]) -> Answer<Path> {
        let start = if self.root { &[] } else { &scope[..scope.len().checked_sub(self.up).ok_or(Wrong)?] };
        Ok([start, &self.words].concat())
    }
}

#[derive(Default)]
struct Call {
    locals: [Value; 8],
    given: [Value; 7],
    /// These names go away at the end.
    made: Vec<Path>,
}

/// The largest text or list.
const MOST: usize = 1 << 20;
/// So many things may be inside each other, and so many calls.
const DEEP: usize = 60;
const CALLS: usize = 30;
const STEPS: u32 = 200_000;

/// All that the firmware has a name for.
pub struct Names {
    all: BTreeMap<Path, Thing>,
    calls: Vec<Call>,
    /// The largest number.
    ones: u64,
    steps: u32,
    deep: usize,
    /// What we can't see counts as 0.
    blind: bool,
}

fn path(name: &str) -> Path {
    name.as_bytes().as_chunks::<4>().0.to_vec()
}

fn text(n: u64, ten: bool) -> Vec<u8> {
    if ten { crate::format!("{n}") } else { crate::format!("{n:X}") }.into_bytes()
}

impl Names {
    /// Reads all lists. The first one is the main one.
    pub fn new<'a>(lists: impl Iterator<Item = &'a [u8]>) -> Names {
        let mut n = Names { all: BTreeMap::new(), calls: vec![Call::default()], ones: u64::MAX, steps: 0, deep: 0, blind: false };
        for name in ["_GPE", "_PR_", "_SB_", "_SI_", "_TZ_"] {
            n.all.insert(path(name), Thing::Device);
        }
        n.all.insert(path("_OS_"), Thing::Value(Text(b"Microsoft Windows NT".to_vec())));
        n.all.insert(path("_REV"), Thing::Value(Number(2)));
        n.all.insert(path("_GL_"), Thing::Value(Value::Nothing));
        for (at, list) in lists.enumerate().filter(|(_, l)| l.len() > 36) {
            if at == 0 && list[8] < 2 {
                n.ones = u32::MAX.into();
            }
            n.steps = 50 * STEPS;
            // What came before a mistake stays.
            let _ = n.run(&mut Reader { all: list[36..].into(), at: 0, end: list.len() - 36 }, &[]);
        }
        n
    }

    /// Every device of this kind.
    pub fn devices(&mut self, kind: &str, number: u64) -> Vec<Path> {
        let all: Vec<Path> = self.all.keys().filter(|p| p.last() == Some(b"_HID")).map(|p| p[..p.len() - 1].to_vec()).collect();
        all.into_iter().filter(|d| self.ask(d, b"_HID").is_ok_and(|v| v == Number(number) || v == Text(kind.into()))).collect()
    }

    /// Asks a device for something.
    pub fn ask(&mut self, device: &[Word], what: &Word) -> Answer {
        self.steps = STEPS;
        self.deep = 0;
        self.calls.truncate(1);
        let path = [device, &[*what]].concat();
        match self.all.get(&path) {
            Some(Thing::Method(..)) => self.call(&path, vec![]),
            Some(_) => self.read(&Place::Name(path)),
            None => Err(Wrong),
        }
    }

    /// The numbers in a list, or a single one.
    pub fn numbers(&mut self, device: &[Word], what: &Word) -> Option<Vec<u64>> {
        match self.ask(device, what).ok()? {
            // Not all are numbers. A battery also has a name.
            List(all) => Some(all.into_iter().map(|v| self.number(v).unwrap_or(u64::MAX)).collect()),
            one => Some(vec![self.number(one).ok()?]),
        }
    }

    fn call(&mut self, path: &[Word], given: Vec<Value>) -> Answer {
        let Some(Thing::Method(mut code, _)) = self.all.get(path).cloned() else { return Err(Wrong) };
        if self.calls.len() >= CALLS {
            return Err(Stop::TooLong);
        }
        let mut call = Call::default();
        for (to, from) in call.given.iter_mut().zip(given) {
            *to = from;
        }
        self.calls.push(call);
        let done = self.run(&mut code, path);
        for name in self.calls.pop().map(|c| c.made).unwrap_or_default() {
            self.all.remove(&name);
        }
        match done {
            Ok(()) => Ok(Number(0)),
            Err(Stop::Return(v)) => Ok(v),
            Err(Stop::Break | Stop::Continue) => Err(Wrong),
            Err(e) => Err(e),
        }
    }

    fn run(&mut self, r: &mut Reader, scope: &[Word]) -> Answer<()> {
        while let Some(first) = r.look() {
            let second = r.all.get(r.at + 1).copied().unwrap_or(0);
            if let Err(e) = self.term(r, scope) {
                // While we only read the lists, a mistake in one part does not end all: its length says
                // where to go on.
                let known = matches!((first, second), (0x10 | 0x14 | 0xA0..=0xA2, _) | (0x5B, 0x81..=0x87));
                if self.calls.len() > 1 || e == Stop::TooLong || !known {
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn make(&mut self, r: &mut Reader, scope: &[Word], thing: Thing) -> Answer<Path> {
        let path = r.name()?.from(scope)?;
        self.set(path.clone(), thing);
        Ok(path)
    }

    fn set(&mut self, path: Path, thing: Thing) {
        if self.calls.len() > 1
            && let Some(call) = self.calls.last_mut()
            && !self.all.contains_key(&path)
        {
            call.made.push(path.clone());
        }
        self.all.insert(path, thing);
    }

    /// The thing with this name. A short name is also looked for further outside.
    fn find(&self, name: &Name, scope: &[Word]) -> Answer<Option<Path>> {
        let mut path = name.from(scope)?;
        let short = !name.root && name.up == 0 && name.words.len() == 1;
        loop {
            if self.all.contains_key(&path) {
                break;
            }
            if !short || path.len() < 2 {
                return Ok(None);
            }
            path.remove(path.len() - 2);
        }
        for _ in 0..8 {
            match self.all.get(&path) {
                Some(Thing::Other(to)) => path = to.clone(),
                Some(_) => return Ok(Some(path)),
                None => return Ok(None),
            }
        }
        Err(Wrong)
    }

    fn read(&mut self, place: &Place) -> Answer {
        Ok(match place {
            Place::Nowhere => Value::Nothing,
            Place::Here(v) => (**v).clone(),
            Place::Local(call, n) => self.calls.get(*call).ok_or(Wrong)?.locals[*n].clone(),
            Place::Given(call, n) => self.calls.get(*call).ok_or(Wrong)?.given[*n].clone(),
            Place::Part(whole, n) => match self.later(|s| s.read(whole))? {
                Text(all) | Bytes(all) => Number((*all.get(*n).ok_or(Wrong)?).into()),
                List(all) => all.get(*n).ok_or(Wrong)?.clone(),
                _ => return Err(Wrong),
            },
            Place::Name(path) => match self.all.get(path).ok_or(Wrong)?.clone() {
                Thing::Value(v) => v,
                Thing::Bits(of, from, count) => {
                    let (Text(all) | Bytes(all)) = self.later(|s| s.read(&of))? else { return Err(Wrong) };
                    let mut out = vec![0; count.div_ceil(8)];
                    for n in 0..count {
                        out[n / 8] |= (all.get((from + n) / 8).ok_or(Wrong)? >> ((from + n) % 8) & 1) << (n % 8);
                    }
                    if count <= 64 { Number(little(&out)) } else { Bytes(out) }
                }
                Thing::Outside if self.blind => Number(0),
                Thing::Outside => return Err(Stop::Outside),
                Thing::Method(..) => self.call(path, vec![])?,
                Thing::Device | Thing::Other(_) => Value::To(place.clone()),
            },
        })
    }

    /// `whole`: the old value does not say which kind the new one has.
    fn write(&mut self, place: &Place, v: Value, whole: bool) -> Answer<()> {
        match place {
            Place::Nowhere | Place::Here(_) => {}
            Place::Local(call, n) => self.calls.get_mut(*call).ok_or(Wrong)?.locals[*n] = v,
            Place::Given(call, n) => match self.calls.get(*call).ok_or(Wrong)?.given[*n].clone() {
                Value::To(there) if there != *place => self.later(|s| s.write(&there, v, whole))?,
                _ => self.calls[*call].given[*n] = v,
            },
            Place::Part(of, n) => {
                let mut all = self.read(of)?;
                match &mut all {
                    Text(all) | Bytes(all) => *all.get_mut(*n).ok_or(Wrong)? = self.number(v)? as u8,
                    List(all) => *all.get_mut(*n).ok_or(Wrong)? = v,
                    _ => return Err(Wrong),
                }
                self.later(|s| s.write(of, all, true))?;
            }
            Place::Name(path) => {
                let new = match self.all.get(path).ok_or(Wrong)?.clone() {
                    Thing::Outside => return Err(Stop::Outside),
                    Thing::Bits(of, from, count) => {
                        let mut all = self.read(&of)?;
                        let new = self.bytes(v)?;
                        let (Text(old) | Bytes(old)) = &mut all else { return Err(Wrong) };
                        for n in 0..count {
                            let bit = new.get(n / 8).unwrap_or(&0) >> (n % 8) & 1;
                            let to = old.get_mut((from + n) / 8).ok_or(Wrong)?;
                            *to = *to & !(1 << ((from + n) % 8)) | bit << ((from + n) % 8);
                        }
                        return self.later(|s| s.write(&of, all, true));
                    }
                    _ if whole => v,
                    Thing::Value(Number(_)) => Number(self.number(v)?),
                    Thing::Value(Text(_)) => Text(self.text(v)?),
                    Thing::Value(Bytes(old)) => {
                        let mut new = self.bytes(v)?;
                        new.resize(old.len().max(1), 0);
                        Bytes(new)
                    }
                    Thing::Value(_) => v,
                    _ => return Err(Wrong),
                };
                self.all.insert(path.clone(), Thing::Value(new));
            }
        }
        Ok(())
    }

    /// One step further inside.
    fn later<T>(&mut self, what: impl FnOnce(&mut Names) -> Answer<T>) -> Answer<T> {
        self.steps = self.steps.checked_sub(1).ok_or(Stop::TooLong)?;
        if self.deep >= DEEP {
            return Err(Stop::TooLong);
        }
        self.deep += 1;
        let done = what(self);
        self.deep -= 1;
        done
    }

    fn number(&mut self, v: Value) -> Answer<u64> {
        Ok(match v {
            Number(n) => n,
            Bytes(all) => little(&all[..all.len().min(8)]) & self.ones,
            Text(all) => {
                let all = all.strip_prefix(b"0x").unwrap_or(&all);
                all.iter().map_while(|b| char::from(*b).to_digit(16)).take(16).fold(0, |n, d| n << 4 | u64::from(d)) & self.ones
            }
            Value::To(place) => self.later(|s| {
                let v = s.read(&place)?;
                s.number(v)
            })?,
            _ => return Err(Wrong),
        })
    }

    fn bytes(&mut self, v: Value) -> Answer<Vec<u8>> {
        Ok(match v {
            Bytes(all) | Text(all) => all,
            v => self.number(v)?.to_le_bytes()[..if self.ones > u32::MAX.into() { 8 } else { 4 }].to_vec(),
        })
    }

    fn text(&mut self, v: Value) -> Answer<Vec<u8>> {
        Ok(match v {
            Text(all) => all,
            Bytes(all) => all.iter().map(|b| text((*b).into(), false)).collect::<Vec<_>>().join(&b' '),
            v => text(self.number(v)?, false),
        })
    }

    fn term_number(&mut self, r: &mut Reader, scope: &[Word]) -> Answer<u64> {
        let v = self.term(r, scope)?;
        self.number(v)
    }

    /// Where the next value goes, or a thing with a name.
    fn place(&mut self, r: &mut Reader, scope: &[Word]) -> Answer<Place> {
        let call = self.calls.len() - 1;
        let first = r.look().ok_or(Wrong)?;
        match first {
            0 => r.at += 1,
            0x60..=0x6E => {
                r.at += 1;
                let n = usize::from(first - 0x60);
                return Ok(if n < 8 { Place::Local(call, n) } else { Place::Given(call, n - 8) });
            }
            0x5B if r.all.get(r.at + 1) == Some(&0x31) => r.at += 2,
            b if is_first(b) || matches!(b, b'\\' | b'^' | 0x2E | 0x2F) => {
                let mut back = r.clone();
                let name = r.name()?;
                let path = self.find(&name, scope)?.ok_or(Wrong)?;
                if !matches!(self.all.get(&path), Some(Thing::Method(..))) {
                    return Ok(Place::Name(path));
                }
                let v = self.term(&mut back, scope)?;
                r.at = back.at;
                return Ok(if let Value::To(p) = v { p } else { Place::Here(v.into()) });
            }
            _ => {
                return match self.term(r, scope)? {
                    Value::To(p) => Ok(p),
                    v => Ok(Place::Here(v.into())),
                };
            }
        }
        Ok(Place::Nowhere)
    }

    /// Also puts the result where the code wants it.
    fn put(&mut self, r: &mut Reader, scope: &[Word], v: Value) -> Answer {
        let to = self.place(r, scope)?;
        self.write(&to, v.clone(), false)?;
        Ok(v)
    }

    fn term(&mut self, r: &mut Reader, scope: &[Word]) -> Answer {
        self.later(|s| s.one(r, scope))
    }

    fn list(&mut self, r: &mut Reader, scope: &[Word], count: u64) -> Answer {
        if count > MOST as u64 / 256 {
            return Err(Wrong);
        }
        let mut all = vec![];
        while r.look().is_some() && all.len() < count as usize {
            let named = r.look().is_some_and(|b| is_first(b) || matches!(b, b'\\' | b'^' | 0x2E | 0x2F));
            all.push(if named {
                let name = r.name()?;
                // Perhaps it comes later in the list.
                Value::To(Place::Name(self.find(&name, scope)?.map_or_else(|| name.from(scope), Ok)?))
            } else {
                self.term(r, scope)?
            });
        }
        all.resize(count as usize, Value::Nothing);
        Ok(List(all))
    }

    /// Things in a device or in the memory get their names, but nobody can look there.
    fn fields(&mut self, r: &mut Reader, scope: &[Word]) -> Answer<()> {
        while let Some(first) = r.look() {
            match first {
                0 => {
                    r.next()?;
                    r.length()?;
                }
                1 => drop(r.number(3)?),
                3 => drop(r.number(4)?),
                2 => {
                    r.next()?;
                    if r.look() == Some(0x11) {
                        r.next()?;
                        r.part()?;
                    } else {
                        r.name()?;
                    }
                }
                _ => {
                    self.make(r, scope, Thing::Outside)?;
                    r.length()?;
                }
            }
        }
        Ok(())
    }

    fn truth(&self, yes: bool) -> Value {
        Number(if yes { self.ones } else { 0 })
    }

    fn one(&mut self, r: &mut Reader, scope: &[Word]) -> Answer {
        let first = r.look().ok_or(Wrong)?;
        if is_first(first) || matches!(first, b'\\' | b'^' | 0x2E | 0x2F) {
            return self.by_name(r, scope);
        }
        r.next()?;
        Ok(match first {
            0 | 1 => Number(first.into()),
            0xFF => Number(self.ones),
            0x0A => Number(r.number(1)?),
            0x0B => Number(r.number(2)?),
            0x0C => Number(r.number(4)?),
            0x0E => Number(r.number(8)? & self.ones),
            0x0D => {
                let mut all = vec![];
                while let b @ 1.. = r.next()? {
                    all.push(b);
                }
                Text(all)
            }
            0x06 => {
                let from = r.name()?;
                let from = self.find(&from, scope)?.ok_or(Wrong)?;
                let to = r.name()?.from(scope)?;
                if to != from {
                    self.set(to, Thing::Other(from));
                }
                Value::Nothing
            }
            0x08 => {
                let path = r.name()?.from(scope)?;
                let v = self.term(r, scope)?;
                self.set(path, Thing::Value(v));
                Value::Nothing
            }
            0x10 => {
                let mut part = r.part()?;
                let name = part.name()?;
                let path = self.find(&name, scope)?.map_or_else(|| name.from(scope), Ok)?;
                self.later(|s| s.run(&mut part, &path))?;
                Value::Nothing
            }
            0x11 => {
                let mut part = r.part()?;
                let size = self.term_number(&mut part, scope)?;
                let mut all = part.all[part.at..part.end].to_vec();
                if size > MOST as u64 {
                    return Err(Wrong);
                }
                all.resize(all.len().max(size as usize), 0);
                Bytes(all)
            }
            0x12 | 0x13 => {
                let mut part = r.part()?;
                let count = if first == 0x12 { part.next()?.into() } else { self.term_number(&mut part, scope)? };
                self.list(&mut part, scope, count)?
            }
            0x14 => {
                let mut part = r.part()?;
                let path = part.name()?.from(scope)?;
                let count = usize::from(part.next()? & 7);
                self.set(path, Thing::Method(part, count));
                Value::Nothing
            }
            // It is in another list.
            0x15 => {
                r.name()?;
                r.number(2)?;
                Value::Nothing
            }
            0x5B => {
                let second = r.next()?;
                self.more(second, r, scope)?
            }
            0x60..=0x6E => {
                r.at -= 1;
                let place = self.place(r, scope)?;
                self.read(&place)?
            }
            0x70 | 0x9D => {
                let v = self.term(r, scope)?;
                let to = self.place(r, scope)?;
                self.write(&to, v.clone(), first == 0x9D)?;
                v
            }
            0x71 => Value::To(self.place(r, scope)?),
            0x72 | 0x74 | 0x77 | 0x79..=0x7F | 0x85 => {
                let (a, b) = (self.term_number(r, scope)?, self.term_number(r, scope)?);
                let bits = 64 - self.ones.leading_zeros();
                let n = match first {
                    0x72 => a.wrapping_add(b),
                    0x74 => a.wrapping_sub(b),
                    0x77 => a.wrapping_mul(b),
                    0x79 => if b < bits.into() { a << b } else { 0 },
                    0x7A => if b < bits.into() { a >> b } else { 0 },
                    0x7B => a & b,
                    0x7C => !(a & b),
                    0x7D => a | b,
                    0x7E => !(a | b),
                    0x7F => a ^ b,
                    _ => a.checked_rem(b).ok_or(Wrong)?,
                };
                self.put(r, scope, Number(n & self.ones))?
            }
            0x78 => {
                let (a, b) = (self.term_number(r, scope)?, self.term_number(r, scope)?);
                self.put(r, scope, Number(a.checked_rem(b).ok_or(Wrong)?))?;
                self.put(r, scope, Number(a / b))?
            }
            0x73 => {
                let (a, b) = (self.term(r, scope)?, self.term(r, scope)?);
                let both = match a {
                    Text(a) => Text([a, self.text(b)?].concat()),
                    a => Bytes([self.bytes(a)?, self.bytes(b)?].concat()),
                };
                if matches!(&both, Text(all) | Bytes(all) if all.len() > MOST) {
                    return Err(Wrong);
                }
                self.put(r, scope, both)?
            }
            0x75 | 0x76 => {
                let place = self.place(r, scope)?;
                let v = self.read(&place)?;
                let n = self.number(v)?;
                let n = if first == 0x75 { n.wrapping_add(1) } else { n.wrapping_sub(1) } & self.ones;
                self.write(&place, Number(n), false)?;
                Number(n)
            }
            0x80..=0x82 => {
                let n = self.term_number(r, scope)?;
                let n = match first {
                    0x80 => !n & self.ones,
                    0x81 => (64 - n.leading_zeros()).into(),
                    _ => if n == 0 { 0 } else { (n.trailing_zeros() + 1).into() },
                };
                self.put(r, scope, Number(n))?
            }
            0x83 => match self.term(r, scope)? {
                Value::To(place) => self.read(&place)?,
                Text(name) => {
                    let mut name = Reader { end: name.len(), all: name.into(), at: 0 };
                    let name = name.name()?;
                    let path = self.find(&name, scope)?.ok_or(Wrong)?;
                    self.read(&Place::Name(path))?
                }
                _ => return Err(Wrong),
            },
            0x86 => {
                self.place(r, scope)?;
                self.term(r, scope)?;
                Value::Nothing
            }
            0x87 => {
                let place = self.place(r, scope)?;
                let mut v = self.read(&place)?;
                if let Value::To(p) = v {
                    v = self.read(&p)?;
                }
                Number(match v {
                    Text(all) | Bytes(all) => all.len() as u64,
                    List(all) => all.len() as u64,
                    _ => return Err(Wrong),
                })
            }
            0x88 => {
                let mut of = self.place(r, scope)?;
                // A list that somebody gave us as "where it is".
                if let v @ Value::To(_) = self.read(&of)? {
                    let Value::To(p) = v else { return Err(Wrong) };
                    of = p;
                }
                let n = self.term_number(r, scope)?;
                let part = Value::To(Place::Part(of.into(), usize::try_from(n).map_err(|_| Wrong)?));
                self.put(r, scope, part)?
            }
            0x89 => {
                let List(all) = self.term(r, scope)? else { return Err(Wrong) };
                let (how, a) = (r.next()?, self.term_number(r, scope)?);
                let (how2, b) = (r.next()?, self.term_number(r, scope)?);
                let start = self.term_number(r, scope)?;
                let fits = |how, n: u64, m: u64| match how {
                    0 => true,
                    1 => n == m,
                    2 => n <= m,
                    3 => n < m,
                    4 => n >= m,
                    _ => n > m,
                };
                let mut found = self.ones;
                for (at, v) in all.into_iter().enumerate().skip(usize::try_from(start).unwrap_or(usize::MAX)) {
                    if self.number(v).is_ok_and(|n| fits(how, n, a) && fits(how2, n, b)) {
                        found = at as u64;
                        break;
                    }
                }
                Number(found)
            }
            0x8A..=0x8D | 0x8F => {
                let of = self.place(r, scope)?;
                let at = self.term_number(r, scope)?;
                let (unit, size) = [(8, 32), (8, 16), (8, 8), (1, 1), (0, 0), (8, 64)][usize::from(first - 0x8A)];
                self.bits(r, scope, of, at.checked_mul(unit), size)?
            }
            0x8E => {
                let place = self.place(r, scope)?;
                let known = if let Place::Name(path) = &place { self.all.get(path) } else { None };
                Number(match known {
                    Some(Thing::Outside) => 5,
                    Some(Thing::Device) => 6,
                    Some(Thing::Method(..)) => 8,
                    Some(Thing::Bits(..)) => 14,
                    _ => match self.read(&place)? {
                        Number(_) => 1,
                        Text(_) => 2,
                        Bytes(_) => 3,
                        List(_) => 4,
                        _ => 0,
                    },
                })
            }
            0x90 | 0x91 => {
                let (a, b) = (self.term_number(r, scope)? != 0, self.term_number(r, scope)? != 0);
                self.truth(if first == 0x90 { a && b } else { a || b })
            }
            0x92 => {
                let n = self.term_number(r, scope)?;
                self.truth(n == 0)
            }
            0x93..=0x95 => {
                let (a, b) = (self.term(r, scope)?, self.term(r, scope)?);
                let order = match a {
                    Text(a) => a.cmp(&self.text(b)?),
                    Bytes(a) => a.cmp(&self.bytes(b)?),
                    a => self.number(a)?.cmp(&self.number(b)?),
                };
                self.truth(match first {
                    0x93 => order.is_eq(),
                    0x94 => order.is_gt(),
                    _ => order.is_lt(),
                })
            }
            0x96..=0x99 => {
                let v = self.term(r, scope)?;
                let v = match (first, v) {
                    (0x96, v) => Bytes(self.bytes(v)?),
                    (0x99, Text(all)) if !all.starts_with(b"0x") => Number(all.iter().map_while(|b| char::from(*b).to_digit(10)).fold(0u64, |n, d| n.wrapping_mul(10).wrapping_add(d.into())) & self.ones),
                    (0x99, v) => Number(self.number(v)?),
                    (_, Text(all)) => Text(all),
                    (_, Bytes(all)) => Text(all.iter().map(|b| text((*b).into(), first == 0x97)).collect::<Vec<_>>().join(&b',')),
                    (_, v) => Text(text(self.number(v)?, first == 0x97)),
                };
                self.put(r, scope, v)?
            }
            0x9C => {
                let v = self.term(r, scope)?;
                let mut all = self.bytes(v)?;
                let most = self.term_number(r, scope)?;
                let end = all.iter().position(|b| *b == 0).unwrap_or(all.len());
                all.truncate(end.min(usize::try_from(most).unwrap_or(usize::MAX)));
                self.put(r, scope, Text(all))?
            }
            0x9E => {
                let v = self.term(r, scope)?;
                let is_text = matches!(v, Text(_));
                let all = self.bytes(v)?;
                let (from, count) = (self.term_number(r, scope)?, self.term_number(r, scope)?);
                let some = all.into_iter().skip(from.min(MOST as u64) as usize).take(count.min(MOST as u64) as usize).collect();
                self.put(r, scope, if is_text { Text(some) } else { Bytes(some) })?
            }
            0x9F => return Err(Stop::Continue),
            0xA0 => {
                let mut part = r.part()?;
                let mut other = if r.look() == Some(0xA1) {
                    r.next()?;
                    Some(r.part()?)
                } else {
                    None
                };
                if self.term_number(&mut part, scope)? != 0 {
                    self.later(|s| s.run(&mut part, scope))?;
                } else if let Some(other) = &mut other {
                    self.later(|s| s.run(other, scope))?;
                }
                Value::Nothing
            }
            0xA2 => {
                let part = r.part()?;
                loop {
                    let mut turn = part.clone();
                    if self.term_number(&mut turn, scope)? == 0 {
                        break;
                    }
                    match self.later(|s| s.run(&mut turn, scope)) {
                        Err(Stop::Break) => break,
                        Ok(()) | Err(Stop::Continue) => {}
                        Err(e) => return Err(e),
                    }
                }
                Value::Nothing
            }
            0xA3 | 0xCC => Value::Nothing,
            0xA4 => return Err(Stop::Return(self.term(r, scope)?)),
            0xA5 => return Err(Stop::Break),
            _ => return Err(Wrong),
        })
    }

    fn bits(&mut self, r: &mut Reader, scope: &[Word], of: Place, from: Option<u64>, count: usize) -> Answer {
        let from = from.and_then(|n| usize::try_from(n).ok()).filter(|n| *n < 8 * MOST).ok_or(Wrong)?;
        if count == 0 || count > 8 * MOST {
            return Err(Wrong);
        }
        let path = r.name()?.from(scope)?;
        if matches!(&of, Place::Name(p) if *p == path) {
            return Err(Wrong);
        }
        self.set(path, Thing::Bits(of, from, count));
        Ok(Value::Nothing)
    }

    fn by_name(&mut self, r: &mut Reader, scope: &[Word]) -> Answer {
        let name = r.name()?;
        let Some(path) = self.find(&name, scope)? else {
            if name.words == [*b"_OSI"] {
                // As others say it: yes, we can do what these can.
                let asked = self.term(r, scope)?;
                return Ok(self.truth(matches!(asked, Text(t) if t.starts_with(b"Windows"))));
            }
            return Err(Wrong);
        };
        let Some(Thing::Method(_, count)) = self.all.get(&path) else { return self.read(&Place::Name(path)) };
        let given = (0..*count).map(|_| self.term(r, scope)).collect::<Result<_, _>>()?;
        match self.call(&path, given) {
            // A list may call something while we read it. What that does in a device is not for us.
            Err(Stop::Outside) if self.calls.len() == 1 => Ok(Value::Nothing),
            done => done,
        }
    }

    /// All that begins with 0x5B.
    fn more(&mut self, second: u8, r: &mut Reader, scope: &[Word]) -> Answer {
        Ok(match second {
            0x01 | 0x02 => {
                self.make(r, scope, Thing::Value(Value::Nothing))?;
                if second == 1 {
                    r.next()?;
                }
                Value::Nothing
            }
            0x12 => {
                let mut there = r.clone();
                let found = match r.look() {
                    Some(0x60..=0x6E | 0x5B) => Some(self.place(r, scope)?),
                    _ => {
                        let name = there.name()?;
                        r.at = there.at;
                        self.find(&name, scope)?.map(Place::Name)
                    }
                };
                let to = self.place(r, scope)?;
                let yes = found.is_some();
                if let Some(place) = found {
                    self.write(&to, Value::To(place), false)?;
                }
                self.truth(yes)
            }
            0x13 => {
                let of = self.place(r, scope)?;
                let (from, count) = (self.term_number(r, scope)?, self.term_number(r, scope)?);
                self.bits(r, scope, of, Some(from), usize::try_from(count).map_err(|_| Wrong)?)?
            }
            // Nobody waits here: only one asks at a time.
            0x21 | 0x22 => {
                self.term(r, scope)?;
                Value::Nothing
            }
            0x23 => {
                self.place(r, scope)?;
                r.number(2)?;
                Number(0)
            }
            0x24 | 0x26 | 0x27 => {
                self.place(r, scope)?;
                Value::Nothing
            }
            0x25 => {
                self.place(r, scope)?;
                self.term(r, scope)?;
                Number(0)
            }
            0x28 | 0x29 => {
                let mut n = self.term_number(r, scope)?;
                let (from, to) = if second == 0x28 { (16, 10u64) } else { (10, 16) };
                let (mut done, mut one) = (0u64, 1u64);
                while n > 0 {
                    done = done.wrapping_add((n % from).wrapping_mul(one));
                    one = one.wrapping_mul(to);
                    n /= from;
                }
                self.put(r, scope, Number(done & self.ones))?
            }
            0x30 => Number(2),
            0x31 => Value::Nothing,
            // A clock, in ten millionths of a second. Each step counts as one.
            0x33 => Number(u64::from(u32::MAX - self.steps)),
            0x80 => {
                self.make(r, scope, Thing::Outside)?;
                r.next()?;
                // Nobody looks there, so it does not matter where it is.
                self.blind = true;
                let place = self.term(r, scope).and_then(|_| self.term(r, scope));
                self.blind = false;
                place?;
                Value::Nothing
            }
            0x81 | 0x86 | 0x87 => {
                let mut part = r.part()?;
                part.name()?;
                if second != 0x81 {
                    part.name()?;
                }
                if second == 0x87 {
                    self.term(&mut part, scope)?;
                }
                part.next()?;
                self.fields(&mut part, scope)?;
                Value::Nothing
            }
            0x82..=0x85 => {
                let mut part = r.part()?;
                let path = self.make(&mut part, scope, Thing::Device)?;
                part.number([0, 6, 3, 0][usize::from(second - 0x82)])?;
                self.later(|s| s.run(&mut part, &path))?;
                Value::Nothing
            }
            _ => return Err(Wrong),
        })
    }
}

fn little(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A list, a method or a device begins with its length, and that counts itself.
    pub fn long(body: &[&[u8]]) -> Vec<u8> {
        let mut body = body.concat();
        let n = body.len() + 1;
        let head = if n < 64 { vec![n as u8] } else { vec![0x40 | ((n + 1) & 15) as u8, ((n + 1) >> 4) as u8] };
        body.splice(0..0, head);
        body
    }

    pub fn method(name: &[u8; 4], count: u8, code: &[u8]) -> Vec<u8> {
        [&[0x14][..], &long(&[name, &[count], code])].concat()
    }

    pub fn list(revision: u8, code: &[&[u8]]) -> Vec<u8> {
        let mut all = vec![0; 36];
        all[8] = revision;
        all.extend(code.concat());
        all
    }

    fn names(code: &[&[u8]]) -> Names {
        Names::new([&list(2, code)[..]].into_iter())
    }

    fn does(code: &[u8]) -> Answer {
        names(&[&method(b"TEST", 0, code)]).ask(&[], b"TEST")
    }

    #[test]
    fn it_counts_and_chooses() {
        // 7 + 5 to Local0; 12 * 3 - 1; return it.
        assert_eq!(does(b"\x72\x0A\x07\x0A\x05\x60\xA4\x74\x77\x60\x0A\x03\0\x01\0"), Ok(Number(35)));
        // 17 / 5: the rest to Local1, the whole to Local2.
        assert_eq!(does(b"\x78\x0A\x11\x0A\x05\x61\x62\xA4\x72\x77\x61\x0A\x64\0\x62\0"), Ok(Number(203)));
        assert_eq!(does(b"\x78\x0A\x11\0\0\0"), Err(Wrong));
        // While Local0 < 10: add one. If it is 10, return 1, else 2.
        let circle = [&[0xA2][..], &long(&[b"\x95\x60\x0A\x0A\x75\x60"])].concat();
        let choice = [&[0xA0][..], &long(&[b"\x93\x60\x0A\x0A\xA4\x01"]), &[0xA1], &long(&[b"\xA4\x0A\x02"])].concat();
        assert_eq!(does(&[b"\x70\0\x60", &circle[..], &choice].concat()), Ok(Number(1)));
        assert_eq!(does(b"\xA4\x79\x01\x0A\x40\0"), Ok(Number(0)));
        assert_eq!(does(b"\xA4\x5B\x28\x0A\x42\0"), Ok(Number(42)));
        assert_eq!(does(b"\xA4\x73\x0DAB\0\x0A\x1F\0"), Ok(Text(b"AB1F".to_vec())));
        assert_eq!(does(b"\xA4_OSI\x0DWindows 2015\0"), Ok(Number(u64::MAX)));
        assert_eq!(does(b"\xA4_OSI\x0DLinux\0"), Ok(Number(0)));
        // Without a return, and with an unknown sign.
        assert_eq!((does(b"\xA3"), does(b"\xA3\x03")), (Ok(Number(0)), Err(Wrong)));
    }

    #[test]
    fn an_old_list_has_small_numbers() {
        let mut n = Names::new([&list(1, &[&method(b"TEST", 0, b"\xA4\x72\xFF\x0A\x02\0")])[..]].into_iter());
        assert_eq!(n.ask(&[], b"TEST"), Ok(Number(1)));
    }

    #[test]
    fn names_are_looked_for_further_outside() {
        let inner = [&[0x5B, 0x82][..], &long(&[b"DEV0", &method(b"MINE", 1, b"\xA4\x72GIVE\x68\0"), &method(b"BOTH", 0, b"\xA4MINE\x0A\x05")])].concat();
        let scope = [&[0x10][..], &long(&[b"\\_SB_", b"\x08GIVE\x0A\x02", &inner, b"\x06SAME.\x2E"])].concat();
        // The mistake at the end of the first part does not touch the second one.
        let mut n = names(&[&scope, &method(b"LAST", 0, b"\xA4\\\x2F\x03_SB_DEV0BOTH")]);
        assert_eq!(n.ask(&path("_SB_DEV0"), b"BOTH"), Ok(Number(7)));
        assert_eq!(n.ask(&[], b"LAST"), Ok(Number(7)));
        assert_eq!(n.ask(&[], b"BOTH"), Err(Wrong));
        // A name from inside a method is gone after it.
        let count = n.all.len();
        assert_eq!(n.ask(&path("_SB_DEV0"), b"BOTH"), Ok(Number(7)));
        assert_eq!(n.all.len(), count);
    }

    #[test]
    fn parts_of_lists_and_bytes_can_change() {
        let list = [&b"\x08LIST"[..], &[0x12], &long(&[b"\x02\x0A\x09\x0A\x08"])].concat();
        let bytes = [&b"\x08BYTE"[..], &[0x11], &long(&[b"\x0A\x04\x01\x02\x03\x04"])].concat();
        // LIST[1] = 5; return LIST[0] + LIST[1].
        let change = method(b"TEST", 0, b"\x70\x0A\x05\x88LIST\x01\0\xA4\x72\x83\x88LIST\0\0\x83\x88LIST\x01\0\0");
        // Two of the bytes have a name of their own.
        let field = method(b"WORD", 0, b"\x8BBYTE\x01PART\x70\x0B\x34\x12PART\xA4BYTE");
        let mut n = names(&[&list, &bytes, &change, &field]);
        assert_eq!(n.ask(&[], b"TEST"), Ok(Number(14)));
        assert_eq!(n.ask(&[], b"WORD"), Ok(Bytes(vec![1, 0x34, 0x12, 4])));
        assert_eq!(n.ask(&[], b"LIST"), Ok(List(vec![Number(9), Number(5)])));
    }

    #[test]
    fn devices_stay_closed() {
        let region = b"\x5B\x80PORT\x01\x0A\x70\x0A\x02";
        let field = [&[0x5B, 0x81][..], &long(&[b"PORT\x01ONE_\x08\0\x08TWO_\x08"])].concat();
        let mut n = names(&[region, &field, &method(b"READ", 0, b"\xA4TWO_"), &method(b"SETS", 0, b"\x70\x01ONE_"), &method(b"GOOD", 0, b"\xA4\x01")]);
        assert_eq!((n.ask(&[], b"READ"), n.ask(&[], b"SETS"), n.ask(&[], b"GOOD")), (Err(Stop::Outside), Err(Stop::Outside), Ok(Number(1))));
    }

    #[test]
    fn nothing_goes_on_for_ever() {
        let circle = [&[0xA2][..], &long(&[b"\x01\xA3"])].concat();
        assert_eq!(does(&circle), Err(Stop::TooLong));
        assert_eq!(does(b"TEST"), Err(Stop::TooLong));
        assert_eq!(does(&[0x92; 5000]), Err(Stop::TooLong));
        // Values that lead to each other.
        assert_eq!(does(b"\x70\x71\x61\x60\x70\x71\x60\x61\xA4\x72\x60\x01\0"), Err(Stop::TooLong));
        // Two fields, each made of the other.
        let bytes = |name: &[u8]| [b"\x08", name, b"\x11\x03\x01\0"].concat();
        let two = [&bytes(b"AAAA")[..], &bytes(b"BBBB"), b"\x5B\x13BBBB\0\x0A\x50AAAA\x5B\x13AAAA\0\x0A\x50BBBB"].concat();
        assert_eq!(names(&[&two]).ask(&[], b"AAAA"), Err(Stop::TooLong));
        // In the list itself, too.
        let mut n = names(&[&circle, &method(b"TEST", 0, b"\xA4\x01")]);
        assert_eq!(n.ask(&[], b"TEST"), Err(Wrong));
    }
}
