//! For programs that use a driver. If the driver ends, they ask for the new one and go on.
use crate::disk::{self, SECTOR};
use crate::manager::find;
use crate::picture::Form;
use crate::{Answer, Handle, look, memory, pack, receive, send, unpack};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{error, right};

/// A channel to a driver that can end.
pub struct Line<'a> {
    manager: &'a Handle,
    name: String,
    pub to: Handle,
    /// The driver's program, if this is a test.
    pub program: Option<Handle>,
}

impl<'a> Line<'a> {
    pub fn new(manager: &'a Handle, name: &str) -> Answer<Line<'a>> {
        let mut all = find(manager, name)?.into_iter();
        Ok(Line { manager, name: name.into(), to: all.next().ok_or(error::VALUE)?, program: all.next() })
    }

    /// The driver has ended. This waits for the next one. Or this program has a newer line to it:
    /// each program has only one to each driver.
    pub fn again(&mut self) -> Answer<()> {
        crate::sleep(1_000_000);
        *self = Line::new(self.manager, &self.name)?;
        Ok(())
    }

    /// Error `CLOSED`: the driver has ended.
    pub(crate) fn once(&self, bytes: &[u8], things: Vec<Handle>) -> Answer<Vec<u8>> {
        send(&self.to, bytes, things)?;
        let mut m = receive(&self.to)?;
        let ([code], _) = unpack::<1>(&m.bytes).ok_or(error::VALUE)?;
        if code != 0 { Err(if code as i64 == error::CLOSED { error::VALUE } else { code as i64 }) } else { Ok(m.bytes.split_off(8)) }
    }
}

pub struct Disk<'a>(pub Line<'a>);

impl<'a> Disk<'a> {
    pub fn new(manager: &'a Handle, name: &str) -> Answer<Disk<'a>> {
        Line::new(manager, name).map(Disk)
    }

    /// The same order twice does no harm, so it is simply asked again.
    fn ask(&mut self, what: u64, first: u64, count: usize, data: &[u8]) -> Answer<Vec<u8>> {
        let mut order = pack(&[what, first, count as u64]);
        order.extend(data);
        loop {
            match self.0.once(&order, vec![]) {
                Err(error::CLOSED) => self.0.again()?,
                other => return other,
            }
        }
    }

    pub fn read(&mut self, first: u64, count: usize) -> Answer<Vec<u8>> {
        self.ask(disk::READ, first, count, &[])
    }

    pub fn write(&mut self, first: u64, data: &[u8]) -> Answer<()> {
        self.ask(disk::WRITE, first, data.len() / SECTOR, data).map(|_| ())
    }

    pub fn keep(&mut self) -> Answer<()> {
        self.ask(disk::KEEP, 0, 0, &[]).map(|_| ())
    }

    /// So many sectors, and if it is read-only.
    pub fn info(&mut self) -> Answer<(u64, bool)> {
        let all = self.ask(disk::INFO, 0, 0, &[])?;
        unpack::<2>(&all).map(|([n, only], _)| (n, only == 1)).ok_or(error::VALUE)
    }
}

/// The screen, and the memory in which we paint.
pub struct Picture<'a> {
    pub line: Line<'a>,
    pub form: Form,
    memory: Handle,
    pub dots: &'static mut [u32],
}

impl<'a> Picture<'a> {
    pub fn new(manager: &'a Handle) -> Answer<Picture<'a>> {
        let line = Line::new(manager, "screen0")?;
        let form = unpack(&line.once(b"", vec![])?).ok_or(error::VALUE)?.0;
        let count = (form[0] * form[1]) as usize;
        let memory = memory(4 * count)?;
        let at = crate::map(&memory, 4 * count, right::READ | right::WRITE)?;
        // SAFETY: the memory is new, large enough, and stays there until the program ends.
        let dots = unsafe { core::slice::from_raw_parts_mut(at.cast(), count) };
        let p = Picture { line, form, memory, dots };
        p.give()?;
        Ok(p)
    }

    fn give(&self) -> Answer<()> {
        self.line.once(b"", vec![self.memory.copy(right::READ | right::GIVE)?]).map(|_| ())
    }

    /// Shows this part. After a new start of the driver, it shows all.
    pub fn show(&mut self, mut area: [usize; 4]) -> Answer<()> {
        loop {
            match self.line.once(&pack(&area.map(|n| n as u64)), vec![]) {
                Err(error::CLOSED) => {
                    self.line.again()?;
                    match self.give() {
                        Err(error::CLOSED) => continue,
                        other => other?,
                    }
                    area = [0, 0, self.form[0] as usize, self.form[1] as usize];
                }
                other => return other.map(|_| ()),
            }
        }
    }
}

/// All that a keyboard or a mouse has said since the last time.
pub fn events(line: &mut Line) -> Answer<Vec<[u64; 3]>> {
    let mut all = vec![];
    loop {
        match look(&line.to) {
            Ok(m) => {
                let mut rest = &m.bytes[..];
                while let Some((one, more)) = unpack::<3>(rest) {
                    all.push(one);
                    rest = more;
                }
            }
            Err(error::EMPTY) => return Ok(all),
            Err(error::CLOSED) => line.again()?,
            Err(e) => return Err(e),
        }
    }
}
