//! The calls of Linux that we know, by their numbers.
use super::online::Place;
use super::talk::{IN, OUT, Talk};
use super::{Answer, File, Moment, Open, Thread, What, error_of, go, linux, no, print, random, sleep_until, text, until};
use crate::disk::{self, SECTOR};
use crate::files::{self, AT_END, BY_PATH, Facts, NOW};
use crate::{end, map, memory, now, say, sleep, unpack, wait};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::slice::{from_raw_parts, from_raw_parts_mut};
use core::sync::atomic::Ordering;
use os_core::abi::{NEVER, SECOND, right};
use os_core::pages::PAGE;

/// The program's own number, and also the one of its first thread. And the number of its user.
pub const PROGRAM: u32 = 100;
pub const USER: u64 = 1000;

/// "This folder" in calls that take a folder.
const HERE: u64 = -100i64 as u64;

// The program gave us these addresses, and they are its own. If they are wrong, it ends as if it had
// used them itself.
fn bytes(at: u64, count: u64) -> &'static [u8] {
    // SAFETY: see above.
    if count == 0 { &[] } else { unsafe { from_raw_parts(at as *const u8, count as usize) } }
}

fn bytes_mut(at: u64, count: u64) -> &'static mut [u8] {
    // SAFETY: see above.
    if count == 0 { &mut [] } else { unsafe { from_raw_parts_mut(at as *mut u8, count as usize) } }
}

fn put<T>(at: u64, value: T) {
    if at != 0 {
        // SAFETY: see above.
        unsafe { (at as *mut T).write_unaligned(value) }
    }
}

fn get<T: Copy>(at: u64) -> T {
    // SAFETY: see above. Only for numbers.
    unsafe { (at as *const T).read_unaligned() }
}

/// The text that begins there and ends with a zero.
fn word(at: u64) -> Answer<Vec<u8>> {
    if at == 0 {
        return Err(no::ADDRESS);
    }
    let end = (0..).find(|n| get::<u8>(at + n) == 0).unwrap_or(0);
    Ok(bytes(at, end).to_vec())
}

/// A whole path. `folder`: where it begins if it is not whole.
fn path(folder: u64, at: u64) -> Answer<Vec<u8>> {
    let path = word(at)?;
    if path.is_empty() {
        return Err(no::NOT_FOUND);
    }
    if path.starts_with(b"/") {
        return Ok(path);
    }
    let mut all = if folder as i32 as u64 == HERE {
        linux().folder.with(|f| f.clone())
    } else {
        file(folder, |f| if f.folder { Ok(f.path.clone()) } else { Err(no::NOT_A_FOLDER) })?
    };
    all.push(b'/');
    all.extend(path);
    Ok(all)
}

fn file<T>(number: u64, what: impl FnOnce(&File) -> Answer<T>) -> Answer<T> {
    match &*linux().get(number)? {
        What::File(f) => what(f),
        _ => Err(no::WRONG),
    }
}

/// Asks the program that keeps the files.
fn ask(numbers: &[u64], bytes: &[u8]) -> Answer<Vec<u8>> {
    linux().files(numbers, bytes)
}

fn done(answer: Answer<Vec<u8>>) -> Answer {
    answer.map(|_| 0)
}

/// Two paths, or anything else, in one request.
fn two(numbers: &[u64], first: &[u8], second: &[u8]) -> Answer {
    done(ask(&[numbers, &[first.len() as u64]].concat(), &[first, second].concat()))
}

pub fn call(m: &Moment, thread: &Thread) -> Answer {
    let l = linux();
    let [a, b, c, d, e, f] = m.with;
    let own_mode = |mode: u64| mode & !u64::from(l.mask.load(Ordering::Relaxed));
    match m.what {
        // Reading and writing.
        0 => read(a, None, bytes_mut(b, c)),
        1 => write(a, None, bytes(b, c)),
        17 => read(a, Some(d), bytes_mut(b, c)),
        18 => write(a, Some(d), bytes(b, c)),
        19 | 20 => {
            let mut all = 0;
            for n in 0..c.min(1024) {
                let [at, size] = get::<[u64; 2]>(b + 16 * n);
                let one = if m.what == 19 { read(a, None, bytes_mut(at, size)) } else { write(a, None, bytes(at, size)) };
                match one {
                    Ok(n) if n < size => return Ok(all + n),
                    Ok(n) => all += n,
                    Err(e) => return if all == 0 { Err(e) } else { Ok(all) },
                }
            }
            Ok(all)
        }
        8 if let What::Disk(_, size, at) = &*l.get(a)? => at.with(|at| {
            let from = [0, *at, *size].get(c as usize).copied().ok_or(no::WRONG)?;
            *at = from.checked_add_signed(b as i64).ok_or(no::WRONG)?;
            Ok(*at)
        }),
        8 => file(a, |f| {
            let from = match c {
                0 => 0,
                1 => f.at.with(|at| *at),
                2 => l.facts(f.number, true, b"")?.size,
                _ => return Err(no::WRONG),
            };
            let to = from.checked_add_signed(b as i64).filter(|to| *to <= i64::MAX as u64).ok_or(no::WRONG)?;
            f.at.with(|at| *at = to);
            if f.folder && to == 0 {
                f.last.with(Vec::clear);
            }
            Ok(to)
        })
        .map_err(|e| if e == no::WRONG && !matches!(l.get(a).as_deref(), Ok(What::File(_))) { no::NO_SEEK } else { e }),
        74 | 75 => file(a, |f| done(ask(&[files::KEEP, f.number], b""))),
        76 => {
            let n = l.open(path(HERE, a)?, 1, 0)?;
            let answer = file(n, |f| done(ask(&[files::CUT, f.number, b], b"")));
            close(n)?;
            answer
        }
        77 => file(a, |f| done(ask(&[files::CUT, f.number, b], b""))),

        73 => lock(a, b),

        // Pipes, and calls inside this computer.
        22 | 293 => two_ends(false, a, if m.what == 22 { 0 } else { b }),
        53 => match (a, b & 0xF) {
            (1, 1) => two_ends(true, d, b),
            _ => Err(no::NO_SUCH_KIND),
        },
        41 => match (a, b & 0xF) {
            // Calls that keep all in order, and single packets. Only with the old kind of address.
            (2, 1) => add(Talk::socket(), b),
            (2, 2) => add(Talk::mail(), b),
            _ => Err(no::NO_SUCH_KIND),
        },
        42 => {
            let to = address(b, c)?;
            talk(a, |t| t.call(to))
        }
        43 | 288 => {
            let s = talk(a, Talk::accept)?;
            put_address(b, c, s.places[1]);
            add(Talk::of(s), if m.what == 43 { 0 } else { d })
        }
        44 => talk(a, |t| send(t, &[bytes(b, c)], if e == 0 { None } else { Some(address(e, f)?) })),
        45 => talk(a, |t| {
            let (n, from) = receive(t, &mut [bytes_mut(b, c)], d)?;
            if let Some(from) = from {
                put_address(e, f, from);
            }
            Ok(n.min(c))
        }),
        // The same in several parts. In front are the address, its size, the parts and their number.
        46 | 47 => talk(a, |t| {
            let [at, size, parts, count] = get::<[u64; 4]>(b);
            if count > 1024 {
                return Err(no::TOO_LONG);
            }
            let parts = (0..count).map(|n| get::<[u64; 2]>(parts + 16 * n));
            if m.what == 46 {
                let to = if at == 0 || size as u32 == 0 { None } else { Some(address(at, size & 0xFFFF_FFFF)?) };
                return send(t, &parts.map(|[at, size]| bytes(at, size)).collect::<Vec<_>>(), to);
            }
            let mut parts: Vec<_> = parts.map(|[at, size]| bytes_mut(at, size)).collect();
            let room = parts.iter().map(|p| p.len() as u64).sum();
            let (n, from) = receive(t, &mut parts, c)?;
            match from {
                Some(from) => put_address(at, b + 8, from),
                None => put(b + 8, 0u32),
            }
            // Nothing else came with it. 0x20: there was more than fits.
            put(b + 40, [0u64, if n > room { 0x20 } else { 0 }]);
            Ok(n.min(room))
        }),
        48 => talk(a, |t| t.end(b)),
        49 => {
            let (at, port) = address(b, c)?;
            // Also "all addresses" means only this computer.
            talk(a, |t| match t.post() {
                // The network chooses the port.
                Some(m) => m.and(if at == [0; 4] && port == 0 { Ok(0) } else { Err(no::NOT_OURS) }),
                None if at[0] == 127 || at == [0; 4] => t.bind(port),
                None => Err(no::WRONG),
            })
        }
        50 => talk(a, Talk::listen),
        51 | 52 => talk(a, |t| {
            let (mine, other) = t.places();
            put_address(b, c, if m.what == 51 { mine } else { other.ok_or(no::NOT_CONNECTED)? });
            Ok(0)
        }),
        54 => talk(a, |t| {
            // Then it calls in the usual way.
            if (b, c) == (6, 30) {
                return Err(no::NOT_KNOWN);
            }
            // How long it waits. All other wishes change nothing for us.
            if b == 1 && let Some(n) = [20, 21].iter().position(|w| *w == c) {
                let time: [i64; 2] = get(d);
                t.limits[n].store(until([time[0], time[1] * 1000], 0), Ordering::Relaxed);
            }
            Ok(0)
        }),
        55 => talk(a, |t| {
            if let Some(n) = [20, 21].iter().position(|w| b == 1 && *w == c) {
                let time = t.limits[n].load(Ordering::Relaxed);
                put(d, [time / SECOND, time % SECOND / 1000]);
                put(e, 16u32);
            } else {
                // The only error that waits for somebody is about a call to the outside.
                put(d, if (b, c) == (1, 4) { t.trouble() as u32 } else { 0 });
                put(e, 4u32);
            }
            Ok(0)
        }),

        // Open things.
        2 => l.open(path(HERE, a)?, b, c),
        85 => l.open(path(HERE, a)?, 0o1101, b),
        257 => l.open(path(a, b)?, c, d),
        3 => close(a),
        32 => l.put(Open { what: l.get(a)?, own: false }, 0),
        33 | 292 => {
            let what = l.get(a)?;
            if a == b {
                return if m.what == 33 { Ok(b) } else { Err(no::WRONG) };
            }
            if b >= 1024 {
                return Err(no::BAD_NUMBER);
            }
            let _ = close(b);
            l.put(Open { what, own: m.what == 292 && c & 0o2_000_000 != 0 }, b as usize)
        }
        72 => match b {
            0 | 1030 => l.put(Open { what: l.get(a)?, own: b == 1030 }, c as usize),
            1 | 2 => l.open.with(|all| {
                let o = all.get_mut(a as usize).and_then(Option::as_mut).ok_or(no::BAD_NUMBER)?;
                if b == 2 {
                    o.own = c & 1 != 0;
                    return Ok(0);
                }
                Ok(o.own.into())
            }),
            3 => match &*l.get(a)? {
                What::File(f) => Ok(f.flags & !0o2_001_700),
                What::Out(_) => Ok(1),
                What::Talk(t) => Ok(2 | if t.quick.load(Ordering::Relaxed) { QUICK } else { 0 }),
                _ => Ok(2),
            },
            4 => {
                if let What::Talk(t) = &*l.get(a)? {
                    t.quick.store(c & QUICK != 0, Ordering::Relaxed);
                }
                Ok(0)
            }
            _ => unknown(m),
        },
        16 => match &*l.get(a)? {
            What::Screen(s) => {
                let (all, size) = s.facts(b).ok_or(no::NOT_A_SCREEN)?;
                // SAFETY: only numbers.
                bytes_mut(c, size as u64).copy_from_slice(&unsafe { all.align_to::<u8>() }.1[..size]);
                Ok(0)
            }
            What::Sound(s) => s.ask(b, &mut |at, size| {
                let from = c.checked_add(at).ok_or(no::ADDRESS)?;
                Ok(bytes_mut(from, size))
            }),
            What::Talk(t) if b == 0x5421 => {
                t.quick.store(get::<u32>(c) != 0, Ordering::Relaxed);
                Ok(0)
            }
            What::Talk(t) => match t.stream().ok().and_then(|s| s.device) {
                Some(device) => super::devices::ask(device, b, &mut |all| bytes_mut(c, all.len() as u64).copy_from_slice(all)),
                None => Err(no::NOT_A_SCREEN),
            },
            _ => Err(no::NOT_A_SCREEN),
        },
        7 => poll(a, b, if (c as i32) < 0 { NEVER } else { now() + (c as i32 as u64) * 1_000_000 }),
        271 => poll(a, b, if c == 0 { NEVER } else { until(get(c), now()) }),

        // Facts about files.
        4 | 6 => l.facts(BY_PATH, m.what == 4, &path(HERE, a)?).map(|f| stat(b, &f)),
        5 => stat_open(a, b),
        262 => {
            if d & 0x1000 != 0 && word(b)?.is_empty() {
                return stat_open(a, c);
            }
            l.facts(BY_PATH, d & 0x100 == 0, &path(a, b)?).map(|f| stat(c, &f))
        }
        21 | 269 | 439 => {
            let (folder, name, need) = if m.what == 21 { (HERE, a, b) } else { (a, b, c) };
            done(ask(&[files::MAY, need >> 1 & 1], &path(folder, name)?))
        }
        137 | 138 => {
            if m.what == 137 {
                l.facts(BY_PATH, true, &path(HERE, a)?)?;
            } else {
                l.get(a)?;
            }
            let ([all, free, disk], _) = unpack(&ask(&[files::SPACE], b"")?).ok_or(no::BROKEN)?;
            let page = PAGE as u64;
            // Some programs want to know if it is a disk ("ext") or only memory ("tmpfs").
            put(b, [if disk == 1 { 0xEF53 } else { 0x0102_1994 }, page, all / page, free / page, free / page, 1 << 20, 1 << 20, 0, 255, page, 0, 0, 0, 0, 0]);
            Ok(0)
        }
        217 => list(a, bytes_mut(b, c)),

        // Names of files.
        82 => two(&[files::RENAME, 0], &path(HERE, a)?, &path(HERE, b)?),
        264 | 316 => match if m.what == 264 { 0 } else { e } {
            keep @ 0..=1 => two(&[files::RENAME, keep], &path(a, b)?, &path(c, d)?),
            _ => Err(no::WRONG),
        },
        83 => done(ask(&[files::FOLDER, own_mode(b)], &path(HERE, a)?)),
        258 => done(ask(&[files::FOLDER, own_mode(c)], &path(a, b)?)),
        84 => done(ask(&[files::REMOVE, 1], &path(HERE, a)?)),
        87 => done(ask(&[files::REMOVE, 0], &path(HERE, a)?)),
        263 => done(ask(&[files::REMOVE, c >> 9 & 1], &path(a, b)?)),
        86 => two(&[files::LINK], &path(HERE, a)?, &path(HERE, b)?),
        265 => two(&[files::LINK], &path(a, b)?, &path(c, d)?),
        88 => two(&[files::SOFT_LINK], &word(a)?, &path(HERE, b)?),
        266 => two(&[files::SOFT_LINK], &word(a)?, &path(b, c)?),
        89 | 267 => {
            let (folder, name, to, size) = if m.what == 89 { (HERE, a, b, c) } else { (a, b, c, d) };
            let path = path(folder, name)?;
            let answer = if path == b"/proc/self/exe" { l.name.clone() } else { ask(&[files::READ_LINK], &path)? };
            let count = answer.len().min(size as usize);
            bytes_mut(to, count as u64).copy_from_slice(&answer[..count]);
            Ok(count as u64)
        }
        90 => done(ask(&[files::RIGHTS, BY_PATH, b], &path(HERE, a)?)),
        268 | 452 => done(ask(&[files::RIGHTS, BY_PATH, c], &path(a, b)?)),
        91 => file(a, |f| done(ask(&[files::RIGHTS, f.number, b], b""))),
        280 => {
            // The time of the last use is not kept. Only the one of the last change counts.
            let [s, n] = if c == 0 { [0, (1 << 30) - 1] } else { get::<[i64; 2]>(c + 16) };
            let time = match n {
                0x3FFF_FFFE => return Ok(0),
                0x3FFF_FFFF => NOW,
                _ => until([s, n], 0),
            };
            if b == 0 { file(a, |f| done(ask(&[files::TIME, f.number, time, 1], b""))) } else { done(ask(&[files::TIME, BY_PATH, time, u64::from(d & 0x100 == 0)], &path(a, b)?)) }
        }
        79 => l.folder.with(|f| {
            if f.len() as u64 >= b {
                return Err(no::RANGE);
            }
            bytes_mut(a, f.len() as u64).copy_from_slice(f);
            put(a + f.len() as u64, 0u8);
            Ok(f.len() as u64 + 1)
        }),
        80 => {
            let n = l.open(path(HERE, a)?, 0o200_000, 0)?;
            let real = file(n, |f| whole(&f.path));
            close(n)?;
            let real = real?;
            l.folder.with(|f| *f = real);
            Ok(0)
        }
        95 => Ok(l.mask.swap(a as u32 & 0o777, Ordering::Relaxed).into()),

        // Memory.
        9 => {
            if d & 0x20 == 0 {
                return Err(19); // no files here
            }
            let rights = rights(c)?;
            let size = b.checked_next_multiple_of(PAGE as u64).filter(|s| *s != 0).ok_or(no::WRONG)?;
            let new = memory(size as usize).map_err(error_of)?;
            let at = if d & 0x10 != 0 {
                if a == 0 {
                    return Err(no::WRONG);
                }
                ask!(UNMAP, 0, a, size).map_err(error_of)?;
                a
            } else {
                0
            };
            ask!(MAP, 0, new.0, 0, at, size, rights).map_err(|_| no::MEMORY)
        }
        10 => {
            let rights = rights(c)?;
            if b == 0 { Ok(0) } else { ask!(PROTECT, 0, a, b, rights).map_err(error_of) }
        }
        11 => ask!(UNMAP, 0, a, b).map_err(error_of),
        12 => Ok(0), // there is no such memory, so the program takes the other way
        25 => {
            let [old, new] = [b, c].map(|n| n.next_multiple_of(PAGE as u64));
            if new == 0 || old == 0 || d & !1 != 0 {
                return Err(no::WRONG);
            }
            if new < old {
                ask!(UNMAP, 0, a + new, old - new).map_err(error_of)?;
            }
            if new <= old {
                return Ok(a);
            }
            if d & 1 == 0 {
                return Err(no::MEMORY);
            }
            let to = map(&memory(new as usize).map_err(error_of)?, new as usize, right::READ | right::WRITE).map_err(|_| no::MEMORY)?;
            // SAFETY: the new place is ours alone, and the old one is the program's.
            unsafe { to.copy_from_nonoverlapping(a as *const u8, old as usize) };
            ask!(UNMAP, 0, a, old).map_err(error_of)?;
            Ok(to as u64)
        }
        28 if c == 4 => Err(no::WRONG), // these pages would have to be zero after this
        28 => Ok(0),

        // Time.
        228 => {
            let time = clock(a)?;
            put(b, [time / SECOND, time % SECOND]);
            Ok(0)
        }
        229 => {
            put(b, [0u64, 1]);
            Ok(0)
        }
        201 => {
            let time = (l.started + now()) / SECOND;
            put(a, time);
            Ok(time)
        }
        35 | 230 => {
            let (how, time) = if m.what == 35 { (0, a) } else { (b, c) };
            let from = match how & 1 {
                0 => now(),
                _ if a == 0 => 0u64.wrapping_sub(l.started),
                _ => 0,
            };
            let time: [i64; 2] = get(time);
            if time[0] < 0 || !(0..SECOND as i64).contains(&time[1]) {
                return Err(no::WRONG);
            }
            sleep_until(if from > u64::MAX / 2 { until(time, 0).saturating_sub(l.started) } else { until(time, from) });
            Ok(0)
        }
        24 => {
            sleep_until(0);
            Ok(0)
        }

        // Threads.
        56 => new_thread(m),
        202 => sleep_or_wake(m),
        218 => {
            thread.clear.store(a, Ordering::Relaxed);
            Ok(thread.id.into())
        }
        186 => Ok(thread.id.into()),
        60 if l.threads.fetch_sub(1, Ordering::AcqRel) > 1 => {
            let clear = thread.clear.load(Ordering::Relaxed);
            if clear != 0 {
                put(clear, 0u32);
                let _ = ask!(WAKE, clear, u64::MAX);
            }
            // From then on, somebody else can get this stack.
            let _ = ask!(END_THREAD, thread.used.as_ptr());
            Ok(0)
        }
        60 | 231 => leave(a & 0xFF),
        158 => match a {
            0x1002 => ask!(OWN_DATA, b).map_err(error_of),
            _ => Err(no::WRONG),
        },
        204 => {
            if b < 8 {
                return Err(no::WRONG);
            }
            put(c, u64::MAX >> (64 - crate::processors().clamp(1, 64)));
            Ok(8)
        }

        // Signals. Nobody sends any, so it is enough to remember which ones do no harm.
        13 => {
            if !(1..=64).contains(&a) {
                return Err(no::WRONG);
            }
            put(c, [0u64; 4]);
            if b != 0 {
                let bit = 1 << (a - 1);
                if get::<u64>(b) == 1 { l.ignored.fetch_or(bit, Ordering::Relaxed) } else { l.ignored.fetch_and(!bit, Ordering::Relaxed) };
            }
            Ok(0)
        }
        14 => {
            put(c, 0u64);
            Ok(0)
        }
        131 => {
            put(b, [0u64, 2, 0]);
            Ok(0)
        }
        62 | 200 | 234 => {
            let signal = if m.what == 234 { c } else { b };
            if m.what == 62 && ![0, PROGRAM as i32].contains(&(a as i32)) {
                return Err(3); // no such program
            }
            if signal == 0 || signal > 64 || l.ignored.load(Ordering::Relaxed) >> (signal - 1) & 1 == 1 {
                return Ok(0);
            }
            say!("{} ends itself with signal {signal}", text(&l.name));
            leave(128 + signal)
        }

        // Who we are.
        39 => Ok(PROGRAM.into()),
        110 => Ok(1),
        102 | 104 | 107 | 108 => Ok(USER),
        // Another user, other groups, or a network of its own: a program has only what it was given, so
        // there is nothing more to give away.
        105 | 106 | 116 | 272 => Ok(0),
        63 => {
            bytes_mut(a, 390).fill(0);
            for (n, one) in ["Linux", "mascot", "6.0.0", "our own kernel", "x86_64"].iter().enumerate() {
                bytes_mut(a + 65 * n as u64, one.len() as u64).copy_from_slice(one.as_bytes());
            }
            Ok(0)
        }
        97 | 302 => {
            put(if m.what == 97 { b } else { d }, match if m.what == 97 { a } else { b } {
                3 => [8 << 20, 8 << 20],
                7 => [1024, 1024],
                _ => [u64::MAX; 2],
            });
            Ok(0)
        }
        157 if a == 15 => Ok(0), // the name of a thread
        318 => {
            random(bytes_mut(a, b))?;
            Ok(b)
        }
        _ => unknown(m),
    }
}

fn unknown(m: &Moment) -> Answer {
    let l = linux();
    let bit = 1 << (m.what % 64);
    if l.unknown.get(m.what as usize / 64).is_none_or(|n| n.fetch_or(bit, Ordering::Relaxed) & bit == 0) {
        say!("a Linux call that we don't know: {} ({:x} {:x} {:x})", m.what, m.with[0], m.with[1], m.with[2]);
    }
    Err(no::UNKNOWN)
}

fn leave(code: u64) -> ! {
    linux().flush();
    end(code)
}

fn close(number: u64) -> Answer {
    // What goes away goes away after the lock.
    let old = linux().open.with(|all| all.get_mut(number as usize).and_then(Option::take)).ok_or(no::BAD_NUMBER)?;
    drop(old);
    Ok(0)
}

/// Reads from a text, at `at` or where the last one ended.
fn part_of(text: &[u8], place: &mut usize, at: Option<u64>, to: &mut [u8]) -> u64 {
    let rest = &text[at.map_or(*place, |at| at as usize).min(text.len())..];
    let count = to.len().min(rest.len());
    to[..count].copy_from_slice(&rest[..count]);
    if at.is_none() {
        *place += count;
    }
    count as u64
}

fn read(number: u64, at: Option<u64>, to: &mut [u8]) -> Answer {
    match &*linux().get(number)? {
        What::Nothing => Ok(0),
        What::Out(_) => Err(no::BAD_NUMBER),
        What::Random => random(to).map(|()| to.len() as u64),
        What::Text(text, place) => place.with(|place| Ok(part_of(text, place, at, to))),
        What::Part(all, place) => place.with(|place| Ok(part_of(all, place, at, to))),
        What::Sound(s) => s.read(to),
        What::Disk(disk, size, place) => place.with(|place| {
            let from = at.unwrap_or(*place).min(*size);
            let count = (to.len() as u64).min(size - from) as usize;
            let mut done = 0;
            while done < count {
                let (first, skip) = ((from + done as u64) / SECTOR as u64, (from + done as u64) as usize % SECTOR);
                let sectors = (skip + count - done).div_ceil(SECTOR).min(disk::MOST);
                let all = disk.with(|d| d.read(first, sectors)).map_err(|_| no::BROKEN)?;
                let part = all.get(skip..).ok_or(no::BROKEN)?;
                let part = &part[..part.len().min(count - done)];
                to[done..done + part.len()].copy_from_slice(part);
                done += part.len();
            }
            if at.is_none() {
                *place += count as u64;
            }
            Ok(count as u64)
        }),
        What::Talk(t) => if at.is_some() { Err(no::NO_SEEK) } else { t.read(to, false) },
        What::Screen(_) => Err(no::WRONG),
        What::File(f) => {
            let mut part = |from: u64| -> Answer<u64> {
                let mut done = 0;
                while done < to.len() {
                    let one = ask(&[files::READ, f.number, from + done as u64, (to.len() - done) as u64], b"")?;
                    if one.is_empty() {
                        break;
                    }
                    to[done..done + one.len()].copy_from_slice(&one);
                    done += one.len();
                }
                Ok(done as u64)
            };
            match at {
                Some(at) => part(at),
                None => f.at.with(|at| {
                    let n = part(*at)?;
                    *at += n;
                    Ok(n)
                }),
            }
        }
    }
}

fn write(number: u64, at: Option<u64>, from: &[u8]) -> Answer {
    match &*linux().get(number)? {
        What::Text(..) | What::Part(..) | What::Disk(..) => return Err(no::BAD_NUMBER),
        What::Sound(s) => return s.write(from),
        What::Nothing | What::Random => {}
        What::Talk(t) => return if at.is_some() { Err(no::NO_SEEK) } else { t.write(from) },
        What::Screen(s) => return s.write(at.ok_or(no::WRONG)?, from),
        What::Out(line) => line.with(|line| {
            for part in from.split_inclusive(|c| *c == b'\n') {
                line.extend(part);
                if part.ends_with(b"\n") || line.len() > 4000 {
                    print(line);
                    line.clear();
                }
            }
        }),
        What::File(f) => {
            let part = |from_: u64| -> Answer<(u64, u64)> {
                let (mut done, mut end) = (0, from_);
                for one in from.chunks(files::MOST) {
                    match ask(&[files::WRITE, f.number, if from_ == AT_END { AT_END } else { end }], one) {
                        Ok(answer) => end = unpack::<1>(&answer).ok_or(no::BROKEN)?.0[0],
                        Err(e) if done == 0 => return Err(e),
                        Err(_) => break,
                    }
                    done += one.len() as u64;
                }
                Ok((done, end))
            };
            let append = f.flags & 0o2000 != 0;
            return match at {
                Some(at) => part(if append { AT_END } else { at }).map(|(n, _)| n),
                None => f.at.with(|at| {
                    let (n, end) = part(if append { AT_END } else { *at })?;
                    if n > 0 {
                        *at = end;
                    }
                    Ok(n)
                }),
            };
        }
    }
    Ok(from.len() as u64)
}

const QUICK: u64 = 0o4000;

fn talk<T>(number: u64, what: impl FnOnce(&Talk) -> Answer<T>) -> Answer<T> {
    match &*linux().get(number)? {
        What::Talk(t) => what(t),
        _ => Err(88), // no socket
    }
}

/// Another open thing. `flags`: if it never waits, and if other programs don't get it.
fn add(t: Talk, flags: u64) -> Answer {
    t.quick.store(flags & QUICK != 0, Ordering::Relaxed);
    linux().put(Open { what: Arc::new(What::Talk(t)), own: flags & 0o2_000_000 != 0 }, 0)
}

fn two_ends(both: bool, to: u64, flags: u64) -> Answer {
    let [first, second] = Talk::pair(both)?;
    let first = add(first, flags)?;
    let second = add(second, flags).inspect_err(|_| _ = close(first))?;
    put(to, [first as u32, second as u32]);
    Ok(0)
}

/// The four numbers of the address, and the port.
fn address(at: u64, size: u64) -> Answer<([u8; 4], u16)> {
    if size < 8 {
        return Err(no::WRONG);
    }
    let [family, port]: [u16; 2] = get(at);
    if family == 2 { Ok((get(at + 4), u16::from_be(port))) } else { Err(no::NO_SUCH_KIND) }
}

/// All parts one behind the other, in one packet if `t` sends packets.
fn send(t: &Talk, parts: &[&[u8]], to: Option<Place>) -> Answer {
    match t.post() {
        Some(m) => m?.send(&parts.concat(), to),
        None if to.is_some() => Err(no::CONNECTED),
        None => t.write(&parts.concat()),
    }
}

/// How much came, and from whom if it is a packet. This can be more than there is room for.
fn receive(t: &Talk, parts: &mut [&mut [u8]], how: u64) -> Answer<(u64, Option<Place>)> {
    let Some(m) = t.post() else {
        // Less than all is fine, too.
        let Some(first) = parts.iter_mut().find(|p| !p.is_empty()) else { return Ok((0, None)) };
        return Ok((t.read(first, how & 2 != 0)?, None));
    };
    // To look at a packet and leave it there: nobody needs this, so we don't pretend.
    if how & 2 != 0 {
        return Err(no::WRONG);
    }
    let (packet, from) = m?.receive(if how & 0x40 != 0 { 0 } else { t.patience(Some(0)) })?;
    let mut rest = &packet[..];
    for p in parts {
        let (now, later) = rest.split_at(p.len().min(rest.len()));
        p[..now.len()].copy_from_slice(now);
        rest = later;
    }
    Ok((packet.len() as u64, Some(from)))
}

fn put_address(to: u64, size: u64, (at, port): Place) {
    if to != 0 && size != 0 {
        let mut all = [0u8; 16];
        all[0] = 2;
        all[2..4].copy_from_slice(&port.to_be_bytes());
        all[4..8].copy_from_slice(&at);
        let count = get::<u32>(size).min(16);
        bytes_mut(to, count.into()).copy_from_slice(&all[..count as usize]);
        put(size, 16u32);
    }
}

fn poll(list: u64, count: u64, until: u64) -> Answer {
    if count > 64 {
        return Err(no::WRONG);
    }
    loop {
        // What we wait for stays open until we are done.
        let (mut sleep, mut open, mut keep, mut ready) = (vec![], vec![], vec![], 0);
        for at in (0..count).map(|n| list + 8 * n) {
            let (number, want): (i32, i16) = (get(at), get(at + 4));
            let got = match linux().get(number as u64) {
                _ if number < 0 => 0,
                Err(_) => 0x20,
                Ok(what) => {
                    let got = match &*what {
                        What::Talk(t) => t.ready(want, &mut sleep, &mut keep),
                        // Files and our log are always ready.
                        _ => want & (IN | OUT),
                    };
                    open.push(what);
                    got
                }
            };
            put(at + 6, got);
            ready += u64::from(got != 0);
        }
        if ready > 0 || now() >= until {
            return Ok(ready);
        }
        let _ = wait(&mut sleep, until);
    }
}

/// Takes a file for this program alone, or together with others who only read, or gives it back.
fn lock(number: u64, how: u64) -> Answer {
    let kind = match how & !4 {
        1 => 1,
        2 => 2,
        8 => 0,
        _ => return Err(no::WRONG),
    };
    loop {
        match file(number, |f| done(ask(&[files::LOCK, f.number, kind], b""))) {
            Err(no::AGAIN) if how & 4 == 0 => sleep(10_000_000),
            other => return other,
        }
    }
}

/// The names in a folder, as Linux gives them.
fn list(number: u64, to: &mut [u8]) -> Answer {
    file(number, |f| {
        if !f.folder {
            return Err(no::NOT_A_FOLDER);
        }
        f.last.with(|last| {
            let all = ask(&[files::LIST, f.number, to.len() as u64], last)?;
            let (mut rest, mut at) = (&all[..], 0);
            while let Some(([node, kind, count], more)) = unpack::<3>(rest) {
                let (name, next) = more.split_at_checked(count as usize).ok_or(no::BROKEN)?;
                let size = (19 + name.len() + 1).next_multiple_of(8);
                let Some(one) = to.get_mut(at..at + size) else { break };
                one.fill(0);
                one[..8].copy_from_slice(&node.to_le_bytes());
                one[8..16].copy_from_slice(&1u64.to_le_bytes());
                one[16..18].copy_from_slice(&(size as u16).to_le_bytes());
                one[18] = match kind {
                    files::FILE => 8,
                    files::FOLDER_KIND => 4,
                    _ => 10,
                };
                one[19..19 + name.len()].copy_from_slice(name);
                *last = name.to_vec();
                (at, rest) = (at + size, next);
            }
            if at == 0 && !all.is_empty() { Err(no::WRONG) } else { Ok(at as u64) }
        })
    })
}

fn stat_open(number: u64, to: u64) -> Answer {
    let l = linux();
    match &*l.get(number)? {
        What::File(f) => l.facts(f.number, true, b"").map(|f| stat(to, &f)),
        What::Part(all, _) => Ok(stat(to, &Facts::of_system(all.len()))),
        _ => {
            put(to, [0u8; 144]);
            put(to + 24, 0o020_666u32); // something like a screen
            Ok(0)
        }
    }
}

fn stat(to: u64, f: &Facts) -> u64 {
    let kind = match f.kind {
        files::FILE => 0o100_000,
        files::FOLDER_KIND => 0o040_000,
        _ => 0o120_000,
    };
    let time = [f.time / SECOND, f.time % SECOND];
    put(to, [0u8; 144]);
    put(to, [1, f.node, f.names, kind | f.mode | USER << 32, USER]);
    put(to + 48, [f.size, PAGE as u64, f.size.div_ceil(512)]);
    put(to + 72, [time, time, time]);
    0
}

/// A path without links, "." and "..".
fn whole(path: &[u8]) -> Answer<Vec<u8>> {
    let mut rest: Vec<Vec<u8>> = path.split(|c| *c == b'/').rev().map(<[u8]>::to_vec).collect();
    let mut way: Vec<Vec<u8>> = vec![];
    let join = |way: &[Vec<u8>]| way.iter().flat_map(|n| [&b"/"[..], n].concat()).collect::<Vec<u8>>();
    while let Some(name) = rest.pop() {
        match &name[..] {
            b"" | b"." => {}
            b".." => _ = way.pop(),
            _ => {
                way.push(name);
                // The one who keeps the files has gone this way already, so there is no endless link.
                if let Ok(to) = ask(&[files::READ_LINK], &join(&way)) {
                    if to.starts_with(b"/") { way.clear() } else { _ = way.pop() }
                    rest.extend(to.split(|c| *c == b'/').rev().map(<[u8]>::to_vec));
                }
            }
        }
    }
    Ok(if way.is_empty() { b"/".to_vec() } else { join(&way) })
}

/// What may be done with memory. Nobody can make new code.
fn rights(linux: u64) -> Answer<u32> {
    match linux {
        0 => Ok(0),
        1 => Ok(right::READ),
        2 | 3 => Ok(right::READ | right::WRITE),
        _ => Err(no::ACCESS),
    }
}

/// The time of a clock, in billionths of a second.
fn clock(which: u64) -> Answer {
    match which {
        0 | 5 | 11 => Ok(linux().started + now()),
        1..=4 | 6 | 7 => Ok(now()),
        _ => Err(no::WRONG),
    }
}

fn new_thread(m: &Moment) -> Answer {
    let [flags, stack, parent, child, own, _] = m.with;
    // Memory, files, signals and all else together. A new program is not possible yet.
    if flags & 0x1_0F00 != 0x1_0F00 || stack == 0 {
        return unknown(m);
    }
    let l = linux();
    let id = l.last.fetch_add(1, Ordering::Relaxed) + 1;
    let t = l.stack(id).ok_or(no::MEMORY)?;
    if flags & 0x20_0000 != 0 {
        t.clear.store(child, Ordering::Relaxed);
    }
    t.child = Moment { stack, ..*m };
    // It may already need this when it starts.
    if flags & 0x10_0000 != 0 {
        put(parent, id);
    }
    if flags & 0x100_0000 != 0 {
        put(child, id);
    }
    l.threads.fetch_add(1, Ordering::AcqRel);
    let own = if flags & 0x8_0000 != 0 { own } else { 0 };
    match ask!(THREAD, begin as *const () as u64, &raw const *t as u64, &raw const *t as u64, own) {
        Ok(_) => Ok(id.into()),
        Err(_) => {
            l.threads.fetch_sub(1, Ordering::AcqRel);
            t.used.store(0, Ordering::Release);
            Err(no::AGAIN)
        }
    }
}

/// The first of a new thread. It is on its stack for our work.
extern "efiapi" fn begin(t: &Thread) -> ! {
    let child = t.child;
    let _ = ask!(HELPER_STACK, &raw const *t as u64);
    // SAFETY: Linux would go on there, too.
    unsafe { go(&child) }
}

fn sleep_or_wake(m: &Moment) -> Answer {
    let [at, how, value, time, _, _] = m.with;
    let what = how & 0x7F;
    match what {
        0 | 9 => {
            let end = if time == 0 {
                NEVER
            } else {
                let time: [i64; 2] = get(time);
                match (what, how & 0x100) {
                    (0, _) => until(time, now()),
                    (_, 0) => until(time, 0),
                    _ => until(time, 0).saturating_sub(linux().started),
                }
            };
            ask!(SLEEP_ON, at, value & 0xFFFF_FFFF, end).map_err(error_of)
        }
        1 | 10 => ask!(WAKE, at, value as i32).map_err(error_of),
        // To move somebody to another place is only a way to save time. We wake them instead.
        3 => ask!(WAKE, at, u64::from(u32::MAX)).map_err(error_of),
        _ => unknown(m),
    }
}

