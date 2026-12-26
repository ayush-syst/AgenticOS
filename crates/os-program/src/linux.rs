//! Runs a program that was built for Linux. This code lies in the same program. Whenever the program
//! calls Linux, our kernel lets it go on here, and we do what Linux would do, with calls of our own.
//! We have no more rights than the program, so nobody has to trust us.
mod calls;
mod devices;
mod load;
mod online;
mod talk;

use crate::clients;
use crate::disk::SECTOR;
use crate::files::{self, Facts, how};
use crate::manager::find;
use crate::{Handle, Lock, Message, end, format, log, map, memory, now, pack, receive, say, send, sleep, unpack};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::arch::asm;
use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use devices::{Screen, Sound};
use os_core::abi::{error, right};
pub use devices::SOUND;
use talk::{Stream, Talk};

/// The numbers of Linux errors that we use here.
pub mod no {
    pub const NOT_FOUND: i64 = 2;
    pub const BROKEN: i64 = 5;
    pub const BAD_NUMBER: i64 = 9;
    pub const AGAIN: i64 = 11;
    pub const MEMORY: i64 = 12;
    pub const ACCESS: i64 = 13;
    pub const ADDRESS: i64 = 14;
    pub const NOT_A_FOLDER: i64 = 20;
    pub const WRONG: i64 = 22;
    pub const TOO_MANY: i64 = 24;
    pub const NOT_A_SCREEN: i64 = 25;
    pub const NO_SEEK: i64 = 29;
    pub const RANGE: i64 = 34;
    pub const UNKNOWN: i64 = 38;
    pub const NO_ROOM: i64 = 28;
    pub const NOBODY_READS: i64 = 32;
    pub const NO_SUCH_KIND: i64 = 97;
    pub const IN_USE: i64 = 98;
    pub const NOT_OURS: i64 = 99;
    pub const NO_WAY: i64 = 101;
    pub const CONNECTED: i64 = 106;
    pub const NOT_CONNECTED: i64 = 107;
    pub const NO_PARTNER: i64 = 89;
    pub const TOO_LONG: i64 = 90;
    pub const NOT_KNOWN: i64 = 92;
    pub const BROKEN_OFF: i64 = 104;
    pub const TIME: i64 = 110;
    pub const REFUSED: i64 = 111;
    pub const ALREADY: i64 = 114;
    pub const BEGINS: i64 = 115;
}

type Answer<T = u64> = Result<T, i64>;

/// What a program gets when it starts.
pub struct Start<'a> {
    /// Its name first, and then what stands behind it.
    pub words: &'a [&'a str],
    /// Such as "HOME=/home/Mascot".
    pub settings: &'a [&'a str],
    /// What it reads from and writes to at number 0. Else there is nothing.
    pub first: Option<Handle>,
    /// What it says about its mistakes is thrown away: there could be words of the user in it.
    pub quiet: bool,
    /// The files of our signed system. It can read those that lie in a folder there, such as the ears.
    pub system: Option<Handle>,
}

const ROLE: &[u8; 8] = b"linux\0\0\0";

/// The first message for a new program with this helper in it. With it come the log, the program's
/// file and a channel to the manager. `started`: when the computer started, since 1970. `size`: of
/// the file that has the helper, in memory.
fn message(start: &Start, size: usize, started: u64) -> Vec<u8> {
    let mut all = ROLE.to_vec();
    all.extend(pack(&[size as u64, started, start.words.len() as u64, u64::from(start.quiet) | u64::from(start.first.is_some()) << 1]));
    for word in start.words.iter().chain(start.settings) {
        all.extend(word.as_bytes());
        all.push(0);
    }
    all
}

/// Starts a Linux program. `helper`: the file with this code in it. `manager`: its channel to the one
/// who gives it what it may use.
pub fn launch(helper: &[u8], file: &[u8], words: Start, started: u64, limit: usize, manager: Handle) -> Result<Handle, i64> {
    let code = memory(file.len())?;
    let at = map(&code, file.len(), right::READ | right::WRITE)?;
    // SAFETY: the memory is new and large enough, and nobody uses the address after this.
    unsafe {
        at.copy_from_nonoverlapping(file.as_ptr(), file.len());
        crate::unmap(at, file.len())?;
    }
    let size = os_core::image::size(helper).ok_or(error::VALUE)?.all;
    let [here, there] = crate::channel()?;
    let first = message(&words, size, started);
    let mut things = vec![crate::log_copy()?, code, manager];
    things.extend(words.first);
    things.extend(words.system);
    send(&here, &first, things)?;
    crate::start(words.words.first().unwrap_or(&"?"), helper, limit, there)
}

/// One open thing of the program.
enum What {
    /// Goes to our log, line by line.
    Out(Lock<Vec<u8>>),
    /// Nothing comes from there, and what goes there is gone.
    Nothing,
    Random,
    /// A file that we make, and how much of it was read.
    Text(Vec<u8>, Lock<usize>),
    /// A file of our system.
    Part(&'static [u8], Lock<usize>),
    Sound(Sound),
    /// A whole disk, only to read: its size, and where the program is.
    Disk(Lock<clients::Disk<'static>>, u64, Lock<u64>),
    File(File),
    Talk(Talk),
    Screen(Screen),
}

struct File {
    /// Its number at the program that keeps the files.
    number: u64,
    folder: bool,
    /// How it was opened.
    flags: u64,
    at: Lock<u64>,
    path: Vec<u8>,
    /// The last name that somebody read from this folder.
    last: Lock<Vec<u8>>,
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = linux().files(&[files::CLOSE, self.number], b"");
    }
}

#[derive(Clone)]
struct Open {
    what: Arc<What>,
    /// Another program that this one starts does not get it.
    own: bool,
}

struct Linux {
    manager: Handle,
    name: Vec<u8>,
    started: u64,
    files: Lock<Option<Handle>>,
    /// To the program that brings others together.
    talk: Lock<Option<Handle>>,
    /// To the program that speaks with the internet.
    net: Lock<Option<Handle>>,
    /// To each sound card. Its speaker and its microphone share the line.
    sound: Lock<Vec<Option<Handle>>>,
    system: &'static [u8],
    open: Lock<Vec<Option<Open>>>,
    folder: Lock<Vec<u8>>,
    mask: AtomicU32,
    /// The stacks for our own work, one for each thread. They are used again.
    stacks: Lock<Vec<usize>>,
    last: AtomicU32,
    threads: AtomicU32,
    /// Signals that the program does not want to hear.
    ignored: AtomicU64,
    /// Calls that we did not know, one bit each. So each is reported once.
    unknown: [AtomicU64; 8],
}

static THE: AtomicPtr<Linux> = AtomicPtr::new(core::ptr::null_mut());

fn linux() -> &'static Linux {
    // SAFETY: `run` puts it there before the program starts, and nobody takes it away.
    unsafe { &*THE.load(Ordering::Acquire) }
}

/// What the program had in its registers when it called.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Moment {
    what: u64,
    with: [u64; 6],
    back: u64,
    stack: u64,
}

/// What we know about a thread. It lies at the end of its stack for our work.
#[repr(C, align(16))]
struct Thread {
    /// 0: the thread is gone, and the stack is free.
    used: AtomicU32,
    id: u32,
    /// Where we write a zero when it ends.
    clear: AtomicU64,
    child: Moment,
}

const STACK: usize = 128 << 10;

// The kernel sends us here, on our own stack. All registers are still those of the program, but "rcx"
// has the place to go back to, and "r11" its stack. Linux may change these two as well.
#[cfg(target_os = "uefi")]
core::arch::global_asm!(
    ".balign 16",
    ".globl linux_call",
    "linux_call:",
    "push r11", "push rcx", "push r9", "push r8", "push r10", "push rdx", "push rsi", "push rdi", "push rax",
    "mov rdi, rsp",
    "push rbp",
    "mov rbp, rsp",
    "sub rsp, 512",
    "and rsp, -16",
    "fxsave64 [rsp]",
    "cld",
    "call {call}",
    "fxrstor64 [rsp]",
    "mov rsp, rbp",
    "pop rbp",
    "add rsp, 8",
    "pop rdi", "pop rsi", "pop rdx", "pop r10", "pop r8", "pop r9", "pop rcx", "pop r11",
    "mov rsp, r11",
    "jmp rcx",
    call = sym call,
);

#[cfg(target_os = "uefi")]
unsafe extern "C" {
    static linux_call: u8;
}

#[cfg_attr(not(target_os = "uefi"), expect(dead_code))]
extern "sysv64" fn call(m: &Moment) -> u64 {
    // SAFETY: the kernel put us on the stack of this thread, and `Moment` is the first thing there.
    let thread = unsafe { &*(&raw const *m).add(1).cast::<Thread>() };
    match calls::call(m, thread) {
        Ok(n) => n,
        Err(e) => -e as u64,
    }
}

/// Goes to the program.
///
/// # Safety
/// The addresses have to be good.
unsafe fn go(m: &Moment) -> ! {
    let [a, b, c, d, e, f] = m.with;
    // SAFETY: our own stack is empty from here on. The next call begins at its end.
    unsafe {
        asm!("mov rsp, r11", "xor eax, eax", "xor ebp, ebp", "jmp rcx", in("rcx") m.back, in("r11") m.stack,
            in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f, options(noreturn))
    }
}

/// Runs in a program of its own. `m`: see `message`.
pub fn run(m: Message) -> ! {
    match start(m) {
        Err(e) => {
            say!("I can't start this program: {e}");
            end(127)
        }
        Ok(m) => {
            // SAFETY: `start` made it.
            unsafe { go(&m) }
        }
    }
}

fn start(m: Message) -> Result<Moment, &'static str> {
    const WRONG: &str = "the first message is wrong";
    const FULL: &str = "there is not enough memory";
    let ([size, started, words, how], rest) = unpack::<4>(m.bytes.get(ROLE.len()..).ok_or(WRONG)?).ok_or(WRONG)?;
    let mut things = m.handles.into_iter();
    let (file, manager) = (things.next().ok_or(WRONG)?, things.next().ok_or(WRONG)?);
    let mut all: Vec<&[u8]> = rest.split_inclusive(|c| *c == 0).collect();
    let settings = all.split_off(all.len().min(words as usize));
    let name = all.first().map(|n| n[..n.len() - 1].to_vec()).unwrap_or_default();
    let open = |what| Some(Open { what: Arc::new(what), own: false });
    let out = || open(What::Out(Lock::new(vec![])));
    let first = if how & 2 != 0 { things.next() } else { None };
    let first = open(first.map_or(What::Nothing, |h| What::Talk(Talk::of(Stream::new(h, true, true)))));
    let system = match things.next() {
        Some(all) => {
            let size = crate::size(&all).map_err(|_| WRONG)?;
            // SAFETY: nobody can change it, and it stays there as long as we do.
            unsafe { core::slice::from_raw_parts(map(&all, size, right::READ).map_err(|_| WRONG)?, size) }
        }
        None => &[],
    };
    let the = Linux {
        manager,
        name,
        started,
        files: Lock::new(None),
        talk: Lock::new(None),
        net: Lock::new(None),
        sound: Lock::new(vec![]),
        system,
        open: Lock::new(vec![first, out(), if how & 1 != 0 { open(What::Nothing) } else { out() }]),
        folder: Lock::new(b"/".to_vec()),
        mask: AtomicU32::new(0o022),
        stacks: Lock::new(vec![]),
        last: AtomicU32::new(calls::PROGRAM),
        threads: AtomicU32::new(1),
        ignored: AtomicU64::new(0),
        unknown: Default::default(),
    };
    THE.store(Box::into_raw(Box::new(the)), Ordering::Release);
    let there = load::load(&file)?;
    drop(file);
    let stack = load::stack(&there, &all, &settings).ok_or(FULL)?;
    let own = linux().stack(calls::PROGRAM).ok_or(FULL)?;
    #[cfg(target_os = "uefi")]
    ask!(HELPER, crate::PROGRAM, size, &raw const linux_call as u64).map_err(|_| WRONG)?;
    let _ = size;
    ask!(HELPER_STACK, own as *const Thread as u64).map_err(|_| WRONG)?;
    Ok(Moment { back: there.first, stack, ..Default::default() })
}

impl Linux {
    /// A stack for our work for a new thread with this number.
    fn stack(&self, id: u32) -> Option<&'static mut Thread> {
        self.stacks.with(|all| {
            // SAFETY: these stay for ever, and the kernel writes the zero when nobody uses them.
            let free = all.iter().find(|at| unsafe { (*(**at as *const Thread)).used.load(Ordering::Acquire) } == 0).copied();
            let at = match free {
                Some(at) => at,
                None => {
                    let place = map(&memory(STACK).ok()?, STACK, right::READ | right::WRITE).ok()? as usize;
                    let at = place + STACK - size_of::<Thread>();
                    all.push(at);
                    at
                }
            };
            let new = Thread { used: AtomicU32::new(1), id, clear: AtomicU64::new(0), child: Moment::default() };
            // SAFETY: it is large enough, and now only this thread uses it.
            unsafe {
                (at as *mut Thread).write(new);
                Some(&mut *(at as *mut Thread))
            }
        })
    }

    /// Asks the program that keeps the files.
    fn files(&self, numbers: &[u64], bytes: &[u8]) -> Answer<Vec<u8>> {
        self.files.with(|channel| {
            if channel.is_none() {
                *channel = find(&self.manager, "files0").ok().and_then(|all| all.into_iter().next());
            }
            let to = channel.as_ref().ok_or(no::ACCESS)?;
            let mut all = pack(numbers);
            all.extend(bytes);
            match send(to, &all, vec![]).and_then(|()| receive(to)) {
                Ok(mut m) => match unpack::<1>(&m.bytes) {
                    Some(([0], _)) => Ok(m.bytes.split_off(8)),
                    Some(([e], _)) => Err(e as i64),
                    None => Err(no::BROKEN),
                },
                Err(e) => {
                    if e == error::CLOSED {
                        *channel = None;
                    }
                    Err(no::BROKEN)
                }
            }
        })
    }

    fn facts(&self, number: u64, follow: bool, path: &[u8]) -> Answer<Facts> {
        if let (files::BY_PATH, Some(part)) = (number, self.part(path)) {
            return Ok(Facts::of_system(part.len()));
        }
        Facts::read(&self.files(&[files::LOOK, number, follow.into()], path)?).ok_or(no::BROKEN)
    }

    fn get(&self, number: u64) -> Answer<Arc<What>> {
        self.open.with(|all| all.get(number as usize)?.as_ref().map(|o| o.what.clone())).ok_or(no::BAD_NUMBER)
    }

    /// Gives something the first free number from `from` on.
    fn put(&self, new: Open, from: usize) -> Answer {
        self.open.with(|all| {
            let n = (from..all.len()).find(|n| all[*n].is_none()).unwrap_or(all.len().max(from));
            if n >= 1024 {
                return Err(no::TOO_MANY);
            }
            all.resize(all.len().max(n + 1), None);
            all[n] = Some(new);
            Ok(n as u64)
        })
    }

    /// Writes what is left of the last lines.
    fn flush(&self) {
        let all = self.open.with(|all| all.clone());
        for o in all.into_iter().flatten() {
            if let What::Out(line) = &*o.what {
                line.with(|line| {
                    print(line);
                    line.clear();
                });
            }
        }
    }

    /// A file in a folder of our system.
    fn part(&self, path: &[u8]) -> Option<&'static [u8]> {
        let name = core::str::from_utf8(path).ok()?.strip_prefix('/').filter(|n| n.contains('/'))?;
        os_core::archive::file(self.system, name)
    }

    fn open(&'static self, path: Vec<u8>, flags: u64, mode: u64) -> Answer {
        let has = |bit: u64| flags & bit != 0;
        let what = match &path[..] {
            b"/dev/null" => What::Nothing,
            b"/dev/urandom" | b"/dev/random" => What::Random,
            _ if let Some(device) = devices::open(&path) => device?,
            _ if let Some(name) = path.strip_prefix(b"/dev/").filter(|n| n.starts_with(b"disk")) => {
                let mut disk = clients::Disk::new(&self.manager, &text(name)).map_err(|_| no::NOT_FOUND)?;
                let size = disk.info().map_err(|_| no::BROKEN)?.0 * SECTOR as u64;
                What::Disk(Lock::new(disk), size, Lock::new(0))
            }
            // What is free in the whole computer.
            b"/proc/meminfo" => What::Text(format!("MemAvailable: {} kB\n", ask!(FREE, log()).unwrap_or(0) * 4).into_bytes(), Lock::new(0)),
            _ if let Some(part) = self.part(&path) => What::Part(part, Lock::new(0)),
            _ if let Some(text) = online::file(&path) => What::Text(text?, Lock::new(0)),
            _ => {
                let kinds = [
                    (flags & 3 != 1, how::READ),
                    (flags & 3 != 0, how::WRITE),
                    (has(0o100), how::NEW),
                    (flags & 0o300 == 0o300, how::ONLY_NEW),
                    (has(0o1000), how::EMPTY),
                    (has(0o400_000), how::NO_LINK),
                ];
                let ours = kinds.iter().filter(|k| k.0).fold(0, |all, k| all | k.1);
                let mode = mode & !u64::from(self.mask.load(Ordering::Relaxed));
                let ([number, kind], _) = unpack(&self.files(&[files::OPEN, ours, mode], &path)?).ok_or(no::BROKEN)?;
                let folder = kind == files::FOLDER_KIND;
                let file = File { number, folder, flags, at: Lock::new(0), path, last: Lock::new(vec![]) };
                if has(0o200_000) && !folder {
                    return Err(no::NOT_A_FOLDER);
                }
                What::File(file)
            }
        };
        self.put(Open { what: Arc::new(what), own: has(0o2_000_000) }, 0)
    }
}

/// One line for the log. The kernel puts the name of the program before it.
fn print(line: &[u8]) {
    for part in line.chunks(4000) {
        let _ = ask!(SAY, log(), part.as_ptr(), part.len());
    }
}

fn random(to: &mut [u8]) -> Answer<()> {
    crate::random(to).map_err(|_| no::BROKEN)
}

/// Until when to sleep. `at`: a Linux time.
fn until(time: [i64; 2], from: u64) -> u64 {
    from.saturating_add((time[0].max(0) as u64).saturating_mul(1_000_000_000)).saturating_add(time[1].max(0) as u64)
}

/// The number of an error of our kernel, in Linux.
fn error_of(e: i64) -> i64 {
    match e {
        error::MEMORY => no::MEMORY,
        error::ADDRESS => no::ADDRESS,
        error::RIGHT => no::ACCESS,
        error::TIME => no::TIME,
        error::CHANGED => no::AGAIN,
        _ => no::WRONG,
    }
}

fn text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into()
}

fn sleep_until(until: u64) {
    sleep(until.saturating_sub(now()));
}
