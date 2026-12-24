//! Tries everything that SPEC.md promises for programs (Phase 2, milestone 2), and also what no
//! program should do. It is the first program of an image that is only for tests. It starts itself
//! again and again, each time with another role.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::arch::asm;
use core::hint::black_box;
use os_core::abi::{self, Ended, GIFTS, MESSAGE, Wait, call, error, news, right, why};
use os_core::pages::PAGE;
use os_program::{Answer, Handle, ask, channel, end, ended, log, log_to, look, map, memory, now, receive, say, send, sleep, start, wait};

const MB: usize = 1 << 20;

/// A call with numbers only.
fn raw(what: u64, with: &[u64]) -> Answer {
    let mut all = [0; 6];
    all[..with.len()].copy_from_slice(with);
    // SAFETY: the kernel has to refuse what is wrong. That is what we try.
    unsafe { ask(what, all) }
}

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    if !m.bytes.is_empty() {
        return role(core::str::from_utf8(&m.bytes).unwrap_or_default(), &from, m.handles);
    }
    let files = m.handles.remove(0);
    FILES.store(files.0, core::sync::atomic::Ordering::Relaxed);
    let size = raw(call::SIZE, &[files.0.into()]).unwrap() as usize;
    let at = map(&files, size, right::READ).unwrap();
    // SAFETY: the kernel put the files there, and nobody can change them.
    let files = unsafe { core::slice::from_raw_parts(at, size) };
    let me = os_core::archive::file(files, "init").unwrap();
    type Try = (&'static str, fn(&[u8]));
    let all: &[Try] = &[
        ("walls", walls),
        ("own addresses", own_addresses),
        ("handles", handles),
        ("messages", messages),
        ("waiting", waiting),
        ("an endless loop", endless),
        ("too much memory", too_much),
        ("things that cost the kernel", costs),
        ("rights of memory", rights_of_memory),
        ("wrong calls", wrong_calls),
        ("threads and decimal numbers", threads),
        ("all memory comes back", all_comes_back),
    ];
    for (name, test) in all {
        test(me);
        say!("TEST {name}: ok");
    }
    say!("PROGRAMS: all passed");
}

os_program::program!(begin);

/// The handle of all files, for a role that starts others.
static FILES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Uses the next page of this memory, and says if that worked.
fn touch(at: u64) -> bool {
    raw(call::WAKE, &[at, 0]).is_ok()
}

/// Sleeps for ever, and needs no stack.
extern "efiapi" fn rests() -> ! {
    // SAFETY: it only waits, for nothing.
    unsafe { asm!("mov eax, 11", "xor edi, edi", "xor esi, esi", "mov rdx, -1", "syscall", "ud2", options(noreturn)) }
}

/// Starts this program again with a role. Gives the program and our side of its channel.
fn child(me: &[u8], role: &str, limit: usize, mut more: Vec<Handle>) -> (Handle, Handle) {
    let [here, there] = channel().unwrap();
    let log = Handle(log());
    more.insert(0, log.copy(right::ALL).unwrap());
    log.into_number();
    send(&here, role.as_bytes(), more).unwrap();
    (start(role, me, limit, there).unwrap(), here)
}

fn how(me: &[u8], role: &str) -> Ended {
    let (p, _side) = child(me, role, 8 * MB, vec![]);
    ended(&p).unwrap()
}

static CONSTANT: [u8; 4] = [0xC3; 4];
static mut DATA: [u8; 4] = [0xC3; 4];

fn role(role: &str, from: &Handle, mut given: Vec<Handle>) {
    let write = |at: u64| unsafe { (at as *mut u8).write_volatile(1) };
    let run = |at: u64| unsafe { core::mem::transmute::<u64, extern "C" fn()>(at)() };
    // SAFETY: most of this is wrong on purpose.
    unsafe {
        match role {
            "read the kernel" => _ = black_box((0xFFFF_8000_0010_0000 as *const u8).read_volatile()),
            "read the kernel's code" => _ = black_box((0xFFFF_FFFF_8000_1000 as *const u8).read_volatile()),
            "write to the kernel" => write(0xFFFF_FFFF_8000_1000),
            "write to code" => write(begin as *const () as u64),
            "write to a constant" => write(&raw const CONSTANT as u64),
            "run data" => run(&raw const DATA as u64),
            "read nothing" => _ = black_box((black_box(16) as *const u8).read_volatile()),
            "a strange address" => _ = black_box((black_box(0x8000_0000_0000_0000u64) as *const u8).read_volatile()),
            "use a port" => asm!("out dx, al", in("dx") 0x3F8, in("al") b'X'),
            "stop the processor" => asm!("hlt"),
            "no interrupts" => asm!("cli"),
            "other tables" => asm!("mov cr3, {}", in(reg) 0u64),
            "a command that does not exist" => asm!("ud2"),
            "divide by zero" => asm!("div {}", in(reg) 0u64, inout("rax") 1u64 => _, inout("rdx") 0u64 => _),
            "a kernel interrupt" => asm!("int 32"),
            "interrupt for debugging" => asm!("int3"),
            "a stack that is nowhere" => asm!("mov rsp, 16", "push rax"),
            "a call without a stack" => asm!("mov rsp, 0xFFFF800000100000", "mov eax, 17", "syscall", "mov eax, 0", "mov edi, 7", "syscall"),
            "the last address" => {
                // The command after "syscall" would be at an address that does not exist.
                let m = memory(PAGE).unwrap();
                assert_eq!(raw(call::MAP, &[0, m.0.into(), 0, 0x7FFF_FFFF_F000, PAGE as u64, 7]), Err(error::ADDRESS));
                end(7)
            }
            "too much stack" => _ = black_box(deeper(1)),
            "end with 7" => end(7),
            "panic" => panic!("on purpose"),
            "loop" => loop {
                core::hint::spin_loop();
            },
            "same address" => {
                // Each one writes its own number to the same address, waits for the others, and looks.
                let n = given.len() as u64;
                static mut MINE: u64 = 0;
                (&raw mut MINE).write_volatile(n);
                send(from, &(&raw const MINE as u64).to_le_bytes(), vec![]).unwrap();
                receive(from).unwrap();
                end((&raw const MINE).read_volatile())
            }
            "echo" => {
                while let Ok(m) = receive(from) {
                    send(from, &m.bytes, m.handles).unwrap();
                }
            }
            "take memory" => {
                let m = memory(64 * MB).unwrap();
                let at = map(&m, 64 * MB, right::READ | right::WRITE).unwrap();
                for page in 0..=usize::MAX {
                    at.add(page * PAGE).write_volatile(1);
                }
            }
            "ask for memory" => {
                let all: Vec<_> = (0..100_000).map_while(|_| memory(PAGE).ok()).collect();
                end(u64::from(all.len() > 4000 && all.len() < 4100))
            }
            "nest channels" => {
                // Each channel lies in the next one. Then all of it goes away at once.
                let mut inner = channel().unwrap();
                let mut count = 0u64;
                loop {
                    let Ok(outer) = channel() else { break };
                    let [a, b] = inner;
                    if send(&outer[0], b"", vec![a, b]).is_err() {
                        break;
                    }
                    inner = outer;
                    count += 1;
                }
                end(count)
            }
            "fill channels" => {
                let mut all = vec![];
                while let Ok(both) = channel() {
                    while send(&both[0], &[0; MESSAGE], vec![]).is_ok() {}
                    all.push(both);
                }
                end(all.len() as u64)
            }
            "walk" => {
                // Always only one page, but each time far away. The kernel needs new tables for that.
                for n in 0..100_000u64 {
                    let m = memory(PAGE).unwrap();
                    let at = (1 << 40) + (n << 30);
                    if raw(call::MAP, &[0, m.0.into(), 0, at, PAGE as u64, right::READ.into()]).is_err() || !touch(at) {
                        end(n);
                    }
                    raw(call::UNMAP, &[0, at, PAGE as u64]).unwrap();
                }
            }
            "many threads" => {
                let count = (0..1000).take_while(|_| raw(call::THREAD, &[rests as *const () as u64, 0x1000, 0, 0]).is_ok()).count();
                end(count as u64)
            }
            "count memory" => {
                // The first part goes back, so that there is room for the answer.
                let some = memory(64 * PAGE).unwrap();
                let first = map(&some, 64 * PAGE, right::READ).unwrap();
                assert!((0..64).all(|n| touch((first as usize + n * PAGE) as u64)));
                let m = memory(64 * MB).unwrap();
                let at = map(&m, 64 * MB, right::READ).unwrap() as usize;
                let count = (0..64 * MB / PAGE).take_while(|n| touch((at + n * PAGE) as u64)).count() as u64;
                raw(call::UNMAP, &[0, first as u64, 64 * PAGE as u64]).unwrap();
                drop(some);
                send(from, &count.to_le_bytes(), vec![]).unwrap();
                let _ = receive(from);
            }
            "start another" => {
                let size = raw(call::SIZE, &[given[0].0.into()]).unwrap() as usize;
                let files = core::slice::from_raw_parts(map(&given[0], size, right::READ).unwrap(), size);
                let me = os_core::archive::file(files, "init").unwrap();
                let (_p, side) = child(me, "count memory", 8 * MB, vec![]);
                let count = receive(&side).unwrap().bytes;
                end(u64::from_le_bytes(count.try_into().unwrap()))
            }
            "a ring" => {
                let m = memory(MB).unwrap();
                let at = map(&m, MB, right::READ | right::WRITE).unwrap();
                (0..MB).step_by(PAGE).for_each(|n| at.add(n).write_volatile(1));
                let ([a, b], [c, d]) = (channel().unwrap(), channel().unwrap());
                let copy = b.copy(right::ALL).unwrap();
                let into = |to: &Handle, what: [&Handle; 2]| {
                    let numbers = what.map(|h| h.0);
                    raw(call::SEND, &[to.0.into(), 0, 0, numbers.as_ptr() as u64, 2])
                };
                assert_eq!(into(&a, [&b, &m]), Err(error::HANDLE), "into itself");
                assert_eq!(into(&a, [&copy, &m]), Err(error::HANDLE), "a copy");
                send(&c, b"", vec![copy]).unwrap();
                assert_eq!(into(&a, [&d, &m]), Err(error::HANDLE), "over a detour");
                assert_eq!(into(&c, [&a, &m]), Ok(0), "and this is no ring");
                end(3)
            }
            "a gigantic memory" => {
                let m = memory(1 << 45).unwrap();
                let at = map(&m, 1 << 45, right::READ | right::WRITE).unwrap();
                at.add(1 << 44).write_volatile(1);
                raw(call::PROTECT, &[0, at as u64, 1 << 45, right::READ.into()]).unwrap();
                assert_eq!(at.add(1 << 44).read_volatile(), 1);
                raw(call::UNMAP, &[0, at as u64, 1 << 45]).unwrap();
                end(3)
            }
            "read only" => {
                let m = given.remove(0);
                let at = map(&m, PAGE, right::READ).unwrap();
                assert_eq!(at.read_volatile(), 42);
                assert!(map(&m, PAGE, right::READ | right::WRITE).is_err());
                assert_eq!(raw(call::PROTECT, &[0, at as u64, PAGE as u64, (right::READ | right::WRITE).into()]), Err(error::RIGHT));
                at.write_volatile(1);
            }
            "a bit of everything" => {
                let sides = channel().unwrap();
                let m = memory(MB).unwrap();
                let at = map(&m, MB, right::READ | right::WRITE).unwrap();
                (0..MB).step_by(PAGE).for_each(|n| at.add(n).write_volatile(1));
                send(&sides[0], &vec![1; 10_000], vec![m]).unwrap();
                let _event = raw(call::EVENT, &[]).unwrap();
                black_box(vec![1u8; MB]);
                core::mem::forget(sides);
                write(8); // and it ends in the middle of all this
            }
            other => panic!("I don't know the role {other}"),
        }
    }
    end(0)
}

#[allow(unconditional_recursion)]
fn deeper(n: u64) -> u64 {
    black_box([n; 64]).iter().sum::<u64>() + deeper(black_box(n + 1))
}

fn walls(me: &[u8]) {
    let faults: [(&str, u64); 19] = [
        ("read the kernel", 14),
        ("read the kernel's code", 14),
        ("write to the kernel", 14),
        ("write to code", 14),
        ("write to a constant", 14),
        ("run data", 14),
        ("read nothing", 14),
        ("a strange address", 13),
        ("use a port", 13),
        ("stop the processor", 13),
        ("no interrupts", 13),
        ("other tables", 13),
        ("a command that does not exist", 6),
        ("divide by zero", 0),
        ("a kernel interrupt", 13),
        ("interrupt for debugging", 13),
        ("a stack that is nowhere", 14),
        ("too much stack", 14),
        ("read only", 0), // see `rights_of_memory`
    ];
    for (role, number) in &faults[..18] {
        let end = how(me, role);
        assert_eq!((end.why, end.code), (why::FAULT, *number), "{role}: {end:x?}");
    }
    let end = how(me, "read the kernel");
    assert_eq!(end.wanted, 0xFFFF_8000_0010_0000);
    for (role, code) in [("end with 7", 7), ("panic", 101), ("a call without a stack", 7), ("the last address", 7)] {
        let end = how(me, role);
        assert_eq!((end.why, end.code), (why::DONE, code), "{role}");
    }
}

fn own_addresses(me: &[u8]) {
    let event = || Handle(raw(call::EVENT, &[]).unwrap() as u32);
    let all: Vec<_> = (0..4).map(|n| child(me, "same address", 8 * MB, (0..n).map(|_| event()).collect())).collect();
    let places: Vec<_> = all.iter().map(|(_, side)| receive(side).unwrap().bytes).collect();
    assert!(places.iter().all(|p| *p == places[0]), "all use the same address");
    all.iter().for_each(|(_, side)| send(side, b"now", vec![]).unwrap());
    for (n, (p, _)) in all.iter().enumerate() {
        assert_eq!(ended(p).unwrap().code, n as u64, "and each finds its own number there");
    }
}

fn handles(_: &[u8]) {
    let event = Handle(raw(call::EVENT, &[]).unwrap() as u32);
    // A copy with fewer rights, and never more.
    let looks = event.copy(right::READ | right::COPY).unwrap();
    assert_eq!(raw(call::SET, &[looks.0.into(), 1]), Err(error::RIGHT));
    assert_eq!(looks.copy(right::READ | right::WRITE).unwrap_err(), error::RIGHT);
    assert_eq!(looks.copy(1 << 20).unwrap_err(), error::RIGHT);
    let only = looks.copy(right::READ).unwrap();
    assert_eq!(only.copy(right::READ).unwrap_err(), error::RIGHT);
    let [a, b] = channel().unwrap();
    assert_eq!(raw(call::SEND, &[a.0.into(), 0, 0, &raw const only.0 as u64, 1]), Err(error::RIGHT), "it must not be given away");
    // The wrong kind.
    assert_eq!(raw(call::SET, &[a.0.into(), 1]), Err(error::HANDLE));
    assert_eq!(raw(call::SIZE, &[event.0.into()]), Err(error::HANDLE));
    // An old number, also after its place has a new thing.
    let old = event.0;
    drop(event);
    assert_eq!(raw(call::SET, &[old.into(), 1]), Err(error::HANDLE));
    let new: Vec<_> = (0..20).map(|_| raw(call::EVENT, &[]).unwrap()).collect();
    assert!(new.iter().all(|n| *n != u64::from(old)));
    assert_eq!(raw(call::SET, &[old.into(), 1]), Err(error::HANDLE));
    new.into_iter().for_each(|n| drop(Handle(n as u32)));
    for number in [0, 9999, 0x1FFF, u64::MAX, 1 << 40 | u64::from(a.0)] {
        assert_eq!(raw(call::CLOSE, &[number]), Err(error::HANDLE), "{number}");
    }
    drop(b);
}

fn messages(me: &[u8]) {
    let (p, side) = child(me, "echo", 8 * MB, vec![]);
    for n in 0..60u32 {
        send(&side, &n.to_le_bytes(), vec![]).unwrap();
    }
    for n in 0..60u32 {
        assert_eq!(receive(&side).unwrap().bytes, n.to_le_bytes(), "in the right order");
    }
    // A large one, with things in it that still work when they come back.
    let large: Vec<u8> = (0..MESSAGE).map(|n| (n * 7) as u8).collect();
    let events: Vec<_> = (0..GIFTS).map(|_| Handle(raw(call::EVENT, &[]).unwrap() as u32)).collect();
    let numbers: Vec<_> = events.iter().map(|e| u64::from(e.0)).collect();
    raw(call::SET, &[numbers[3], 1]).unwrap();
    send(&side, &large, events).unwrap();
    assert!(numbers.iter().all(|n| raw(call::SET, &[*n, 0]) == Err(error::HANDLE)), "we don't have them any more");
    let m = receive(&side).unwrap();
    assert!(m.bytes == large && m.handles.len() == GIFTS);
    let mut one = [Wait { handle: m.handles[3].0, want: news::SET, got: 0 }];
    assert_eq!(wait(&mut one, 0), Ok(1));
    // The other side goes away.
    raw(call::STOP, &[p.0.into()]).unwrap();
    assert_eq!(ended(&p).unwrap().why, why::STOPPED);
    assert_eq!(send(&side, b"?", vec![]), Err(error::CLOSED));
    assert_eq!(receive(&side).err(), Some(error::CLOSED));
    // A full channel. What is in it stays when the sender goes away.
    let [a, b] = channel().unwrap();
    let count = (0..100_000).take_while(|_| send(&a, &[7; 100], vec![]).is_ok()).count();
    assert_eq!((count, send(&a, b"", vec![])), (64, Err(error::FULL)));
    let kept = Handle(raw(call::EVENT, &[]).unwrap() as u32);
    assert_eq!(raw(call::SEND, &[a.0.into(), 0, 0, &raw const kept.0 as u64, 1]), Err(error::FULL));
    assert!(raw(call::SET, &[kept.0.into(), 1]).is_ok(), "what did not go out is still ours");
    drop(a);
    assert_eq!((0..100).take_while(|_| look(&b).is_ok()).count(), 64);
    assert_eq!(look(&b).err(), Some(error::CLOSED));
    let [a, b] = channel().unwrap();
    assert_eq!((0..100).take_while(|_| send(&a, &large, vec![]).is_ok()).count(), 4, "large ones count, too");
    // Too little room: the message stays, and the sizes say how much it needs.
    let mut sizes = [0u64; 2];
    assert_eq!(raw(call::RECEIVE, &[b.0.into(), 0, 0, 0, 0, sizes.as_mut_ptr() as u64]), Err(error::SMALL));
    assert_eq!(sizes, [MESSAGE as u64, 0]);
    assert!(look(&b).is_ok());
}

fn waiting(me: &[u8]) {
    let from = now();
    assert_eq!(wait(&mut [], from + 30_000_000), Err(error::TIME));
    assert!(now() >= from + 30_000_000);
    let (p, side) = child(me, "echo", 8 * MB, vec![]);
    let event = Handle(raw(call::EVENT, &[]).unwrap() as u32);
    let mut both = [Wait { handle: event.0, want: news::SET, got: 0 }, Wait { handle: side.0, want: news::MESSAGE, got: 0 }];
    assert_eq!(wait(&mut both, 0), Err(error::TIME), "nothing yet");
    send(&side, b"hello", vec![]).unwrap();
    assert_eq!(wait(&mut both, abi::NEVER), Ok(1));
    assert_eq!((both[0].got, both[1].got), (0, news::MESSAGE));
    raw(call::SET, &[event.0.into(), 1]).unwrap();
    assert_eq!(wait(&mut both, abi::NEVER), Ok(2));
    drop(side);
    assert_eq!(ended(&p).unwrap().why, why::DONE, "it learns that we are gone");
}

fn endless(me: &[u8]) {
    let all: Vec<_> = (0..3).map(|_| child(me, "loop", 8 * MB, vec![]).0).collect();
    let (p, side) = child(me, "echo", 8 * MB, vec![]);
    for n in 0..20u8 {
        send(&side, &[n], vec![]).unwrap();
        assert_eq!(receive(&side).unwrap().bytes, [n]);
        sleep(1_000_000);
    }
    for p in &all {
        let mut how = Ended::default();
        raw(call::ENDED, &[p.0.into(), &raw mut how as u64]).unwrap();
        assert_eq!(how.why, why::NOT, "it still runs");
        raw(call::STOP, &[p.0.into()]).unwrap();
        assert_eq!(ended(p).unwrap().why, why::STOPPED);
    }
    drop((p, side));
}

fn too_much(me: &[u8]) {
    let (other, side) = child(me, "echo", 8 * MB, vec![]);
    assert_eq!(how(me, "take memory").why, why::MEMORY);
    let end = how(me, "ask for memory");
    assert_eq!((end.why, end.code), (why::DONE, 1));
    // Nobody can give more than they have: this limit is larger than the computer.
    let (p, _side) = child(me, "take memory", usize::MAX, vec![]);
    let end = ended(&p).unwrap();
    assert!(end.why == why::FAULT && end.code == 14, "64 MB are there, and then the end: {end:x?}");
    send(&side, b"still here?", vec![]).unwrap();
    assert_eq!(receive(&side).unwrap().bytes, b"still here?");
    drop(other);
}

/// Everything that a program makes counts towards its limit, and nothing can hurt the kernel.
fn costs(me: &[u8]) {
    let run = |role, limit| ended(&child(me, role, limit, vec![]).0).unwrap();
    let small = run("nest channels", 8 * MB);
    assert!(small.why == why::DONE && (100..2048).contains(&small.code), "{small:x?}");
    let deep = run("nest channels", 64 * MB);
    assert!(deep.why == why::DONE && (300..1000).contains(&deep.code), "{deep:x?}");
    let full = run("fill channels", 8 * MB);
    assert!(full.why == why::DONE && (1..100).contains(&full.code), "{full:x?}");
    let large = run("a gigantic memory", 8 * MB);
    assert_eq!((large.why, large.code), (why::DONE, 3), "{large:x?}");
    let walk = run("walk", 8 * MB);
    assert!(walk.why == why::DONE && (100..2048).contains(&walk.code), "{walk:x?}");
    let many = run("many threads", 2 * MB);
    assert!(many.why == why::DONE && (100..500).contains(&many.code), "{many:x?}");
    let ring = run("a ring", 8 * MB);
    assert_eq!((ring.why, ring.code), (why::DONE, 3), "{ring:x?}");
    // What a program's own programs use counts for it, too.
    let files = Handle(FILES.load(core::sync::atomic::Ordering::Relaxed));
    let copy = files.copy(right::READ | right::GIVE).unwrap();
    files.into_number();
    let both = ended(&child(me, "start another", 6 * MB, vec![copy]).0).unwrap();
    assert!(both.why == why::DONE && (500..1536).contains(&both.code), "{both:x?}");
    // A program that can't start: we keep what we wanted to give.
    let event = Handle(raw(call::EVENT, &[]).unwrap() as u32);
    let p = Handle(raw(call::PROGRAM, &[0x1_0000_0000, 0, 0]).unwrap() as u32);
    for _ in 0..2 {
        assert_eq!(raw(call::START, &[p.0.into(), 0x1000, 0x1000, event.0.into()]), Err(error::MEMORY));
    }
    raw(call::SET, &[event.0.into(), 1]).unwrap();
    // A name can't look like a line of the kernel.
    let [here, there] = channel().unwrap();
    let log = Handle(log());
    send(&here, b"read nothing", vec![log.copy(right::ALL).unwrap()]).unwrap();
    log.into_number();
    assert_eq!(ended(&start("a name\nFORGED", me, 8 * MB, there).unwrap()).unwrap().why, why::FAULT);
}

fn rights_of_memory(me: &[u8]) {
    let m = memory(PAGE).unwrap();
    let at = map(&m, PAGE, right::READ | right::WRITE).unwrap();
    // SAFETY: it is our memory.
    unsafe { at.write_volatile(42) };
    let look = m.copy(right::READ | right::GIVE).unwrap();
    let (p, _side) = child(me, "read only", 8 * MB, vec![look]);
    let end = ended(&p).unwrap();
    assert_eq!((end.why, end.code), (why::FAULT, 14), "{end:x?}");
    // SAFETY: the same.
    assert_eq!(unsafe { at.read_volatile() }, 42);
    // A part of the memory gets fewer rights, and the parts around it stay.
    let m = memory(5 * PAGE).unwrap();
    let at = map(&m, 5 * PAGE, right::READ | right::WRITE).unwrap() as u64;
    let page = PAGE as u64;
    raw(call::PROTECT, &[0, at + page, page, right::READ.into()]).unwrap();
    raw(call::UNMAP, &[0, at + 3 * page, page]).unwrap();
    let [a, _b] = channel().unwrap();
    let may = |n: u64, what| raw(what, &[a.0.into(), at + n * page, 0, 0, 0, at + n * page]) != Err(error::ADDRESS);
    let writes: Vec<_> = (0..5).map(|n| may(n, call::RECEIVE)).collect();
    // The call has nothing to receive, so it says that before it writes.
    assert_eq!(writes, [true; 5]);
    let writes: Vec<_> = (0..5).map(|n| raw(call::CHANNEL, &[at + n * page]).is_ok()).collect();
    assert_eq!(writes, [true, false, true, false, true]);
}

fn wrong_calls(_: &[u8]) {
    let [a, b] = channel().unwrap();
    send(&b, b"something", vec![]).unwrap();
    let m = memory(PAGE).unwrap();
    let event = raw(call::EVENT, &[]).unwrap();
    let odd = [0, 1, 7, a.0.into(), m.0.into(), event, log().into(), 4096, 0x1_0000_0000, 0x7FFF_FFFF_FFFF, 0x8000_0000_0000, 0xFFFF_8000_0010_0000, u64::MAX - 7, u64::MAX];
    // Every call with odd numbers at every place. Not those that end or change this program itself,
    // and nothing that waits for ever.
    let calls = (0..60).filter(|n| ![call::END, call::END_THREAD, call::CLOSE, call::WAIT, call::SLEEP_ON, call::UNMAP, call::PROTECT, call::MAP, call::THREAD, call::OWN_DATA, call::SAY, call::STOP, call::RECEIVE, call::CHANNEL, call::ENDED].contains(n));
    let mut next = 1u64;
    for what in calls.chain([u64::MAX, 1 << 32]) {
        for _ in 0..300 {
            let mut with = [0; 6];
            for w in &mut with {
                next ^= next << 13;
                next ^= next >> 7;
                next ^= next << 17;
                *w = odd[(next % odd.len() as u64) as usize];
            }
            let _ = raw(what, &with);
        }
    }
    // Places that are not ours, for the calls that write.
    for at in [0, 8, 0x7FFF_FFFF_FFFF, 0xFFFF_8000_0010_0000, u64::MAX - 3, u64::MAX] {
        assert_eq!(raw(call::CHANNEL, &[at]), Err(error::ADDRESS), "{at:x}");
        assert_eq!(raw(call::WAIT, &[at, 1, 0]), Err(error::ADDRESS), "{at:x}");
        assert_eq!(raw(call::RECEIVE, &[a.0.into(), at, 100, at, 8, at]), Err(error::ADDRESS), "{at:x}");
        assert!(raw(call::MAP, &[0, m.0.into(), 0, at | 1, PAGE as u64, 1]).is_err());
        assert!(raw(call::THREAD, &[at | 1 << 63, at, 0, 0]).is_err());
    }
    assert_eq!(raw(call::WAIT, &[0, 65, 0]), Err(error::VALUE));
    assert_eq!(raw(call::MAP, &[0, m.0.into(), 0, 0, 2 * PAGE as u64, 1]), Err(error::VALUE), "more than there is");
    assert_eq!(raw(call::MAP, &[0, m.0.into(), u64::MAX - 4095, 0, PAGE as u64, 1]), Err(error::VALUE));
    assert_eq!(look(&a).map(|m| m.bytes), Ok(b"something".to_vec()), "it is still there after all this");
    let _ = raw(call::CLOSE, &[event]);
}

static COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Counts in the registers for decimal numbers, while others do the same.
extern "efiapi" fn counts(n: u64) -> ! {
    use core::sync::atomic::Ordering::SeqCst;
    let start = n * 1000;
    let now: u64;
    // SAFETY: these registers are for programs.
    unsafe {
        asm!(
            "cvtsi2sd xmm6, {s}", "cvtsi2sd xmm7, {o}",
            "2:", "addsd xmm6, xmm7", "dec {c}", "jnz 2b",
            "cvtsd2si {r}, xmm6",
            s = in(reg) start, o = in(reg) 1u64, c = inout(reg) 30_000_000u64 => _, r = out(reg) now, out("xmm6") _, out("xmm7") _
        );
    }
    if now == start + 30_000_000 {
        COUNT.fetch_add(1, SeqCst);
    }
    COUNT.fetch_add(1 << 16, SeqCst);
    raw(call::WAKE, &[COUNT.as_ptr() as u64, 1]).unwrap();
    let _ = raw(call::END_THREAD, &[]);
    end(1)
}

fn threads(_: &[u8]) {
    use core::sync::atomic::Ordering::SeqCst;
    for n in 1..=4u64 {
        let stack = memory(64 << 10).unwrap();
        let at = map(&stack, 64 << 10, right::READ | right::WRITE).unwrap() as u64;
        raw(call::THREAD, &[counts as *const () as u64, at + (64 << 10), n, 0]).unwrap();
    }
    loop {
        let now = COUNT.load(SeqCst);
        if now >> 16 == 4 {
            assert_eq!(now & 0xFFFF, 4, "each one counted right");
            break;
        }
        let _ = raw(call::SLEEP_ON, &[COUNT.as_ptr() as u64, now.into(), abi::NEVER]);
    }
    assert_eq!(raw(call::SLEEP_ON, &[COUNT.as_ptr() as u64, 5, abi::NEVER]), Err(error::CHANGED));
    let from = now();
    assert_eq!(raw(call::SLEEP_ON, &[COUNT.as_ptr() as u64, COUNT.load(SeqCst).into(), from + 20_000_000]), Err(error::TIME));
    assert!(now() >= from + 20_000_000);
}

fn all_comes_back(me: &[u8]) {
    let free = || raw(call::FREE, &[log().into()]).unwrap();
    let round = || {
        for role in ["a bit of everything", "end with 7", "read the kernel", "take memory", "nest channels", "fill channels", "walk", "many threads", "a ring"] {
            let _ = how(me, role);
        }
        let (p, _side) = child(me, "loop", 8 * MB, vec![]);
        raw(call::STOP, &[p.0.into()]).unwrap();
    };
    // The kernel's own lists grow a bit at first, and then they are large enough.
    round();
    round();
    let before = free();
    for _ in 0..30 {
        round();
    }
    assert_eq!(free(), before, "to the last page");
}
