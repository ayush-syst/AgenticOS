//! What programs ask for. See `abi`.
use crate::cpu::{self, in8, in16, in32, out8, out16, out32};
use crate::kernel::{self, nanos, say};
use crate::start::ALL;
use crate::memory;
use crate::programs::{Answer, Event, Handle, Memory, Message, Pause, Program, Side, Thing};
use crate::system::System;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ptr::copy_nonoverlapping;
use os_core::abi::{BUTTON, END, Ended, GIFTS, MESSAGE, MESSAGE_LINE, MOST_WAITS, Wait, call, error, may_be, news, right, why};
use os_core::maps::DEVICE;
use os_core::pages::PAGE;

/// Something with only numbers in it, as bytes.
fn bytes<T: Copy>(of: &[T]) -> &[u8] {
    // SAFETY: only used for the types of `abi`, which are only numbers, without gaps.
    unsafe { core::slice::from_raw_parts(of.as_ptr().cast(), size_of_val(of)) }
}

fn bytes_mut<T: Copy>(of: &mut [T]) -> &mut [u8] {
    // SAFETY: the same, and all bytes are good numbers.
    unsafe { core::slice::from_raw_parts_mut(of.as_mut_ptr().cast(), size_of_val(of)) }
}

/// What the program has under this number, if the rights are enough.
fn thing(p: &Program, number: u64, need: u32) -> Answer<Thing> {
    let mut all = p.handles.borrow_mut();
    let h = all.get(number)?;
    if h.rights & need == need { Ok(h.thing.clone()) } else { Err(error::RIGHT) }
}

fn program(me: &Rc<Program>, number: u64) -> Answer<Rc<Program>> {
    if number == 0 {
        return Ok(me.clone());
    }
    match thing(me, number, right::WRITE)? {
        Thing::Program(p) => Ok(p),
        _ => Err(error::HANDLE),
    }
}

fn channel(me: &Program, number: u64, need: u32) -> Answer<Rc<Side>> {
    match thing(me, number, need)? {
        Thing::Channel(c) => Ok(c),
        _ => Err(error::HANDLE),
    }
}

fn enough() -> Answer<()> {
    if memory::enough() { Ok(()) } else { Err(error::MEMORY) }
}

fn add(me: &Program, thing: Thing) -> Answer {
    enough()?;
    let mut all = me.handles.borrow_mut();
    all.room(1, &me.limit)?;
    Ok(all.add(Handle::new(thing)).into())
}

/// Takes handles away from a program, to give them to somebody else. All of them, or none.
fn gifts(me: &Program, numbers: &[u32]) -> Answer<Vec<Handle>> {
    let mut all = me.handles.borrow_mut();
    for (n, number) in numbers.iter().enumerate() {
        if all.get(u64::from(*number))?.rights & right::GIVE == 0 {
            return Err(error::RIGHT);
        }
        if numbers[..n].contains(number) {
            return Err(error::HANDLE);
        }
    }
    numbers.iter().map(|n| all.remove(u64::from(*n))).collect()
}

/// `None`: the thread sleeps, or it is gone.
pub fn run(s: &mut System) -> Option<Answer> {
    let id = s.current();
    let thread = s.threads.get(&id)?;
    let me = thread.program.clone();
    let r = &thread.moment.registers;
    let (what, a, b, c, d, e, f) = (r[14], r[9], r[10], r[11], r[5], r[7], r[6]);
    Some(match what {
        call::END => {
            s.end(&me, Ended { why: why::DONE, code: a, ..Default::default() });
            return None;
        }
        call::END_THREAD => {
            if a != 0 && a.is_multiple_of(4) && me.write(a, &[0; 4]).is_ok()
                && let Ok(place) = me.place(a, right::READ)
            {
                s.wake(place, u64::MAX);
            }
            s.end_thread(id);
            return None;
        }
        call::WAIT => match wait(s, &me, a, b, c) {
            Ok(None) => return None,
            Ok(Some(n)) => Ok(n),
            Err(e) => Err(e),
        },
        call::SLEEP_ON => match sleep_on(s, &me, a, b as u32, c) {
            Ok(()) => return None,
            Err(e) => Err(e),
        },
        call::WAKE => me.place(a, right::READ).map_err(|_| error::ADDRESS).map(|place| s.wake(place, b)),
        call::START => start(s, &me, a, b, c, d),
        call::THREAD => if a < END && b < END && c < END && d < END { s.thread(&me, a, b, c, d) } else { Err(error::ADDRESS) },
        call::INTERRUPT => interrupt(s, &me, a, b, c),
        // Whoever has a part of the memory at hand must let it go first, also on another processor.
        call::UNMAP => program(&me, a).and_then(|p| {
            s.alone(&p);
            p.change(b, c, None).map(|()| 0)
        }),
        call::PROTECT => program(&me, a).and_then(|p| {
            s.alone(&p);
            protect(&p, b, c, d)
        }),
        call::PROCESSORS => Ok(s.processors()),
        call::STOP => program(&me, a).map(|p| {
            s.end(&p, Ended { why: why::STOPPED, ..Default::default() });
            0
        }),
        call::HOLD => program(&me, a).and_then(|p| {
            if Rc::ptr_eq(&p, &me) {
                return Err(error::VALUE); // nobody could let it go on
            }
            s.hold(&p, b != 0);
            Ok(0)
        }),
        call::OWN_DATA if a < END => {
            let thread = s.threads.get_mut(&id)?;
            thread.own = a;
            crate::cpu::own_data(a);
            Ok(0)
        }
        call::HELPER => match a.checked_add(b) {
            Some(end) if end <= END && c < END => {
                me.helper.set(Some((a..end, c)));
                Ok(0)
            }
            _ => Err(error::ADDRESS),
        },
        call::HELPER_STACK if a < END => {
            s.threads.get_mut(&id)?.helper = a;
            Ok(0)
        }
        _ => simple(&me, what, [a, b, c, d, e, f]),
    })
}

/// The calls that change only what this program has.
fn simple(me: &Rc<Program>, what: u64, [a, b, c, d, e, f]: [u64; 6]) -> Answer {
    match what {
        call::CLOSE => {
            let old = me.handles.borrow_mut().remove(a)?;
            drop(old);
            Ok(0)
        }
        call::COPY => {
            enough()?;
            let mut all = me.handles.borrow_mut();
            let h = all.get(a)?.clone();
            if h.rights & right::COPY == 0 || u64::from(h.rights) & b != b {
                return Err(error::RIGHT);
            }
            all.room(1, &me.limit)?;
            Ok(all.add(Handle { rights: b as u32, ..h }).into())
        }
        call::MEMORY => {
            if a == 0 || a > END {
                return Err(error::VALUE);
            }
            add(me, Thing::Memory(Memory::new(a, &me.limit)))
        }
        call::MAP => {
            enough()?;
            may_be(u32::try_from(f).map_err(|_| error::VALUE)?)?;
            let Thing::Memory(m) = thing(me, b, f as u32)? else { return Err(error::HANDLE) };
            let most = me.handles.borrow_mut().get(b)?.rights;
            program(me, a)?.put(&m, c, d, e, f as u32, most)
        }
        call::CHANNEL => {
            enough()?;
            me.handles.borrow_mut().room(2, &me.limit)?;
            let both = Side::pair(&me.limit)?.map(|side| me.handles.borrow_mut().add(Handle::new(Thing::Channel(side))));
            me.write(a, bytes(&both)).map(|()| 0)
        }
        call::SEND => {
            let to = channel(me, a, right::WRITE)?;
            if c > MESSAGE as u64 || e > GIFTS as u64 {
                return Err(error::VALUE);
            }
            enough()?;
            to.may_send()?;
            let (mut text, mut numbers) = (vec![0; c as usize], vec![0u32; e as usize]);
            me.read(b, &mut text)?;
            me.read(d, bytes_mut(&mut numbers))?;
            let handles = gifts(me, &numbers)?;
            to.send(Message { bytes: text, handles }).map(|()| 0).map_err(|(e, m)| {
                // It did not go, so the handles are still ours, under the same numbers.
                me.handles.borrow_mut().again(&numbers, m.handles);
                e
            })
        }
        call::RECEIVE => {
            let from = channel(me, a, right::READ)?;
            let (size, count) = from.next()?;
            me.write(f, bytes(&[size as u64, count as u64]))?;
            if size as u64 > c || count as u64 > e {
                return Err(error::SMALL);
            }
            me.handles.borrow_mut().room(count, &me.limit)?;
            // First see if all fits. A message that comes out must not get lost.
            me.write(d, bytes(&vec![0u32; count]))?;
            me.write(b, &vec![0; size])?;
            let Some(m) = from.receive() else { return Err(error::EMPTY) };
            me.write(b, &m.bytes)?;
            let numbers: Vec<u32> = m.handles.into_iter().map(|h| me.handles.borrow_mut().add(h)).collect();
            me.write(d, bytes(&numbers)).map(|()| 0)
        }
        call::PROGRAM => {
            enough()?;
            let mut name = vec![0; b.min(64) as usize];
            me.read(a, &mut name)?;
            let pages = usize::try_from(c / PAGE as u64).unwrap_or(usize::MAX);
            // The kernel prints the name, so it must not begin a new line.
            let name = String::from_utf8_lossy(&name).replace(|c: char| c.is_control(), " ");
            add(me, Thing::Program(Program::new(name, pages, &me.limit)?))
        }
        call::NOW => Ok(nanos()),
        call::SAY => {
            let Thing::Log = thing(me, a, right::WRITE)? else { return Err(error::HANDLE) };
            let mut text = vec![0; c.min(4096) as usize];
            me.read(b, &mut text)?;
            // One program must not look like another one, or like the kernel.
            for line in String::from_utf8_lossy(&text).lines() {
                say!("{}: {}", me.name, line.replace(|c: char| c.is_control(), " "));
            }
            Ok(0)
        }
        call::EVENT => add(me, Thing::Event(Rc::new(Event::default()))),
        call::SET => match thing(me, a, right::WRITE)? {
            Thing::Event(e) => {
                e.set(b != 0);
                Ok(0)
            }
            _ => Err(error::HANDLE),
        },
        call::ENDED => match thing(me, a, right::READ)? {
            Thing::Program(p) => me.write(b, bytes(&[p.ended.get()])).map(|()| 0),
            _ => Err(error::HANDLE),
        },
        call::FREE => match thing(me, a, right::READ)? {
            #[cfg(feature = "tries")]
            Thing::Log if b != 0 => me.write(b, bytes(&memory::kept())).map(|()| 0),
            Thing::Log => Ok(memory::free() as u64),
            _ => Err(error::HANDLE),
        },
        call::SIZE => match thing(me, a, right::READ)? {
            Thing::Memory(m) => Ok(m.size),
            _ => Err(error::HANDLE),
        },
        call::RAN => match thing(me, a, right::READ)? {
            Thing::Program(p) => Ok(p.ran.get()),
            _ => Err(error::HANDLE),
        },
        call::PORTS => {
            machine(me, a)?;
            let (Ok(first), Ok(count)) = (u16::try_from(b), u16::try_from(c)) else { return Err(error::VALUE) };
            if count == 0 || first.checked_add(count - 1).is_none() {
                return Err(error::VALUE);
            }
            add(me, Thing::Ports(first, count))
        }
        call::IN => {
            let port = port(me, a, b, c, right::READ)?;
            // SAFETY: whoever has the machine has allowed these ports to this program.
            Ok(unsafe {
                match c {
                    1 => in8(port).into(),
                    2 => in16(port).into(),
                    _ => in32(port).into(),
                }
            })
        }
        call::OUT => {
            let port = port(me, a, b, c, right::WRITE)?;
            // SAFETY: the same.
            unsafe {
                match c {
                    1 => out8(port, d as u8),
                    2 => out16(port, d as u16),
                    _ => out32(port, d as u32),
                }
            }
            Ok(0)
        }
        call::DEVICE => {
            machine(me, a)?;
            let page = PAGE as u64;
            let end = b.checked_add(c).filter(|_| c != 0 && c <= 1 << 32).ok_or(error::VALUE)?;
            // Normal memory has an owner already, and two chips are the kernel's own.
            if !b.is_multiple_of(page) || end > 1 << 52 || (b..end).step_by(PAGE).any(|at| kernel::ours(at) || memory::is_memory(at)) {
                return Err(error::VALUE);
            }
            add(me, Thing::Memory(Memory::fixed(b, c, DEVICE)))
        }
        call::LISTS => {
            machine(me, a)?;
            enough()?;
            let all = kernel::code().collect::<Vec<_>>().concat();
            if all.is_empty() {
                return Err(error::EMPTY);
            }
            let memory = Memory::new(all.len() as u64, &me.limit);
            for (n, part) in all.chunks(PAGE).enumerate() {
                let place = memory.page(n as u64).ok_or(error::MEMORY)?;
                // SAFETY: the page is new, only ours, and `part` is not larger.
                unsafe { copy_nonoverlapping(part.as_ptr(), (ALL + place) as *mut u8, part.len()) };
            }
            add(me, Thing::Memory(memory))
        }
        call::SHARED => {
            machine(me, a)?;
            if b == 0 || b > 64 << 20 {
                return Err(error::VALUE);
            }
            enough()?;
            let (memory, place) = Memory::row(b, &me.limit)?;
            me.write(c, bytes(&[place]))?;
            add(me, Thing::Memory(memory))
        }
        _ => Err(error::CALL),
    }
}

fn machine(me: &Program, number: u64) -> Answer<()> {
    match thing(me, number, right::WRITE)? {
        Thing::Machine => Ok(()),
        _ => Err(error::HANDLE),
    }
}

/// The real number of a port, if all `size` bytes of it are this program's.
fn port(me: &Program, number: u64, at: u64, size: u64, need: u32) -> Answer<u16> {
    let Thing::Ports(first, count) = thing(me, number, need)? else { return Err(error::HANDLE) };
    if ![1, 2, 4].contains(&size) || at.checked_add(size).is_none_or(|end| end > count.into()) {
        return Err(error::VALUE);
    }
    Ok(first + at as u16)
}

fn interrupt(s: &mut System, me: &Program, number: u64, line: u64, to: u64) -> Answer {
    machine(me, number)?;
    enough()?;
    if line == BUTTON {
        let event = Rc::new(Event::default());
        s.button = Rc::downgrade(&event);
        return add(me, Thing::Event(event));
    }
    let (event, vector) = s.interrupt()?;
    if line == MESSAGE_LINE {
        // To this processor, and with this number.
        me.write(to, bytes(&[0xFEE0_0000 | u64::from(cpu::me()) << 12, vector as u64]))?;
    } else if !kernel::connect(line as usize, vector as u8) {
        return Err(error::VALUE);
    }
    add(me, Thing::Event(event))
}

fn protect(p: &Program, from: u64, size: u64, rights: u64) -> Answer {
    let rights = u32::try_from(rights).map_err(|_| error::VALUE)?;
    may_be(rights)?;
    p.change(from, size, Some(rights)).map(|()| 0)
}

/// `None`: nothing is true yet, so the thread sleeps and asks again later.
fn wait(s: &mut System, me: &Program, list: u64, count: u64, until: u64) -> Answer<Option<u64>> {
    if count > MOST_WAITS {
        return Err(error::VALUE);
    }
    let mut all = vec![Wait::default(); count as usize];
    me.read(list, bytes_mut(&mut all))?;
    let mut things = vec![];
    let mut hits = 0;
    for w in &mut all {
        let t = thing(me, w.handle.into(), right::READ)?;
        w.got = t.news() & (w.want | news::CLOSED | news::ENDED);
        hits += u64::from(w.got != 0);
        things.push(t);
    }
    if hits == 0 && until > nanos() {
        for t in &things {
            if let Some(w) = t.waiting() {
                w.add(s.current(), |id| s.threads.contains_key(&id));
            }
        }
        s.pause(Pause::Again, until);
        return Ok(None);
    }
    me.write(list, bytes(&all))?;
    if hits == 0 { Err(error::TIME) } else { Ok(Some(hits)) }
}

fn sleep_on(s: &mut System, me: &Program, address: u64, value: u32, until: u64) -> Answer<()> {
    if !address.is_multiple_of(4) {
        return Err(error::VALUE);
    }
    let mut now = [0u32];
    me.read(address, bytes_mut(&mut now))?;
    if now[0] != value {
        return Err(error::CHANGED);
    }
    let place = me.place(address, right::READ).map_err(|_| error::ADDRESS)?;
    s.pause(Pause::On(place), until);
    Ok(())
}

fn start(s: &mut System, me: &Rc<Program>, number: u64, first: u64, stack: u64, gift: u64) -> Answer {
    let p = program(me, number)?;
    if number == 0 || p.threads.get() > 0 || p.limit.is_over() {
        return Err(error::VALUE);
    }
    if first >= END || stack >= END {
        return Err(error::ADDRESS);
    }
    let there = if gift == 0 {
        0
    } else {
        let one = gifts(me, &[gift as u32])?.pop().ok_or(error::HANDLE)?;
        p.handles.borrow_mut().add(one)
    };
    s.thread(&p, first, stack, there.into(), 0).inspect_err(|_| {
        // It did not start, so the handle is still ours.
        if let Ok(one) = p.handles.borrow_mut().remove(there.into()) {
            me.handles.borrow_mut().again(&[gift as u32], vec![one]);
        }
    })
}
