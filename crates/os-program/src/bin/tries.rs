//! Tries everything that SPEC.md promises for programs (Phase 2, milestone 2), and also what no
//! program should do. It is the first program of an image that is only for tests. It starts itself
//! again and again, each time with another role.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::arch::asm;
use core::hint::black_box;
use os_core::abi::{self, Ended, GIFTS, MESSAGE, SECOND, Wait, call, error, news, right, why};
use os_core::pages::PAGE;
use os_program::clients::{Disk, Line, Picture, events};
use os_program::disk::SECTOR;
use os_program::machine::Shared;
use os_program::manager::{GIVEN_UP, Manager, drive, form, name};
use os_program::{Answer, Handle, ask, channel, end, ended, hold, log, log_to, look, map, memory, now, pack, processors, receive, say, send, sleep, start, wait};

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
    if m.bytes.first().is_some_and(|b| *b != 0) {
        if ["disk", "keys", "mouse", "screen"].contains(&name(&m.bytes)) {
            drive(name(&m.bytes.clone()), &from, m);
        }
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
        ("a program that stands still", still),
        ("too much memory", too_much),
        ("things that cost the kernel", costs),
        ("rights of memory", rights_of_memory),
        ("wrong calls", wrong_calls),
        ("threads and decimal numbers", threads),
        ("hand in hand", hand_in_hand),
        ("memory that goes away", goes_away),
        ("stopped in the middle", stopped),
        ("nothing stays of those who waited", waited),
        ("nobody lives longer than its maker", with_its_maker),
        ("random calls", random_calls),
        ("all memory comes back", all_comes_back),
    ];
    for (name, test) in all {
        test(me);
        say!("TEST {name}: ok");
    }
    say!("PROGRAMS: all passed");
    let machine = m.handles.remove(0);
    the_machine(&machine);
    let screen = m.handles.pop().zip(form(&m.bytes));
    let mut manager = Manager::new(machine, None, screen, me);
    manager.open = true;
    let (p, side) = child(me, "try drivers", 64 * MB, vec![]);
    manager.serve(side, &["disk0", "disk1", "disk7", "keys0", "mouse0", "screen0"]);
    let (greedy, side) = child(me, "try too much", 2 * MB, vec![]);
    manager.serve(side, &["disk0", "screen0"]);
    manager.run();
    let end = ended(&p).unwrap();
    assert_eq!((end.why, end.code), (why::DONE, 0), "{end:x?}");
    // It used up its own memory, so it may have ended because of that. No other program may.
    let end = ended(&greedy).unwrap();
    assert!((end.why, end.code) == (why::DONE, 0) || end.why == why::MEMORY, "{end:x?}");
    say!("DRIVERS: all passed");
}

/// What the right to use devices does not allow, and what nobody can do without it.
fn the_machine(machine: &Handle) {
    let (m, page) = (machine.0.into(), PAGE as u64);
    let place = &raw const DATA as u64;
    for (what, with) in [(call::PORTS, [log().into(), 0x60, 1]), (call::DEVICE, [log().into(), 0xFE00_0000, page]), (call::SHARED, [log().into(), page, place]), (call::INTERRUPT, [log().into(), 1, place]), (call::LISTS, [log().into(), 0, 0])] {
        assert_eq!(raw(what, &with), Err(error::HANDLE));
    }
    let less = machine.copy(right::READ).unwrap();
    assert_eq!(raw(call::PORTS, &[less.0.into(), 0x60, 1]), Err(error::RIGHT));
    assert_eq!(raw(call::LISTS, &[less.0.into()]), Err(error::RIGHT));
    // The firmware's lists: the main one is the first, and nobody can change what others read.
    let lists = os_program::machine::Machine(machine.copy(right::WRITE).unwrap()).lists().unwrap();
    let size = os_program::size(&lists).unwrap();
    assert!(map(&lists, size, right::READ | right::WRITE).is_err());
    // SAFETY: the memory is so large, and stays there.
    let all = unsafe { core::slice::from_raw_parts(map(&lists, size, right::READ).unwrap(), size) };
    assert!(all.starts_with(b"DSDT") && all[..u32::from_le_bytes([all[4], all[5], all[6], all[7]]) as usize].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) == 0);
    for (first, count) in [(0x60, 0), (0xFFFF, 2), (0x1_0000, 1), (0, 0x1_0000), (u64::MAX, 1)] {
        assert_eq!(raw(call::PORTS, &[m, first, count]), Err(error::VALUE), "{first:x}");
    }
    // Only these ports, and all bytes of them.
    let ports = Handle(raw(call::PORTS, &[m, 0x60, 5]).unwrap() as u32);
    let p = ports.0.into();
    assert!(raw(call::IN, &[p, 4, 1]).is_ok());
    for (at, size) in [(5, 1), (4, 2), (2, 4), (0, 3), (0, 0), (u64::MAX, 1)] {
        assert_eq!(raw(call::IN, &[p, at, size]), Err(error::VALUE), "{at} {size}");
        assert_eq!(raw(call::OUT, &[p, at, size, 0]), Err(error::VALUE), "{at} {size}");
    }
    // Normal memory and the kernel's own chips are no devices.
    for (at, size) in [(0x10_0000, page), (0, page), (0x20_0000, 1 << 31), (0xFEE0_0000, page), (0xFEC0_0000, page), (0xFEBF_F000, 2 * page), (0xE000_0001, page), (0xE000_0000, 0), (u64::MAX - 4095, page), (1 << 60, page)] {
        assert_eq!(raw(call::DEVICE, &[m, at, size]), Err(error::VALUE), "{at:x}");
    }
    // The kernel itself never goes into the memory of a device for us. (Nothing is at this place.)
    let device = Handle(raw(call::DEVICE, &[m, 0xF_0000_0000, page]).unwrap() as u32);
    let at = map(&device, PAGE, right::READ | right::WRITE).unwrap() as u64;
    assert_eq!(raw(call::CHANNEL, &[at]), Err(error::ADDRESS));
    assert_eq!(raw(call::SAY, &[log().into(), at, 8]), Err(error::ADDRESS));
    // Memory in one piece counts, and it is empty.
    assert_eq!(raw(call::SHARED, &[m, 0, place]), Err(error::VALUE));
    assert_eq!(raw(call::SHARED, &[m, 1 << 40, place]), Err(error::VALUE));
    let before = raw(call::FREE, &[log().into()]).unwrap();
    let mut where_ = 0u64;
    let shared = Handle(raw(call::SHARED, &[m, 16 * page, &raw mut where_ as u64]).unwrap() as u32);
    assert!(where_ != 0 && where_.is_multiple_of(page));
    assert_eq!(raw(call::FREE, &[log().into()]).unwrap(), before - 16);
    let all = Shared::new(&shared).unwrap();
    assert!((0..16 * PAGE).step_by(8).all(|n| all.get::<u64>(n) == 0));
    drop((all, shared));
    assert_eq!(raw(call::INTERRUPT, &[m, 99, 0]), Err(error::VALUE), "there is no such line");
    say!("TEST the machine: ok");
}

/// Ends a driver: somebody stops it, or it makes a mistake because its commands are gone.
fn break_it(p: &Handle, mistake: bool) {
    let done = if mistake { raw(call::UNMAP, &[p.0.into(), 0x1_0000_0000, 1 << 30]) } else { raw(call::STOP, &[p.0.into()]) };
    done.unwrap();
}

/// Wants more than it may have. No driver ends because of that.
fn greedy(manager: &Handle) {
    for name in ["disk1", "keys0", "disk7", ""] {
        assert_eq!(Line::new(manager, name).err(), Some(error::RIGHT), "{name}");
    }
    let lines: Vec<_> = (0..70).map(|_| Line::new(manager, "disk0").unwrap()).collect();
    // When the newest line answers, the driver has closed the ones before.
    let mut lines = lines;
    assert!(Disk(lines.pop().unwrap()).read(0, 1).is_ok());
    assert!(lines.iter().all(|l| os_program::look(&l.to).err() == Some(error::CLOSED)), "one place for each program");
    say!("TEST a program that wants too much: ok");
    // It can't pay for the memory in which it paints. The test outside counts the ends of the driver.
    match Picture::new(manager) {
        Err(e) => assert!([error::MEMORY, GIVEN_UP].contains(&e), "{e}"),
        Ok(_) => panic!("2 MB are not enough for that"),
    }
}

fn drivers(manager: &Handle) -> Answer<()> {
    // The system's disk. It is read-only.
    let mut system = Disk::new(manager, "disk0")?;
    let (sectors, read_only) = system.info()?;
    assert!(sectors > 1000 && read_only);
    let first = system.read(0, 1)?;
    assert_eq!(first[510..], [0x55, 0xAA]);
    assert_eq!(system.write(0, &first).unwrap_err(), error::RIGHT);
    for (at, count) in [(sectors, 1), (sectors - 1, 2), (u64::MAX, 1), (0, 0), (0, 65), (0, usize::MAX)] {
        assert_eq!(system.read(at, count).unwrap_err(), error::VALUE, "{at} {count}");
    }
    assert_eq!(system.read(sectors - 64, 64)?.len(), 64 * SECTOR);
    assert_eq!(Line::new(manager, "disk7").err(), Some(error::EMPTY));
    // While nobody wants something, no driver gets the processor.
    let quiet: Vec<_> = ["disk0", "keys0", "screen0"].iter().filter_map(|n| Line::new(manager, n).ok()?.program).collect();
    sleep(SECOND / 5);
    let ran = || quiet.iter().map(|p| raw(call::RAN, &[p.0.into()]).unwrap()).collect::<Vec<_>>();
    let before = ran();
    sleep(SECOND / 2);
    assert_eq!(ran(), before, "they sleep");
    assert!(before.iter().all(|n| *n > 0));
    say!("TEST the system's disk: ok");

    let Ok(mut disk) = Disk::new(manager, "disk1") else {
        say!("there is no second disk");
        return Ok(());
    };
    let pattern = |n: u8| (0..64 * SECTOR).map(|i| (i / 7) as u8 ^ n).collect::<Vec<u8>>();
    assert!(!disk.info()?.1);
    assert_eq!(disk.write(3, &[1; 100]).unwrap_err(), error::VALUE);
    for (n, mistake) in [(1u8, false), (2, true)] {
        disk.write(u64::from(n) * 100, &pattern(n))?;
        disk.keep()?;
        // The driver ends while it has an order.
        let program = disk.0.program.take().unwrap();
        let mut order = pack(&[1, 1000, 64]);
        order.extend(pattern(9));
        send(&disk.0.to, &order, vec![])?;
        break_it(&program, mistake);
        assert_eq!(ended(&program)?.why, if mistake { why::FAULT } else { why::STOPPED });
        disk.write(1000, &pattern(9))?;
        assert!((1..=n).all(|n| disk.read(u64::from(n) * 100, 64).unwrap() == pattern(n)), "all is still there");
        assert!(system.0.program.is_some() && system.read(0, 1)? == first, "the other disk goes on");
    }
    disk.keep()?;
    say!("TEST the second disk: ok");

    let mut picture = Picture::new(manager)?;
    let mut keys = Line::new(manager, "keys0")?;
    let mut mouse = Line::new(manager, "mouse0")?;
    let [width, height, ..] = picture.form.map(|n| n as usize);
    let next = |line: &mut Line, count: usize| {
        let mut all = vec![];
        while all.len() < count {
            wait(&mut [Wait { handle: line.to.0, want: news::MESSAGE, got: 0 }], abi::NEVER).unwrap();
            all.extend(events(line).unwrap());
        }
        all
    };
    for (n, mistake) in [(0, false), (1, true), (2, true)] {
        // The test outside looks at the screen, presses a key and clicks.
        picture.dots.fill([0xFF0000, 0x00FF00, 0x0000FF][n]);
        picture.show([0, 0, width, height])?;
        picture.show([usize::MAX, 5, usize::MAX, usize::MAX])?; // nothing is there
        say!("look: {n}");
        assert_eq!(next(&mut keys, 4), [[1, 30, 1], [1, 30, 0], [1, 48, 1], [1, 48, 0]], "a and b");
        // It moves there before it presses, and again before it lets go.
        let all = next(&mut mouse, 6);
        for (half, down) in all.chunks(3).zip([1, 0]) {
            let place = |n: usize| half[n][..2] == [3, n as u64] && (8000..8400).contains(&half[n][2]);
            assert!(place(0) && place(1) && half[2] == [1, 0x110, down], "{all:?}");
        }
        if n == 2 {
            break;
        }
        for line in [&mut picture.line, &mut keys, &mut mouse] {
            let p = line.program.take().unwrap();
            break_it(&p, mistake);
            // Who sleeps makes no mistake, so this wakes it.
            let _ = send(&line.to, b"", vec![]);
            assert_eq!(ended(&p)?.why, if mistake { why::FAULT } else { why::STOPPED });
        }
        keys.again()?;
        mouse.again()?;
    }
    // Somebody types while this program does not listen. It hears of the mouse when all is typed.
    say!("type now");
    next(&mut mouse, 6);
    let typed = next(&mut keys, 200);
    let wanted: Vec<_> = [30, 48].iter().cycle().take(100).flat_map(|k| [[1, *k, 1], [1, *k, 0]]).collect();
    assert_eq!(typed, wanted, "no key gets lost");
    say!("TEST screen, keyboard and mouse: ok");

    // A driver that always ends is not started for ever.
    let mut count = 0;
    while let Ok(line) = Line::new(manager, "disk1") {
        let p = line.program.unwrap();
        break_it(&p, false);
        ended(&p)?;
        count += 1;
        assert!(count < 100);
    }
    assert_eq!(disk.read(0, 1).err(), Some(GIVEN_UP));
    assert!(system.read(0, 1)? == first);
    say!("TEST a driver that always ends: ok");
    Ok(())
}

os_program::program!(begin);

/// The handle of all files, for a role that starts others.
static FILES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Uses the next page of this memory, and says if that worked.
fn touch(at: u64) -> bool {
    raw(call::WAKE, &[at, 0]).is_ok()
}

/// Sleeps for ever. It never reads its stack, so many can have the same one.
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
                assert_eq!(raw(call::MAP, &[0, m.0.into(), 0, 0x7FFF_FFFF_F000, PAGE as u64, 5]), Err(error::ADDRESS));
                end(7)
            }
            "too much stack" => _ = black_box(deeper(1)),
            "count there" => {
                // The first page only for itself, and the second one is also somebody else's.
                let at = [0, 1].map(|_| map(&given.remove(0), PAGE, right::READ | right::WRITE).unwrap().cast::<u64>());
                send(from, &(at[0] as u64).to_le_bytes(), vec![]).unwrap();
                let mut n = 0u64;
                loop {
                    n += 1;
                    at[0].write_volatile(n);
                    at[1].write_volatile(n);
                }
            }
            "makes two" => {
                // One of them stands still, so it could never end by itself.
                let size = usize::from_le_bytes(receive(from).unwrap().bytes.try_into().unwrap());
                let me = core::slice::from_raw_parts(map(&given[0], size, right::READ).unwrap(), size);
                let (a, b) = (child(me, "loop", 8 * MB, vec![]), child(me, "loop", 8 * MB, vec![]));
                hold(&a.0, true).unwrap();
                let never = Handle(raw(call::PROGRAM, &[0, 0, MB as u64]).unwrap() as u32);
                send(from, &[], vec![a.0, b.0, never]).unwrap();
                let _ = receive(from);
            }
            "random" => {
                // A partner, a channel to it, an event, and where the random numbers begin.
                let m = receive(from).unwrap();
                given.extend(m.handles);
                given.push(memory(16 * PAGE).unwrap());
                let at = map(given.last().unwrap(), 16 * PAGE, right::READ | right::WRITE).unwrap() as u64;
                let stack = memory(4 * PAGE).unwrap();
                let top = map(&stack, 4 * PAGE, right::READ | right::WRITE).unwrap() as u64 + PAGE as u64;
                let page = PAGE as u64;
                let good = [0, 1, 2, 3, 7, 64, page, 4 * page, at, at + 8, at + page - 4, at + 5 * page, at + 9 * page, guesses as *const () as u64, &raw const ODD as u64, 0x1_0000_0000, 0x7FFF_FFFF_F000, 0x8000_0000_0000, 0xFFFF_8000_0010_0000, 0xFFFF_FFFF_8000_0000, u64::MAX - 7, u64::MAX];
                for (to, n) in ODD.iter().zip(good.into_iter().chain(given.iter().map(|h| h.0.into()))) {
                    to.store(n, core::sync::atomic::Ordering::Relaxed);
                }
                let seed = u64::from_le_bytes(m.bytes.try_into().unwrap());
                for n in 1..4 {
                    raw(call::THREAD, &[guesses as *const () as u64, top + n * page, seed + n, 0]).unwrap();
                }
                guesses(seed)
            }
            "count with four" => {
                for _ in 0..3 {
                    let stack = memory(PAGE).unwrap();
                    let at = map(&stack, PAGE, right::READ | right::WRITE).unwrap() as u64;
                    raw(call::THREAD, &[uses_memory as *const () as u64, at + PAGE as u64, 0, 0]).unwrap();
                }
                uses_memory()
            }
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
            "try too much" => greedy(from),
            "try drivers" => drivers(from).unwrap(),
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
                let stack = memory(PAGE).unwrap();
                let top = map(&stack, PAGE, right::READ | right::WRITE).unwrap() as u64 + PAGE as u64;
                let count = (0..1000).take_while(|_| raw(call::THREAD, &[rests as *const () as u64, top, 0, 0]).is_ok()).count();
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

fn still(me: &[u8]) {
    let ran = |p: &Handle| os_program::ran(p).unwrap();
    let (counts, _side) = child(me, "loop", 8 * MB, vec![]);
    let (p, side) = child(me, "echo", 8 * MB, vec![]);
    send(&side, b"one", vec![]).unwrap();
    assert_eq!(receive(&side).unwrap().bytes, b"one");
    for _ in 0..2 {
        for p in [&counts, &p] {
            hold(p, true).unwrap();
            hold(p, true).unwrap(); // twice is the same
        }
        let before = [&counts, &p].map(ran);
        send(&side, b"two", vec![]).unwrap();
        assert_eq!(wait(&mut [Wait { handle: side.0, want: news::MESSAGE, got: 0 }], now() + SECOND / 10), Err(error::TIME), "it stands still");
        assert_eq!([&counts, &p].map(ran), before);
        for p in [&counts, &p] {
            hold(p, false).unwrap();
        }
        // What came in the meantime was not lost.
        assert_eq!(receive(&side).unwrap().bytes, b"two");
        while ran(&counts) == before[0] {
            sleep(1_000_000);
        }
    }
    // Who stands still can be ended.
    hold(&counts, true).unwrap();
    raw(call::STOP, &[counts.0.into()]).unwrap();
    assert_eq!(ended(&counts).unwrap().why, why::STOPPED);
    // Nobody can hold itself, or a program that it may only look at.
    assert_eq!(raw(call::HOLD, &[0, 1]), Err(error::VALUE));
    let less = p.copy(right::READ).unwrap();
    assert_eq!(raw(call::HOLD, &[less.0.into(), 1]), Err(error::RIGHT));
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
    // Nothing can be written and run at the same time.
    for (rights, good) in [(right::WRITE | right::RUN, false), (7, false), (right::READ | right::RUN, true), (right::READ | right::WRITE, true)] {
        let wanted = if good { Ok(()) } else { Err(error::RIGHT) };
        assert_eq!(raw(call::MAP, &[0, m.0.into(), 0, 0, page, rights.into()]).map(|_| ()), wanted, "{rights}");
        assert_eq!(raw(call::PROTECT, &[0, at + page, page, rights.into()]).map(|_| ()), wanted, "{rights}");
    }
}

fn wrong_calls(_: &[u8]) {
    let [a, b] = channel().unwrap();
    send(&b, b"something", vec![]).unwrap();
    let m = memory(PAGE).unwrap();
    let event = raw(call::EVENT, &[]).unwrap();
    let odd = [0, 1, 7, a.0.into(), m.0.into(), event, log().into(), 4096, 0x1_0000_0000, 0x7FFF_FFFF_FFFF, 0x8000_0000_0000, 0xFFFF_8000_0010_0000, u64::MAX - 7, u64::MAX];
    // Every call with odd numbers at every place. Not those that end or change this program itself,
    // and nothing that waits for ever.
    let calls = (0..60).filter(|n| ![call::END, call::END_THREAD, call::CLOSE, call::WAIT, call::SLEEP_ON, call::UNMAP, call::PROTECT, call::MAP, call::THREAD, call::OWN_DATA, call::SAY, call::STOP, call::RECEIVE, call::CHANNEL, call::ENDED, call::HELPER, call::HELPER_STACK].contains(n));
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
        assert_eq!(raw(call::HELPER, &[4096, 4096, at | 1 << 63]), Err(error::ADDRESS), "{at:x}");
        assert_eq!(raw(call::HELPER, &[at | 1 << 62, 4096, 0]), Err(error::ADDRESS), "{at:x}");
        assert!(raw(call::HELPER_STACK, &[at | 1 << 63]).is_err());
    }
    assert_eq!(raw(call::WAIT, &[0, os_core::abi::MOST_WAITS + 1, 0]), Err(error::VALUE));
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
    // The kernel says when a thread is gone. A wrong place for that harms nobody.
    static GONE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);
    const PLACES: [u64; 5] = [0, 1, 8, 0xFFFF_8000_0010_0000, u64::MAX - 3];
    extern "efiapi" fn goes(n: u64) -> ! {
        let at = PLACES[n as usize];
        let _ = raw(call::END_THREAD, &[if n < 2 { GONE.as_ptr() as u64 + at } else { at }]);
        unreachable!()
    }
    let stack = memory(PAGE).unwrap();
    let top = map(&stack, PAGE, right::READ | right::WRITE).unwrap() as u64 + PAGE as u64;
    for n in 0..PLACES.len() as u64 {
        GONE.store(1, SeqCst);
        raw(call::THREAD, &[goes as *const () as u64, top, n, 0]).unwrap();
        let hears = raw(call::SLEEP_ON, &[GONE.as_ptr() as u64, 1, now() + SECOND / 20]);
        // It can be gone before we sleep.
        assert_eq!((hears != Err(error::TIME), GONE.load(SeqCst)), (n == 0, u32::from(n != 0)), "{n} {hears:?}");
    }
}

/// Gets new memory and gives it back, again and again.
extern "efiapi" fn uses_memory() -> ! {
    loop {
        let m = memory(4 * PAGE).unwrap();
        let at = map(&m, 4 * PAGE, right::READ | right::WRITE).unwrap();
        // SAFETY: it is ours.
        unsafe {
            (0..4).for_each(|n| at.add(n * PAGE).write_volatile(1));
            os_program::unmap(at, 4 * PAGE).unwrap();
        }
    }
}

/// Two threads give each other a number, without the kernel. On one processor, each step takes a whole
/// turn, so this would need more than a quarter of an hour.
fn hand_in_hand(_: &[u8]) {
    use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
    static BALL: AtomicU32 = AtomicU32::new(0);
    const STEPS: u32 = 100_000;
    extern "efiapi" fn plays(odd: u64) -> ! {
        for n in 0..STEPS {
            while BALL.load(SeqCst) != 2 * n + odd as u32 {
                core::hint::spin_loop();
            }
            BALL.store(2 * n + odd as u32 + 1, SeqCst);
        }
        let _ = raw(call::WAKE, &[BALL.as_ptr() as u64, 1]);
        let _ = raw(call::END_THREAD, &[0]);
        unreachable!()
    }
    // The others come when they can. How many there should be, the test outside knows.
    let from = now();
    while processors() == 1 && now() < from + 10 * SECOND {
        sleep(1_000_000);
    }
    if processors() == 1 {
        return say!("only one processor");
    }
    for odd in 0..2 {
        let stack = memory(PAGE).unwrap();
        let top = map(&stack, PAGE, right::READ | right::WRITE).unwrap() as u64 + PAGE as u64;
        raw(call::THREAD, &[plays as *const () as u64, top, odd, 0]).unwrap();
    }
    loop {
        let now = BALL.load(SeqCst);
        if now == 2 * STEPS {
            break;
        }
        let _ = raw(call::SLEEP_ON, &[BALL.as_ptr() as u64, now.into(), os_program::now() + SECOND / 100]);
    }
    say!("two processors worked at the same time");
}

/// A program loses memory while it writes there, perhaps on another processor. After the call, nobody
/// writes there any more. The same when it only stands still.
fn goes_away(me: &[u8]) {
    for round in 0..60 {
        let [own, seen] = [0, 1].map(|_| memory(PAGE).unwrap());
        let look = |m: &Handle| map(m, PAGE, right::READ).unwrap().cast::<u64>();
        let (theirs, count) = (look(&own), look(&seen));
        // SAFETY: both stay there until the end of this round.
        let read = || unsafe { (theirs.read_volatile(), count.read_volatile()) };
        let (p, side) = child(me, "count there", 8 * MB, [&own, &seen].map(|m| m.copy(right::ALL).unwrap()).into());
        let at = u64::from_le_bytes(receive(&side).unwrap().bytes.try_into().unwrap());
        let goes_on = |than: u64| {
            while read().1 <= than {
                core::hint::spin_loop();
            }
        };
        goes_on(0);
        let stands_still = |both: bool| {
            let look = || (read().0, if both { read().1 } else { 0 });
            let before = look();
            for _ in 0..20_000 {
                assert_eq!(look(), before, "round {round}");
            }
            before.1
        };
        hold(&p, true).unwrap();
        let before = stands_still(true);
        hold(&p, false).unwrap();
        goes_on(before + 1000);
        match round % 3 {
            0 => _ = raw(call::UNMAP, &[p.0.into(), at, PAGE as u64]).unwrap(),
            1 => _ = raw(call::PROTECT, &[p.0.into(), at, PAGE as u64, right::READ.into()]).unwrap(),
            _ => _ = raw(call::STOP, &[p.0.into()]).unwrap(),
        }
        // It still has the other page, and can write there once more before it finds out.
        stands_still(round % 3 == 2);
        let end = ended(&p).unwrap();
        assert!(if round % 3 == 2 { end.why == why::STOPPED } else { (end.why, end.code, end.wanted) == (why::FAULT, 14, at) }, "{end:x?}");
        // SAFETY: nobody looks there any more.
        [theirs, count].iter().for_each(|at| unsafe { os_program::unmap(at.cast(), PAGE).unwrap() });
    }
}

/// Programs are stopped while several of their threads run and use the kernel.
fn stopped(me: &[u8]) {
    let free = || raw(call::FREE, &[log().into()]).unwrap();
    let round = |n: u64| {
        let all: Vec<_> = (0..2).map(|_| child(me, "count with four", 8 * MB, vec![])).collect();
        sleep(n % 7 * 300_000);
        for (p, _) in &all {
            raw(call::STOP, &[p.0.into()]).unwrap();
            assert_eq!(ended(p).unwrap().why, why::STOPPED);
        }
    };
    (0..10).for_each(round);
    let before = free();
    (0..100).for_each(round);
    assert_eq!(free(), before, "to the last page");
}

/// Numbers that make a call go far. New handles come in, too.
static ODD: [core::sync::atomic::AtomicU64; 32] = [const { core::sync::atomic::AtomicU64::new(0) }; 32];

/// Random calls with random numbers. The same `seed` begins with the same calls.
extern "efiapi" fn guesses(seed: u64) -> ! {
    use core::sync::atomic::Ordering::Relaxed;
    let mut next = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut random = || {
        next ^= next << 13;
        next ^= next >> 7;
        next ^= next << 17;
        next >> 8
    };
    for _ in 0..3000 {
        let what = match random() % 64 {
            0 => random(),
            n => n % 40,
        };
        // With these, a program soon destroys itself or its partner, so they are rare.
        let hard = [call::STOP, call::THREAD, call::UNMAP, call::PROTECT, call::HELPER, call::HELPER_STACK].contains(&what);
        if [call::END, call::END_THREAD, call::SAY].contains(&what) || hard && random() % 128 != 0 {
            continue;
        }
        // Mostly the right kind of number at each place, else no call would come far.
        let kinds = match what {
            call::COPY => "hr",
            call::MAP => "phzazr",
            call::UNMAP => "paz",
            call::PROTECT => "pazr",
            call::SEND => "hasaf",
            call::RECEIVE => "hamama",
            call::WAIT => "as",
            call::PROGRAM => "asz",
            call::START => "haaa",
            call::THREAD => "aaaa",
            call::SLEEP_ON => "as",
            call::CLOSE | call::SET | call::SIZE | call::RAN | call::HOLD => "hs",
            call::ENDED => "ha",
            call::MEMORY => "z",
            call::CHANNEL | call::WAKE | call::OWN_DATA | call::HELPER_STACK => "as",
            _ => "",
        };
        let mut with = [0; 6];
        for (n, w) in with.iter_mut().enumerate() {
            let (kind, any) = (kinds.as_bytes().get(n), random() as usize);
            *w = ODD[match kind {
                _ if any % 16 == 0 => any / 16 % ODD.len(),
                Some(b'p') => 0,
                Some(b's') => any / 16 % 6,
                Some(b'f') => any / 16 % 3,
                Some(b'm') => 5,
                Some(b'r') => any / 16 % 5,
                Some(b'z') => [0, 6, 7][any / 16 % 3],
                Some(b'a') => 8 + any / 16 % 6,
                Some(b'h') => 22 + any / 16 % 10,
                _ => any / 16 % ODD.len(),
            }]
            .load(Relaxed);
            if any % 256 == 0 {
                *w = random();
            }
        }
        if [call::WAIT, call::SLEEP_ON].contains(&what) {
            with[2] = with[2].min(raw(call::NOW, &[]).unwrap_or(0) + 100_000); // not for ever
        }
        // Two numbers in our own memory: what goes along with a message, or the sides of a new channel.
        let start = ODD[8].load(Relaxed);
        let two = |at: u64| (start..start + PAGE as u64).contains(&at).then_some((at & !3) as *mut [u32; 2]);
        let mut place = || 22 + random() as usize % 10;
        if what == call::SEND
            && let Some(at) = two(with[3])
        {
            // SAFETY: this page is only for such things.
            unsafe { at.write_volatile([0; 2].map(|_| ODD[place()].load(Relaxed) as u32)) };
        }
        let Ok(new) = raw(what, &with) else { continue };
        if [call::COPY, call::MEMORY, call::PROGRAM, call::EVENT].contains(&what) {
            ODD[place()].store(new, Relaxed);
        } else if what == call::CHANNEL
            && let Some(at) = two(with[0])
        {
            // SAFETY: the same.
            for n in unsafe { at.read_volatile() } {
                ODD[place()].store(n.into(), Relaxed);
            }
        }
    }
    let _ = raw(call::END_THREAD, &[0]);
    unreachable!()
}

/// Two programs with four threads each make random calls, again and again. The test outside sees if the
/// kernel makes a mistake.
fn random_calls(me: &[u8]) {
    let round = |seed: u64| {
        let event = Handle(raw(call::EVENT, &[]).unwrap() as u32);
        let both = [0; 2].map(|_| child(me, "random", 4 * MB, vec![]));
        for (n, (line, (_, side))) in channel().unwrap().into_iter().zip(&both).enumerate() {
            let things = vec![both[1 - n].0.copy(right::ALL).unwrap(), line, event.copy(right::ALL).unwrap()];
            send(side, &(seed + 10 * n as u64).to_le_bytes(), things).unwrap();
        }
        // Each one can let the other one stand still. How far they come until we stop them does not matter.
        for _ in 0..200 {
            let mut all = both.each_ref().map(|(p, _)| Wait { handle: p.0, want: news::ENDED, got: 0 });
            let _ = wait(&mut all, now() + 1_000_000);
            if all.iter().all(|w| w.got != 0) {
                break;
            }
            both.iter().for_each(|(p, _)| _ = hold(p, false));
        }
        for (p, _) in &both {
            let _ = raw(call::STOP, &[p.0.into()]);
            assert_ne!(ended(p).unwrap().why, why::NOT);
        }
    };
    // Only the kernel of this test tells this: the pieces that it keeps, and the pages that no program has.
    let kept = || {
        let mut all = [0u64; 2];
        raw(call::FREE, &[log().into(), all.as_mut_ptr() as u64]).unwrap();
        all
    };
    (0..10).for_each(round);
    let before = kept();
    (10..150).for_each(round);
    // A few can differ: lists that grew, and what waits to be thrown away.
    let after = kept();
    assert!(after[0] <= before[0] + 10 && after[1] + 4 >= before[1], "something stays: {before:?}, and now {after:?}");
}

fn with_its_maker(me: &[u8]) {
    let code = memory(me.len()).unwrap();
    let at = map(&code, me.len(), right::READ | right::WRITE).unwrap();
    // SAFETY: the memory is new and large enough.
    unsafe { at.copy_from_nonoverlapping(me.as_ptr(), me.len()) };
    let (maker, side) = child(me, "makes two", 32 * MB, vec![code]);
    send(&side, &me.len().to_le_bytes(), vec![]).unwrap();
    let both = receive(&side).unwrap().handles;
    raw(call::STOP, &[maker.0.into()]).unwrap();
    for p in &both[..2] {
        assert_eq!(ended(p).unwrap().why, why::STOPPED);
    }
    // And nobody can start the third one any more.
    assert_eq!(raw(call::START, &[both[2].0.into(), 0x10000, 0x10000, 0]), Err(error::VALUE));
}

/// The kernel makes this 0 when the last thread of `waited` is gone.
static THERE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Waits a moment for this event, and ends.
extern "efiapi" fn waits_once(event: u64) -> ! {
    let mut one = [Wait { handle: event as u32, want: news::SET, got: 0 }];
    let _ = wait(&mut one, now() + 100_000);
    let _ = raw(call::END_THREAD, &[THERE.as_ptr() as u64]);
    unreachable!()
}

/// The kernel remembers who waits. Threads that ended must not fill its memory.
fn waited(_: &[u8]) {
    use core::sync::atomic::Ordering::SeqCst;
    let event = Handle(raw(call::EVENT, &[]).unwrap() as u32);
    let stack = memory(4 * PAGE).unwrap();
    let top = map(&stack, 4 * PAGE, right::READ | right::WRITE).unwrap() as u64 + 4 * PAGE as u64;
    let free = || raw(call::FREE, &[log().into()]).unwrap();
    let round = || {
        for _ in 0..1000 {
            THERE.store(1, SeqCst);
            raw(call::THREAD, &[waits_once as *const () as u64, top, event.0.into(), 0]).unwrap();
            while THERE.load(SeqCst) == 1 {
                let _ = raw(call::SLEEP_ON, &[THERE.as_ptr() as u64, 1, abi::NEVER]);
            }
        }
    };
    round();
    let before = free();
    (0..20).for_each(|_| round());
    assert!(free() + 5 > before, "{before} pages were free, and now {}", free());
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
