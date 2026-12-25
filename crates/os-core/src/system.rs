//! Who runs now, and who is next. All programs take turns on one processor. The kernel itself never
//! waits: it does what a program asked for, and then goes on with this program or with another.
use crate::cpu::{self, Alone, CALL, Fpu, Moment, USER_CODE, USER_DATA};
use crate::kernel::{self, broken, leave, nanos, say, wake_at};
use crate::programs::{Answer, Event, Handle, Limit, Memory, Message, Missing, Pause, Program, Side, Thing, Thread, woken};
use crate::{calls, memory};
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::{Rc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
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
    pub current: u32,
    /// Whose decimal numbers are in the processor.
    loaded: u32,
    /// Which tables it uses.
    root: u64,
    last: u32,
    /// When the current thread went on.
    since: u64,
    /// The timer has ended a turn.
    turn_over: bool,
    first: Option<Rc<Program>>,
    /// Who hears of the interrupts of devices.
    events: Vec<Weak<Event>>,
    /// And of the power button.
    pub button: Weak<Event>,
}

static SYSTEM: Alone<UnsafeCell<Option<System>>> = Alone(UnsafeCell::new(None));

/// Starts the first program.
pub fn begin(files: &[u8], files_at: u64) -> ! {
    // SAFETY: only here and in `from_program`, and those never run at the same time.
    let s = unsafe { &mut *SYSTEM.0.get() }.insert(System {
        threads: BTreeMap::new(),
        ready: VecDeque::new(),
        current: 0,
        loaded: 0,
        root: memory::root(),
        last: 0,
        since: 0,
        turn_over: false,
        first: None,
        events: Vec::new(),
        button: Weak::new(),
    });
    if let Err(e) = archive::file(files, "init").ok_or("it is not there").and_then(|file| s.first(file, files, files_at)) {
        broken(format_args!("I can't start the first program: {e}"));
    }
    say!("ready");
    s.go_on()
}

/// A program was interrupted, made a mistake or wants something.
pub fn from_program(m: &Moment) -> ! {
    // SAFETY: see `begin`.
    let Some(s) = (unsafe { &mut *SYSTEM.0.get() }) else { cpu::stop() };
    let Some(thread) = s.threads.get_mut(&s.current) else { cpu::stop() };
    thread.moment = *m;
    let ran = &thread.program.ran;
    ran.set(ran.get() + nanos().saturating_sub(s.since));
    match m.number {
        CALL if to_helper(thread) => {}
        CALL => {
            if let Some(answer) = calls::run(s)
                && let Some(thread) = s.threads.get_mut(&s.current)
            {
                thread.moment.registers[14] = answer.unwrap_or_else(|e| e as u64);
            }
        }
        ..32 => s.fault(m),
        n if n >= cpu::DEVICES as u64 => {} // `go_on` looks
        _ => s.turn_over = true,
    }
    s.go_on()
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
        self.threads.insert(self.last, Thread { program: p.clone(), moment, fpu: Box::new(Fpu::new()), own, helper: 0, pause: None });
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
        let Some(t) = self.threads.get_mut(&self.current) else { return };
        match why {
            Pause::Again => t.moment.at -= 2, // back to the call, which has two bytes
            Pause::On(_) => t.moment.registers[14] = error::TIME as u64,
        }
        t.pause = Some((why, until));
    }

    /// From now on, this program does not run, or it goes on. What happens to it in the meantime waits.
    pub fn hold(&mut self, p: &Rc<Program>, yes: bool) {
        if p.held.replace(yes) == yes {
            return;
        }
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
        if self.loaded == id {
            self.loaded = 0;
        }
        t.program.threads.set(t.program.threads.get() - 1);
        t.program.limit.give(1);
        if t.program.threads.get() == 0 {
            self.end(&t.program, Ended { why: why::DONE, ..Default::default() });
        }
    }

    pub fn end(&mut self, p: &Rc<Program>, how: Ended) {
        if p.ended.get().why != 0 {
            return;
        }
        // Its tables go away now, so nobody may use them.
        self.root = memory::root();
        cpu::use_tables(self.root);
        let loaded = self.loaded;
        self.threads.retain(|id, t| {
            let stays = !Rc::ptr_eq(&t.program, p);
            if !stays && *id == loaded {
                self.loaded = 0;
            }
            stays
        });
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
        let Some(p) = self.threads.get(&self.current).map(|t| t.program.clone()) else { return };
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

    /// Runs the next thread. Without one, the processor sleeps.
    fn go_on(&mut self) -> ! {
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
                    self.turn_over = true;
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
            if self.turn_over || self.ready.is_empty() {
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
            if !self.turn_over && runs(self, &self.current) {
                self.go(false);
            }
            if runs(self, &self.current) {
                self.ready.push_back(self.current);
            }
            self.current = 0;
            while let Some(id) = self.ready.pop_front() {
                if runs(self, &id) {
                    self.current = id;
                    self.go(true);
                }
            }
            wake_at(next);
            cpu::sleep();
            self.turn_over = true;
        }
    }

    /// Goes on with the current thread. `new`: its turn begins now.
    fn go(&mut self, new: bool) -> ! {
        self.turn_over = false;
        if self.loaded != self.current {
            if let Some(old) = self.threads.get_mut(&self.loaded) {
                old.fpu.save();
            }
            if let Some(t) = self.threads.get(&self.current) {
                t.fpu.load();
                cpu::own_data(t.own);
            }
            self.loaded = self.current;
        }
        if new {
            let next = self.threads.values().filter_map(|t| t.pause.as_ref().map(|(_, until)| *until)).min().unwrap_or(NEVER);
            wake_at(next.min(nanos() + TURN));
        }
        let Some(t) = self.threads.get(&self.current) else { cpu::stop() };
        let root = t.program.root().unwrap_or(memory::root());
        if memory::changed() | (root != self.root) {
            self.root = root;
            cpu::use_tables(root);
        }
        self.since = nanos();
        cpu::go(&t.moment)
    }
}
