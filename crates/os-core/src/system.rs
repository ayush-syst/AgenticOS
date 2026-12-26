//! Who runs now, and who is next. All programs take turns on all processors. The kernel itself never
//! waits: it does what a program asked for, and then goes on with this program or with another.
//!
//! Only one processor at a time works in the kernel: the one with the lock. All that is `Alone` belongs
//! to it. Programs run at the same time.
use crate::cpu::{self, Alone, CALL, Fpu, Moment, USER_CODE, USER_DATA};
use crate::kernel::{self, broken, leave, nanos, say, wake_at};
use crate::programs::{Answer, Event, Handle, Limit, Memory, Message, Missing, Pause, Program, Side, Thing, Thread, woken};
use crate::{calls, memory, others};
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::{Rc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::mem::take;
use core::sync::atomic::{AtomicBool, Ordering};
use os_core::abi::{AGAIN, Ended, NEVER, error, right, why};
use os_core::maps::COLLECT;
use os_core::pages::PAGE;
use os_core::{archive, image};
use uefi::runtime::ResetType;

/// So long may a program run while others want to run, too.
const TURN: u64 = 10_000_000;
const MOST_THREADS: usize = 512;
/// The first program lies here.
const PROGRAM: u64 = 0x1_0000_0000;
const STACK: u64 = 256 << 10;

pub struct System {
    pub threads: BTreeMap<u32, Thread>,
    ready: VecDeque<u32>,
    processors: Vec<Processor>,
    last: u32,
    first: Option<Rc<Program>>,
    /// Who hears of the interrupts of devices.
    events: Vec<Weak<Event>>,
    /// And of the power button.
    pub button: Weak<Event>,
}

/// What one processor does.
#[derive(Default)]
struct Processor {
    /// It is with us.
    here: bool,
    /// Its thread, or 0.
    current: u32,
    /// Whose decimal numbers it has.
    loaded: u32,
    /// Which tables it uses.
    root: u64,
    /// When the current thread went on.
    since: u64,
    /// The timer has ended a turn.
    turn_over: bool,
    /// It sleeps, because it had nothing to do.
    idle: bool,
}

static LOCK: AtomicBool = AtomicBool::new(false);
/// Processors that do not run a program now, and do not use a program's tables.
static INSIDE: [AtomicBool; cpu::MOST] = [const { AtomicBool::new(true) }; cpu::MOST];

fn lock() {
    while LOCK.swap(true, Ordering::Acquire) {
        while LOCK.load(Ordering::Relaxed) {
            core::hint::spin_loop();
        }
    }
}

fn unlock() {
    LOCK.store(false, Ordering::Release);
}

static SYSTEM: Alone<UnsafeCell<Option<System>>> = Alone(UnsafeCell::new(None));

/// Starts the first program.
pub fn begin(files: &[u8], files_at: u64, low: Option<u64>) -> ! {
    lock();
    // SAFETY: we have the lock.
    let s = unsafe { &mut *SYSTEM.0.get() }.insert(System {
        threads: BTreeMap::new(),
        ready: VecDeque::new(),
        processors: (0..cpu::MOST).map(|_| Processor::default()).collect(),
        last: 0,
        first: None,
        events: Vec::new(),
        button: Weak::new(),
    });
    if let Err(e) = archive::file(files, "init").ok_or("it is not there").and_then(|file| s.first(file, files, files_at)) {
        broken(format_args!("I can't start the first program: {e}"));
    }
    say!("ready");
    others::start(low);
    joined()
}

/// Another processor comes. `good`: its clock says the same as ours. Else it can't work with us.
pub fn join(good: bool) -> ! {
    lock();
    if !good {
        say!("processor {}: its clock is wrong, so I leave it", cpu::number());
        unlock();
        cpu::stop();
    }
    joined()
}

fn joined() -> ! {
    // SAFETY: we have the lock.
    if let Some(s) = unsafe { &mut *SYSTEM.0.get() } {
        *s.me() = Processor { here: true, root: memory::root(), ..Default::default() };
    }
    work()
}

/// Runs programs, for ever. Whoever comes here has the lock.
fn work() -> ! {
    loop {
        // SAFETY: we have the lock. While we sleep, nobody keeps this.
        let Some(s) = (unsafe { &mut *SYSTEM.0.get() }) else { cpu::stop() };
        s.go_on();
        unlock();
        cpu::sleep();
        lock();
    }
}

/// A program was interrupted, made a mistake or wants something.
pub fn from_program(m: &Moment) -> ! {
    let waits = LOCK.swap(true, Ordering::Acquire);
    if waits {
        // Whoever has the lock may want to change this program or its tables, see `alone`.
        cpu::use_tables(memory::root());
    }
    INSIDE[cpu::number()].store(true, Ordering::SeqCst);
    if waits {
        lock();
    }
    // SAFETY: we have the lock.
    let Some(s) = (unsafe { &mut *SYSTEM.0.get() }) else { cpu::stop() };
    if waits {
        s.me().root = memory::root();
    }
    s.happened(m);
    work()
}
/// A call that is for the helper in the same program. See `abi::call::HELPER`.
fn to_helper(t: &mut Thread) -> bool {
    let helper = t.program.helper.take();
    t.program.helper.set(helper.clone());
    let Some((_, first)) = helper.filter(|(ours, _)| t.helper != 0 && !ours.contains(&t.moment.at)) else { return false };
    t.moment.registers[12] = t.moment.at; // rcx
    t.moment.registers[4] = t.moment.stack; // r11
    t.moment.at = first;
    t.moment.stack = t.helper;
    true
}

impl System {
    fn me(&mut self) -> &mut Processor {
        &mut self.processors[cpu::number()]
    }

    /// The thread of this processor.
    pub fn current(&self) -> u32 {
        self.processors[cpu::number()].current
    }

    pub fn processors(&self) -> u64 {
        self.processors.iter().filter(|p| p.here).count() as u64
    }

    fn happened(&mut self, m: &Moment) {
        let (id, since) = (self.current(), self.me().since);
        // While we waited for the lock, somebody else can have ended it.
        let Some(thread) = self.threads.get_mut(&id) else { return };
        thread.moment = *m;
        let ran = &thread.program.ran;
        ran.set(ran.get() + nanos().saturating_sub(since));
        if thread.program.held.get() {
            // Or somebody holds it. What it wanted comes again when it goes on.
            if m.number == CALL {
                thread.moment.at -= 2; // back to the call, which has two bytes
            }
            return;
        }
        match m.number {
            CALL if to_helper(thread) => {}
            CALL => {
                if let Some(answer) = calls::run(self)
                    && let Some(thread) = self.threads.get_mut(&id)
                {
                    thread.moment.registers[14] = answer.unwrap_or_else(|e| e as u64);
                }
            }
            ..32 => self.fault(m),
            n if n == cpu::WORD.into() || n >= cpu::DEVICES as u64 => {} // `go_on` looks
            _ => self.me().turn_over = true,
        }
    }

    /// All other processors leave this program. They need the lock to come back, so until we are done,
    /// nobody runs it, and nobody uses its tables or remembers what they said.
    pub fn alone(&mut self, p: &Rc<Program>) {
        let me = cpu::number();
        let there = |n: &usize| *n != me && self.threads.get(&self.processors[*n].current).is_some_and(|t| Rc::ptr_eq(&t.program, p));
        let all: Vec<usize> = (0..self.processors.len()).filter(there).collect();
        let runs = |n: &usize| !INSIDE[*n].load(Ordering::SeqCst);
        all.iter().copied().filter(runs).for_each(cpu::interrupt);
        for n in all {
            while runs(&n) {
                core::hint::spin_loop();
            }
            // It waits now, so its time counts up to here, and not once more later.
            let since = core::mem::replace(&mut self.processors[n].since, NEVER);
            p.ran.set(p.ran.get() + nanos().saturating_sub(since));
        }
    }

    fn first(&mut self, file: &[u8], files: &[u8], files_at: u64) -> Result<(), &'static str> {
        const FULL: &str = "there is not enough memory";
        const WRONG: &str = "it is no program";
        let p = Program::new("first".into(), usize::MAX, &Limit::new(usize::MAX)).map_err(|_| FULL)?;
        let size = image::size(file).ok_or(WRONG)?;
        let mut whole = vec![0; size.all];
        image::spread(file, &mut whole, PROGRAM).ok_or(WRONG)?;
        let code = Memory::new(size.all as u64, &p.limit);
        // Everything is writable only until it is there.
        let put = |memory: &Rc<Memory>, at: u64, address: u64, size: u64, rights: u32| p.put(memory, at, address, size, rights, right::ALL).map_err(|_| FULL);
        put(&code, 0, PROGRAM, size.all as u64, right::READ | right::WRITE)?;
        p.write(PROGRAM, &whole).map_err(|_| FULL)?;
        p.change(PROGRAM, size.all as u64, None).map_err(|_| FULL)?;
        for part in image::parts(&whole).ok_or(WRONG)?.filter(|p| p.size > 0) {
            let rights = right::READ | if part.write { right::WRITE } else { 0 } | if part.run { right::RUN } else { 0 };
            put(&code, part.at as u64, PROGRAM + part.at as u64, part.size as u64, rights)?;
        }
        let top = PROGRAM - PAGE as u64;
        put(&Memory::new(STACK, &p.limit), 0, top - STACK, STACK, right::READ | right::WRITE)?;
        // Its first message has all that there is: the serial line, our signed files, the devices, and
        // perhaps the screen.
        let [here, there] = Side::pair(&p.limit).map_err(|_| FULL)?;
        let files = Handle { thing: Thing::Memory(Memory::fixed(files_at, files.len() as u64, 0)), rights: right::READ | right::COPY | right::GIVE };
        let mut handles = vec![Handle::new(Thing::Log), files, Handle::new(Thing::Machine)];
        // The size of the screen, and what our loader said. The first zero says that this is no role for
        // a program.
        let mut numbers = [0; 5];
        if let Some(s) = kernel::shown() {
            handles.push(Handle { thing: Thing::Memory(Memory::fixed(s.at, s.size as u64, COLLECT)), rights: right::ALL & !right::RUN });
            numbers = [0, s.width, s.height, s.line, s.red_first.into()];
        }
        let bytes = numbers.iter().flat_map(|n| (*n as u32).to_le_bytes()).chain(kernel::options()).collect();
        here.send(Message { bytes, handles }).map_err(|_| FULL)?;
        let number = p.handles.borrow_mut().add(Handle::new(Thing::Channel(there)));
        self.thread(&p, PROGRAM + size.first as u64, top, number.into(), 0).map_err(|_| FULL)?;
        self.first = Some(p);
        Ok(())
    }

    pub fn thread(&mut self, p: &Rc<Program>, first: u64, stack: u64, gift: u64, own: u64) -> Answer {
        if p.threads.get() >= MOST_THREADS || !memory::enough() {
            return Err(error::MEMORY);
        }
        p.limit.take(1)?; // for what the kernel keeps about it
        // Room for one address below the stack's end, as after a call.
        let mut moment = Moment { at: first, part: USER_CODE.into(), flags: 0x202, stack: (stack & !15) - 8, stack_part: USER_DATA.into(), ..Default::default() };
        moment.registers[9] = gift;
        moment.registers[12] = gift; // some programs look for it in "rcx"
        loop {
            self.last = self.last.wrapping_add(1).max(1);
            if !self.threads.contains_key(&self.last) {
                break;
            }
        }
        p.threads.set(p.threads.get() + 1);
        self.threads.insert(self.last, Thread { program: p.clone(), moment, fpu: Box::new(Fpu::new()), home: usize::MAX, own, helper: 0, pause: None });
        self.ready.push_back(self.last);
        Ok(self.last.into())
    }

    /// An event that the kernel sets when a device interrupts. Also gives the interrupt's number.
    pub fn interrupt(&mut self) -> Answer<(Rc<Event>, usize)> {
        let at = self.events.iter().position(|e| e.strong_count() == 0).unwrap_or(self.events.len());
        if at >= cpu::MOST_DEVICES {
            return Err(error::MEMORY);
        }
        let event = Rc::new(Event::default());
        if at == self.events.len() {
            self.events.push(Weak::new());
        }
        self.events[at] = Rc::downgrade(&event);
        Ok((event, cpu::DEVICES + at))
    }

    /// The current thread does not go on now.
    pub fn pause(&mut self, why: Pause, until: u64) {
        let id = self.current();
        let Some(t) = self.threads.get_mut(&id) else { return };
        match why {
            Pause::Again => t.moment.at -= 2, // back to the call
            Pause::On(_) => t.moment.registers[14] = error::TIME as u64,
        }
        t.pause = Some((why, until));
    }

    /// From now on, this program does not run, or it goes on. What happens to it in the meantime waits.
    pub fn hold(&mut self, p: &Rc<Program>, yes: bool) {
        if p.held.replace(yes) == yes {
            return;
        }
        self.alone(p);
        let of_it = |t: &Thread| Rc::ptr_eq(&t.program, p);
        self.ready.retain(|id| self.threads.get(id).is_some_and(|t| !of_it(t)));
        if !yes {
            self.ready.extend(self.threads.iter().filter(|(_, t)| of_it(t) && t.pause.is_none()).map(|(id, _)| *id));
        }
    }

    /// Wakes threads that sleep on this place.
    pub fn wake(&mut self, place: u64, most: u64) -> u64 {
        let mut count = 0;
        for (id, t) in &mut self.threads {
            if count < most && matches!(t.pause, Some((Pause::On(at), _)) if at == place) {
                t.pause = None;
                t.moment.registers[14] = 0;
                self.ready.push_back(*id);
                count += 1;
            }
        }
        count
    }

    pub fn end_thread(&mut self, id: u32) {
        let Some(t) = self.threads.remove(&id) else { return };
        t.program.threads.set(t.program.threads.get() - 1);
        t.program.limit.give(1);
        if t.program.threads.get() == 0 {
            self.end(&t.program, Ended { why: why::DONE, ..Default::default() });
        }
    }

    /// The program is over, and with it all that it made, and what those made. Else one that stands still, and
    /// that nobody knows any more, would keep its memory for ever.
    pub fn end(&mut self, p: &Rc<Program>, how: Ended) {
        self.end_one(p, how);
        let below: Vec<_> = self.threads.values().map(|t| &t.program).filter(|q| q.limit.is_over()).cloned().collect();
        for one in below {
            self.end_one(&one, Ended { why: why::STOPPED, ..Default::default() });
        }
    }

    fn end_one(&mut self, p: &Rc<Program>, how: Ended) {
        if p.ended.get().why != 0 {
            return;
        }
        // Its tables go away now, so nobody may use them.
        self.alone(p);
        self.no_tables();
        self.threads.retain(|_, t| !Rc::ptr_eq(&t.program, p));
        p.limit.give(p.threads.take());
        p.end(how);
        if self.first.as_ref().is_some_and(|first| Rc::ptr_eq(first, p)) {
            if how.why == why::DONE && how.code == AGAIN {
                say!("the first program is done: I start again");
                leave(ResetType::COLD);
            }
            if how.why == why::DONE && how.code == 0 {
                say!("the first program is done: I turn off");
                leave(ResetType::SHUTDOWN);
            }
            broken(format_args!("the first program ended: {how:x?}"));
        }
    }

    fn fault(&mut self, m: &Moment) {
        let Some(p) = self.threads.get(&self.current()).map(|t| t.program.clone()) else { return };
        let mut how = Ended { why: why::FAULT, code: m.number, at: m.at, wanted: 0 };
        if m.number == 14 {
            how.wanted = cpu::wanted();
            let need = right::READ | if m.error & 2 != 0 { right::WRITE } else { 0 } | if m.error & 16 != 0 { right::RUN } else { 0 };
            match p.place(how.wanted, need) {
                Ok(_) => return, // now the page is there
                Err(Missing::Memory) => how.why = why::MEMORY,
                Err(Missing::Address) => {}
            }
        }
        say!("{} made a mistake: {how:x?}", p.name);
        self.end(&p, how);
    }

    /// This processor uses only the kernel's own tables.
    fn no_tables(&mut self) {
        self.me().root = memory::root();
        cpu::use_tables(memory::root());
    }

    /// Runs the next thread. It comes back only when there is none.
    fn go_on(&mut self) {
        let me = cpu::number();
        self.me().idle = false;
        loop {
            // A driver goes on at once, before all others.
            let before = woken();
            cpu::devices(|n| {
                if let Some(e) = self.events.get(n).and_then(Weak::upgrade) {
                    e.set(true);
                }
            });
            for id in woken() {
                if let Some(t) = self.threads.get_mut(&id)
                    && matches!(t.pause, Some((Pause::Again, _)))
                {
                    t.pause = None;
                    self.ready.push_front(id);
                    self.processors[me].turn_over = true;
                }
            }
            for id in before {
                if let Some(t) = self.threads.get_mut(&id)
                    && matches!(t.pause, Some((Pause::Again, _)))
                {
                    t.pause = None;
                    self.ready.push_back(id);
                }
            }
            let mut next = NEVER;
            if self.processors[me].turn_over || self.ready.is_empty() {
                let now = nanos();
                for (id, t) in &mut self.threads {
                    match t.pause {
                        Some((_, until)) if until <= now => {
                            t.pause = None;
                            self.ready.push_back(*id);
                        }
                        Some((_, until)) => next = next.min(until),
                        None => {}
                    }
                }
                if kernel::button() {
                    match self.button.upgrade().filter(|e| !e.is_set()) {
                        Some(e) => {
                            e.set(true);
                            continue; // somebody has to wake up now
                        }
                        None => {
                            say!("the power button: I turn off");
                            leave(ResetType::SHUTDOWN);
                        }
                    }
                }
            }
            let runs = |s: &System, id: &u32| s.threads.get(id).is_some_and(|t| t.pause.is_none() && !t.program.held.get());
            if !self.me().turn_over && runs(self, &self.current()) {
                self.go(false);
            }
            let old = take(&mut self.me().current);
            if runs(self, &old) {
                self.ready.push_back(old);
            }
            if let Some(t) = self.threads.get_mut(&old) {
                t.fpu.save(); // perhaps it goes on on another processor
            }
            while let Some(id) = self.ready.pop_front() {
                if runs(self, &id) && self.processors.iter().all(|p| p.current != id) {
                    self.me().current = id;
                    self.go(true);
                }
            }
            self.no_tables();
            (self.me().idle, self.me().turn_over) = (true, true);
            return wake_at(next);
        }
    }

    /// Goes on with the current thread. `new`: its turn begins now.
    fn go(&mut self, new: bool) -> ! {
        let me = cpu::number();
        let p = &mut self.processors[me];
        p.turn_over = false;
        let Some(t) = self.threads.get_mut(&p.current) else { cpu::stop() };
        if p.loaded != p.current || t.home != me {
            t.fpu.load();
            cpu::own_data(t.own);
            (p.loaded, t.home) = (p.current, me);
        }
        if new {
            let next = self.threads.values().filter_map(|t| t.pause.as_ref().map(|(_, until)| *until)).min().unwrap_or(NEVER);
            wake_at(next.min(nanos() + TURN));
        }
        // Somebody who sleeps can take the next one. It looks itself if there are even more.
        if !self.ready.is_empty()
            && let Some(n) = self.processors.iter().position(|p| p.idle)
        {
            self.processors[n].idle = false;
            cpu::interrupt(n);
        }
        let p = &mut self.processors[me];
        let Some(t) = self.threads.get(&p.current) else { cpu::stop() };
        let root = t.program.root().unwrap_or(memory::root());
        if memory::changed() | (root != p.root) {
            p.root = root;
            cpu::use_tables(root);
        }
        p.since = nanos();
        // After this, others may change the list, so we take a copy with us.
        let moment = t.moment;
        INSIDE[me].store(false, Ordering::SeqCst);
        unlock();
        cpu::go(&moment)
    }
}
