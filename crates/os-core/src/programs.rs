//! Programs, and what they can have: memory, channels, events and other programs.
use crate::cpu::{Alone, Fpu, Moment};
use crate::memory::{self, Space};
use crate::start::ALL;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::rc::{Rc, Weak};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::mem::take;
use core::ops::Range;
use core::ptr::copy_nonoverlapping;
use os_core::abi::{END, Ended, error, news, right, why};
use os_core::maps::{NO_RUN, USER, WRITE};
use os_core::pages::PAGE;

pub type Answer<T = u64> = Result<T, i64>;

/// Who waits for something. It may be old: whoever wakes up looks again.
#[derive(Default)]
pub struct Waiting(RefCell<Vec<u32>>);

/// Threads that have to look again.
static WOKEN: Alone<RefCell<Vec<u32>>> = Alone(RefCell::new(Vec::new()));

impl Waiting {
    /// `lives`: is this thread still there?
    pub fn add(&self, thread: u32, lives: impl Fn(u32) -> bool) {
        let mut all = self.0.borrow_mut();
        if !all.contains(&thread) {
            if all.len() == all.capacity() {
                all.retain(|id| lives(*id)); // before it grows
            }
            all.push(thread);
        }
    }

    fn news(&self) {
        WOKEN.0.borrow_mut().append(&mut self.0.borrow_mut());
    }
}

pub fn woken() -> Vec<u32> {
    take(&mut *WOKEN.0.borrow_mut())
}

/// How much memory a program may use. What it uses also counts for the program that made it.
pub struct Limit {
    pub pages: usize,
    used: Cell<usize>,
    /// Its program has ended.
    over: Cell<bool>,
    above: Option<Rc<Limit>>,
}

/// So many programs can have made each other, one below the other.
const DEEPEST: usize = 64;

impl Limit {
    pub fn new(pages: usize) -> Rc<Limit> {
        Rc::new(Limit { pages, used: Cell::new(0), over: Cell::new(false), above: None })
    }

    /// A limit for a new program.
    fn below(self: &Rc<Limit>, pages: usize) -> Answer<Rc<Limit>> {
        if self.all().count() >= DEEPEST {
            return Err(error::MEMORY);
        }
        Ok(Rc::new(Limit { pages: pages.min(self.pages), used: Cell::new(0), over: Cell::new(false), above: Some(self.clone()) }))
    }

    /// Has the program ended, or one that made it?
    pub fn is_over(&self) -> bool {
        self.all().any(|l| l.over.get())
    }

    /// This one and all above it.
    fn all(&self) -> impl Iterator<Item = &Limit> {
        core::iter::successors(Some(self), |l| l.above.as_deref())
    }

    /// Also things that are no memory cost some, because the kernel has to keep them.
    pub fn take(&self, pages: usize) -> Answer<()> {
        if self.all().any(|l| l.used.get().checked_add(pages).is_none_or(|used| used > l.pages)) {
            return Err(error::MEMORY);
        }
        self.all().for_each(|l| l.used.set(l.used.get() + pages));
        Ok(())
    }

    pub fn give(&self, pages: usize) {
        self.all().for_each(|l| l.used.set(l.used.get() - pages));
    }
}

/// Some memory. Whoever has a handle can put it at an address of a program. A page exists only when
/// somebody used it.
pub struct Memory {
    pub size: u64,
    pages: RefCell<BTreeMap<u64, u64>>,
    /// It lies there all the time, and nobody gives it back.
    fixed: Option<u64>,
    /// How the processor uses it, if it belongs to a device (see `maps`). The kernel never does.
    device: u64,
    limit: Rc<Limit>,
}

impl Memory {
    pub fn new(size: u64, limit: &Rc<Limit>) -> Rc<Memory> {
        Rc::new(Memory { size, pages: RefCell::default(), fixed: None, device: 0, limit: limit.clone() })
    }

    /// Memory in one piece, for a device. It is all there at once. Also gives the place.
    pub fn row(size: u64, limit: &Rc<Limit>) -> Answer<(Rc<Memory>, u64)> {
        let count = size.div_ceil(PAGE as u64);
        limit.take(count as usize)?;
        let Some(at) = memory::row(count as usize) else {
            limit.give(count as usize);
            return Err(error::MEMORY);
        };
        let pages = (0..count).map(|n| (n, at + n * PAGE as u64)).collect();
        Ok((Rc::new(Memory { size, pages: RefCell::new(pages), fixed: None, device: 0, limit: limit.clone() }), at))
    }

    pub fn fixed(place: u64, size: u64, device: u64) -> Rc<Memory> {
        Rc::new(Memory { size, pages: RefCell::default(), fixed: Some(place), device, limit: Limit::new(0) })
    }

    /// The place of a page.
    pub fn page(&self, number: u64) -> Option<u64> {
        if number >= self.size.div_ceil(PAGE as u64) {
            return None;
        }
        if let Some(fixed) = self.fixed {
            return Some(fixed + number * PAGE as u64);
        }
        let mut pages = self.pages.borrow_mut();
        if let Some(place) = pages.get(&number) {
            return Some(*place);
        }
        self.limit.take(1).ok()?;
        let Some(place) = memory::page() else {
            self.limit.give(1);
            return None;
        };
        pages.insert(number, place);
        Some(place)
    }

    /// The numbers of the pages that somebody can have used. A memory can be much larger than that.
    fn used(&self, from: u64, to: u64) -> Vec<u64> {
        if self.fixed.is_some() { (from..to).collect() } else { self.pages.borrow().range(from..to).map(|(n, _)| *n).collect() }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        let pages = self.pages.get_mut();
        self.limit.give(pages.len());
        pages.values().for_each(|place| memory::give(*place));
    }
}

pub struct Message {
    pub bytes: Vec<u8>,
    pub handles: Vec<Handle>,
}

impl Message {
    /// What it costs. Also an empty one can carry things.
    fn pages(&self) -> usize {
        self.bytes.len() / PAGE + 1
    }
}

/// Both together: no channel takes more messages than this.
const MOST_MESSAGES: usize = 64;
const MOST_BYTES: usize = 256 << 10;

/// One of the two sides of a channel.
pub struct Side {
    inbox: RefCell<VecDeque<Message>>,
    bytes: Cell<usize>,
    other: RefCell<Weak<Side>>,
    pub waiting: Waiting,
    /// Who made the channel pays for what is in it.
    limit: Rc<Limit>,
}

impl Side {
    pub fn pair(limit: &Rc<Limit>) -> Answer<[Rc<Side>; 2]> {
        limit.take(2)?;
        let one = || Rc::new(Side { inbox: RefCell::default(), bytes: Cell::new(0), other: RefCell::default(), waiting: Waiting::default(), limit: limit.clone() });
        let both = [one(), one()];
        *both[0].other.borrow_mut() = Rc::downgrade(&both[1]);
        *both[1].other.borrow_mut() = Rc::downgrade(&both[0]);
        Ok(both)
    }

    fn room(&self) -> bool {
        self.inbox.borrow().len() < MOST_MESSAGES && self.bytes.get() < MOST_BYTES
    }

    fn news(&self) -> u32 {
        let mut all = if self.inbox.borrow().is_empty() { 0 } else { news::MESSAGE };
        match self.other.borrow().upgrade() {
            Some(other) if other.room() => all |= news::ROOM,
            Some(_) => {}
            None => all |= news::CLOSED,
        }
        all
    }

    /// Says if a message can go out now.
    pub fn may_send(&self) -> Answer<()> {
        let other = self.other.borrow().upgrade().ok_or(error::CLOSED)?;
        if other.room() { Ok(()) } else { Err(error::FULL) }
    }

    /// Gives the message back if it does not go.
    pub fn send(&self, m: Message) -> Result<(), (i64, Message)> {
        let Some(other) = self.other.borrow().upgrade() else { return Err((error::CLOSED, m)) };
        if let Err(e) = apart(&m.handles, &other) {
            return Err((e, m));
        }
        if let Err(e) = other.limit.take(m.pages()) {
            return Err((e, m));
        }
        other.bytes.set(other.bytes.get() + m.bytes.len());
        other.inbox.borrow_mut().push_back(m);
        other.waiting.news();
        Ok(())
    }

    /// The size of the next message.
    pub fn next(&self) -> Answer<(usize, usize)> {
        match self.inbox.borrow().front() {
            Some(m) => Ok((m.bytes.len(), m.handles.len())),
            None if self.other.borrow().strong_count() == 0 => Err(error::CLOSED),
            None => Err(error::EMPTY),
        }
    }

    pub fn receive(&self) -> Option<Message> {
        let m = self.inbox.borrow_mut().pop_front()?;
        self.bytes.set(self.bytes.get() - m.bytes.len());
        self.limit.give(m.pages());
        // Now there is room again.
        if let Some(other) = self.other.borrow().upgrade() {
            other.waiting.news();
        }
        Some(m)
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        if let Some(other) = self.other.get_mut().upgrade() {
            other.waiting.news();
        }
        let inbox = take(self.inbox.get_mut());
        self.limit.give(1 + inbox.iter().map(Message::pages).sum::<usize>());
        throw_away(inbox.into_iter().flat_map(|m| m.handles));
    }
}

/// The kernel looks at so many handles that lie in channels that lie in channels.
const MOST_INSIDE: usize = 1000;

/// A channel must not lie in itself, also not over a detour: nobody could take it out, and it would
/// stay for ever, with all that lies beside it. So `to` must not be in what goes into it.
fn apart(what: &[Handle], to: &Rc<Side>) -> Answer<()> {
    let side = |h: &Handle| if let Thing::Channel(c) = &h.thing { Some(c.clone()) } else { None };
    let mut open: Vec<Rc<Side>> = what.iter().filter_map(side).collect();
    let mut seen = BTreeSet::new();
    let mut count = 0;
    while let Some(one) = open.pop() {
        if Rc::ptr_eq(&one, to) {
            return Err(error::HANDLE);
        }
        if !seen.insert(Rc::as_ptr(&one)) {
            continue;
        }
        for h in one.inbox.borrow().iter().flat_map(|m| &m.handles) {
            count += 1;
            if count > MOST_INSIDE {
                return Err(error::MEMORY);
            }
            open.extend(side(h));
        }
    }
    Ok(())
}

/// What is in here goes away, one after the other.
static OLD: Alone<RefCell<Vec<Handle>>> = Alone(RefCell::new(Vec::new()));
static BUSY: Alone<Cell<bool>> = Alone(Cell::new(false));

/// A channel can lie in a channel that lies in a channel, and so on. Without this list, our stack
/// would have to be as long as this chain.
fn throw_away(handles: impl Iterator<Item = Handle>) {
    OLD.0.borrow_mut().extend(handles);
    if BUSY.0.replace(true) {
        return; // whoever began this goes on with ours
    }
    loop {
        let next = OLD.0.borrow_mut().pop();
        let Some(one) = next else { break };
        drop(one);
    }
    BUSY.0.set(false);
}

#[derive(Default)]
pub struct Event {
    set: Cell<bool>,
    waiting: Waiting,
}

impl Event {
    pub fn set(&self, to: bool) {
        self.set.set(to);
        if to {
            self.waiting.news();
        }
    }

    pub fn is_set(&self) -> bool {
        self.set.get()
    }
}

#[derive(Clone)]
pub enum Thing {
    /// The right to write to the serial line, and to ask how much memory is free.
    Log,
    Memory(Rc<Memory>),
    Channel(Rc<Side>),
    Program(Rc<Program>),
    Event(Rc<Event>),
    /// The right to use devices. Whoever has it is trusted.
    Machine,
    /// These ports: the first one, and how many.
    Ports(u16, u16),
}

impl Thing {
    /// What has happened to it.
    pub fn news(&self) -> u32 {
        match self {
            Thing::Channel(c) => c.news(),
            Thing::Program(p) if p.ended.get().why != 0 => news::ENDED,
            Thing::Event(e) if e.set.get() => news::SET,
            _ => 0,
        }
    }

    pub fn waiting(&self) -> Option<&Waiting> {
        match self {
            Thing::Channel(c) => Some(&c.waiting),
            Thing::Program(p) => Some(&p.waiting),
            Thing::Event(e) => Some(&e.waiting),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Handle {
    pub thing: Thing,
    pub rights: u32,
}

impl Handle {
    pub fn new(thing: Thing) -> Handle {
        Handle { thing, rights: right::ALL }
    }
}

const MOST_HANDLES: usize = 4096;
const MOST_AREAS: usize = 8192;
/// What an area costs: its place in our lists, and tables for the processor.
const AREA: usize = 2;
/// What a program costs before it has anything.
const PROGRAM: usize = 8;
/// So many handles cost a page, with the small things that they mean.
const HANDLES: usize = 16;

/// The handles of one program. A number has the place in the list below, and above how often this
/// place was used before. So an old number does not mean something new.
#[derive(Default)]
pub struct Handles(Vec<(u32, Option<Handle>)>, /** So many pages it has paid. */ usize);

impl Handles {
    /// Before `add`: may so many more come in?
    pub fn room(&mut self, count: usize, limit: &Limit) -> Answer<()> {
        let all = self.0.iter().filter(|(_, h)| h.is_some()).count() + count;
        if all > MOST_HANDLES {
            return Err(error::MEMORY);
        }
        let more = (all / HANDLES).saturating_sub(self.1);
        limit.take(more)?;
        self.1 += more;
        Ok(())
    }

    pub fn add(&mut self, h: Handle) -> u32 {
        let at = self.0.iter().position(|(_, h)| h.is_none()).unwrap_or_else(|| {
            self.0.push((0, None));
            self.0.len() - 1
        });
        let (count, place) = &mut self.0[at];
        *place = Some(h);
        *count << 13 | (at as u32 + 1)
    }

    fn place(&mut self, number: u64) -> Answer<&mut (u32, Option<Handle>)> {
        let at = (number & 0x1FFF).checked_sub(1).ok_or(error::HANDLE)?;
        let one = self.0.get_mut(at as usize).ok_or(error::HANDLE)?;
        if u64::from(one.0) << 13 == number & !0x1FFF && one.1.is_some() { Ok(one) } else { Err(error::HANDLE) }
    }

    pub fn get(&mut self, number: u64) -> Answer<&Handle> {
        self.place(number)?.1.as_ref().ok_or(error::HANDLE)
    }

    /// Puts handles back that were just removed.
    pub fn again(&mut self, numbers: &[u32], handles: Vec<Handle>) {
        for (number, handle) in numbers.iter().zip(handles) {
            if let Some(one) = self.0.get_mut((number & 0x1FFF) as usize - 1) {
                *one = (number >> 13, Some(handle));
            }
        }
    }

    pub fn remove(&mut self, number: u64) -> Answer<Handle> {
        let one = self.place(number)?;
        one.0 = (one.0 + 1) & 0x3FFFF; // so that a number stays below 2^31
        one.1.take().ok_or(error::HANDLE)
    }
}

/// A part of a program's addresses.
#[derive(Clone)]
struct Area {
    size: u64,
    memory: Rc<Memory>,
    offset: u64,
    rights: u32,
    /// What the handle allowed. The rights can never become more than this.
    most: u32,
}

/// Who has a wrong address, and who has not enough memory.
pub enum Missing {
    Address,
    Memory,
}

pub struct Program {
    pub name: String,
    space: RefCell<Option<Space>>,
    /// By their first address.
    areas: RefCell<BTreeMap<u64, Area>>,
    pub handles: RefCell<Handles>,
    pub limit: Rc<Limit>,
    pub ended: Cell<Ended>,
    pub threads: Cell<usize>,
    /// Whose calls are for us, and where all others go. See `abi::call::HELPER`.
    pub helper: Cell<Option<(Range<u64>, u64)>>,
    /// So many billionths of a second it had the processor.
    pub ran: Cell<u64>,
    /// So many tables its addresses need. They stay until it ends.
    tables: Cell<usize>,
    /// It does not run now. See `abi::call::HOLD`.
    pub held: Cell<bool>,
    pub waiting: Waiting,
    /// Who made it pays a little for it.
    maker: Rc<Limit>,
}

impl Drop for Program {
    fn drop(&mut self) {
        // Perhaps nobody ever started it.
        self.end(Ended { why: why::STOPPED, ..Default::default() });
        self.maker.give(PROGRAM);
    }
}

impl Program {
    pub fn new(name: String, limit: usize, maker: &Rc<Limit>) -> Answer<Rc<Program>> {
        let limit = maker.below(limit)?;
        let space = Space::new().ok_or(error::MEMORY)?;
        maker.take(PROGRAM)?;
        Ok(Rc::new(Program {
            name,
            space: RefCell::new(Some(space)),
            areas: RefCell::default(),
            handles: RefCell::default(),
            limit,
            ended: Cell::default(),
            threads: Cell::new(0),
            helper: Cell::new(None),
            ran: Cell::new(0),
            tables: Cell::new(0),
            held: Cell::new(false),
            waiting: Waiting::default(),
            maker: maker.clone(),
        }))
    }

    pub fn root(&self) -> Option<u64> {
        self.space.borrow().as_ref().map(Space::root)
    }

    pub fn put(&self, memory: &Rc<Memory>, offset: u64, address: u64, size: u64, rights: u32, most: u32) -> Answer {
        let whole = |n: u64| n.is_multiple_of(PAGE as u64);
        if self.ended.get().why != 0 {
            return Err(error::CLOSED);
        }
        if size == 0 || !whole(offset) || !whole(address) || size > END {
            return Err(error::VALUE);
        }
        let size = size.next_multiple_of(PAGE as u64);
        if offset.checked_add(size).is_none_or(|end| end > memory.size.next_multiple_of(PAGE as u64)) {
            return Err(error::VALUE);
        }
        let mut areas = self.areas.borrow_mut();
        if areas.len() >= MOST_AREAS {
            return Err(error::MEMORY);
        }
        let address = if address != 0 {
            address
        } else {
            // The first gap that is large enough, with an empty page before and behind it.
            let mut at = 0x10_0000_0000;
            for (from, area) in areas.range(at..) {
                if at + size + PAGE as u64 <= *from {
                    break;
                }
                at = from + area.size + PAGE as u64;
            }
            at
        };
        let end = address.checked_add(size).filter(|end| address >= 0x1_0000 && *end <= END).ok_or(error::ADDRESS)?;
        if areas.range(..end).next_back().is_some_and(|(from, a)| from + a.size > address) {
            return Err(error::ADDRESS);
        }
        self.limit.take(AREA)?;
        areas.insert(address, Area { size, memory: memory.clone(), offset, rights, most });
        Ok(address)
    }

    /// Changes the rights of these addresses, or takes them away.
    pub fn change(&self, from: u64, size: u64, rights: Option<u32>) -> Answer<()> {
        let page = PAGE as u64;
        if !from.is_multiple_of(page) || size == 0 || size > END {
            return Err(error::VALUE);
        }
        let to = from.checked_add(size.next_multiple_of(page)).filter(|to| *to <= END).ok_or(error::ADDRESS)?;
        let mut areas = self.areas.borrow_mut();
        if areas.len() + 2 > MOST_AREAS {
            return Err(error::MEMORY);
        }
        let before = areas.range(..=from).next_back().filter(|(start, a)| **start + a.size > from).map(|(start, _)| *start).unwrap_or(from);
        if rights.is_some_and(|new| areas.range(before..to).any(|(_, a)| new & a.most != new)) {
            return Err(error::RIGHT);
        }
        for cut in [from, to] {
            if let Some((start, area)) = areas.range_mut(..cut).next_back().filter(|(start, a)| **start + a.size > cut) {
                self.limit.take(AREA)?;
                let mut rest = area.clone();
                area.size = cut - start;
                rest.offset += area.size;
                rest.size -= area.size;
                areas.insert(cut, rest);
            }
        }
        let space = self.space.borrow();
        let space = space.as_ref().ok_or(error::CLOSED)?;
        let all: Vec<u64> = areas.range(from..to).map(|(start, _)| *start).collect();
        for start in all {
            let Some(area) = areas.get_mut(&start) else { continue };
            // The pages come again with the new rights when somebody uses them.
            let first = area.offset / page;
            area.memory.used(first, first + area.size / page).into_iter().for_each(|n| space.unmap(start + (n - first) * page));
            match rights {
                Some(new) => area.rights = new,
                None => {
                    areas.remove(&start);
                    self.limit.give(AREA);
                }
            }
        }
        Ok(())
    }

    /// The place in the memory of this address, if the program may do this there.
    pub fn place(&self, address: u64, need: u32) -> Result<u64, Missing> {
        let start = address & !(PAGE as u64 - 1);
        let areas = self.areas.borrow();
        let (from, area) = areas.range(..=address).next_back().filter(|(from, a)| address - **from < a.size).ok_or(Missing::Address)?;
        if area.rights & need != need {
            return Err(Missing::Address);
        }
        let place = area.memory.page((start - from + area.offset) / PAGE as u64).ok_or(Missing::Memory)?;
        let space = self.space.borrow();
        let space = space.as_ref().ok_or(Missing::Address)?;
        if space.look(start).is_none() {
            let may = USER | if area.rights & right::WRITE != 0 { WRITE } else { 0 } | if area.rights & right::RUN != 0 { 0 } else { NO_RUN } | area.memory.device;
            let tables = space.missing(start);
            self.limit.take(tables).map_err(|_| Missing::Memory)?;
            if !space.map(start, place, may) {
                self.limit.give(tables);
                return Err(Missing::Memory);
            }
            self.tables.set(self.tables.get() + tables);
        }
        Ok(place + (address - start))
    }

    /// Goes through the pages of these addresses. `each` gets the place and which bytes of the
    /// whole they are.
    fn each(&self, address: u64, size: usize, need: u32, mut each: impl FnMut(*mut u8, usize, usize)) -> Answer<()> {
        address.checked_add(size as u64).filter(|end| *end <= END).ok_or(error::ADDRESS)?;
        let mut done = 0;
        while done < size {
            let at = address + done as u64;
            let count = (PAGE - at as usize % PAGE).min(size - done);
            if self.areas.borrow().range(..=at).next_back().is_some_and(|(_, a)| a.memory.device != 0) {
                return Err(error::ADDRESS); // it is not in the kernel's own tables
            }
            let place = self.place(at, need).map_err(|m| if let Missing::Memory = m { error::MEMORY } else { error::ADDRESS })?;
            each((ALL + place) as *mut u8, done, count);
            done += count;
        }
        Ok(())
    }

    /// Reads from the program's memory.
    pub fn read(&self, address: u64, to: &mut [u8]) -> Answer<()> {
        // SAFETY: `each` gives real places, and `to` has room for all of it.
        self.each(address, to.len(), right::READ, |from, at, count| unsafe { copy_nonoverlapping(from, to[at..at + count].as_mut_ptr(), count) })
    }

    /// Writes to the program's memory.
    pub fn write(&self, address: u64, from: &[u8]) -> Answer<()> {
        // SAFETY: the same.
        self.each(address, from.len(), right::WRITE, |to, at, count| unsafe { copy_nonoverlapping(from[at..at + count].as_ptr(), to, count) })
    }

    /// The program is over. All that it had goes back.
    pub fn end(&self, how: Ended) {
        if self.ended.get().why != 0 {
            return;
        }
        self.ended.set(how);
        self.limit.over.set(true);
        let handles = take(&mut *self.handles.borrow_mut());
        self.limit.give(handles.1 + self.tables.take());
        drop(handles);
        let areas = take(&mut *self.areas.borrow_mut());
        self.limit.give(AREA * areas.len());
        drop(self.space.borrow_mut().take());
        drop(areas);
        self.waiting.news();
    }
}

/// Why a thread does not run.
pub enum Pause {
    /// It asks again when something happened, or when the time is over.
    Again,
    /// It sleeps on this place of the memory until somebody wakes it.
    On(u64),
}

pub struct Thread {
    pub program: Rc<Program>,
    pub moment: Moment,
    pub fpu: Box<Fpu>,
    /// The processor that had its decimal numbers last. They can still be there, see `System::go`.
    pub home: usize,
    /// The address of its own data.
    pub own: u64,
    /// The end of its helper's stack, or 0. See `abi::call::HELPER`.
    pub helper: u64,
    /// `None`: it can run. With the time when it goes on in any case.
    pub pause: Option<(Pause, u64)>,
}
