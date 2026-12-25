//! For programs that run on our own kernel: how to ask it for things. See `os_core::abi`.
#![cfg_attr(target_os = "uefi", no_std)]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU32, Ordering};
use os_core::abi::{self, Ended, GIFTS, MESSAGE, Wait, error, news, right};
use os_core::image;
use os_core::pages::PAGE;

#[doc(hidden)]
pub use os_core::abi::call as abi_call;

/// The same, for calls that write to no address.
macro_rules! ask {
    // SAFETY: these calls change nothing in our memory, or only what the caller lent them.
    ($what:ident $(, $with:expr)*) => {{
        let (given, mut with): (&[u64], _) = (&[$($with as u64),*], [0; 6]);
        with[..given.len()].copy_from_slice(given);
        unsafe { $crate::ask($crate::abi_call::$what, with) }
    }};
}

pub mod aml;
pub mod battery;
pub mod card;
pub mod clients;
pub mod disk;
pub mod files;
pub mod house;
pub mod input;
pub mod linux;
pub mod machine;
pub mod manager;
pub mod net;
pub mod picture;
pub mod sound;
pub mod store;
pub mod talk;
pub mod tree;
pub mod update;
pub mod virtio;

pub type Answer<T = u64> = Result<T, i64>;

/// Asks the kernel.
///
/// # Safety
/// The addresses in `with` have to be good for what the call does there.
pub unsafe fn ask(what: u64, with: [u64; 6]) -> Answer {
    let answer: i64;
    let [a, b, c, d, e, f] = with;
    // SAFETY: the kernel changes only these registers.
    unsafe {
        asm!("syscall", inlateout("rax") what => answer, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f,
            lateout("rcx") _, lateout("r11") _, options(nostack))
    }
    if answer < 0 { Err(answer) } else { Ok(answer as u64) }
}

/// A thing that we may use. When it goes away, we may not any more.
#[derive(Debug)]
pub struct Handle(pub u32);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = ask!(CLOSE, self.0);
    }
}

impl Handle {
    pub fn copy(&self, rights: u32) -> Answer<Handle> {
        ask!(COPY, self.0, rights).map(|h| Handle(h as u32))
    }

    /// Gives up the number without giving up the thing.
    pub fn into_number(self) -> u32 {
        let n = self.0;
        core::mem::forget(self);
        n
    }
}

pub struct Message {
    pub bytes: Vec<u8>,
    pub handles: Vec<Handle>,
}

/// Two sides. What goes in at one comes out at the other.
pub fn channel() -> Answer<[Handle; 2]> {
    let mut both = [0u32; 2];
    ask!(CHANNEL, both.as_mut_ptr())?;
    Ok(both.map(Handle))
}

pub fn send(to: &Handle, bytes: &[u8], handles: Vec<Handle>) -> Answer<()> {
    let numbers: Vec<u32> = handles.iter().map(|h| h.0).collect();
    let answer = ask!(SEND, to.0, bytes.as_ptr(), bytes.len(), numbers.as_ptr(), numbers.len());
    if answer.is_ok() {
        // They belong to the message now.
        handles.into_iter().for_each(|h| _ = h.into_number());
    }
    answer.map(|_| ())
}

/// The next message, if there is one.
pub fn look(from: &Handle) -> Answer<Message> {
    let mut bytes = vec![0; 256];
    let mut handles = [0u32; GIFTS];
    let mut sizes = [0u64; 2];
    loop {
        match ask!(RECEIVE, from.0, bytes.as_mut_ptr(), bytes.len(), handles.as_mut_ptr(), GIFTS, sizes.as_mut_ptr()) {
            Err(error::SMALL) if bytes.len() < MESSAGE => bytes.resize(sizes[0] as usize, 0),
            Err(e) => return Err(e),
            Ok(_) => break,
        }
    }
    bytes.truncate(sizes[0] as usize);
    Ok(Message { bytes, handles: handles[..sizes[1] as usize].iter().map(|n| Handle(*n)).collect() })
}

/// Numbers as bytes, for a message.
pub fn pack(numbers: &[u64]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// The first `N` numbers of a message, and the bytes behind them.
pub fn unpack<const N: usize>(bytes: &[u8]) -> Option<([u64; N], &[u8])> {
    let (head, rest) = bytes.split_at_checked(8 * N)?;
    let mut all = [0; N];
    for (n, b) in all.iter_mut().zip(head.as_chunks::<8>().0) {
        *n = u64::from_le_bytes(*b);
    }
    Some((all, rest))
}

/// Waits for the next message.
pub fn receive(from: &Handle) -> Answer<Message> {
    loop {
        match look(from) {
            Err(error::EMPTY) => wait(&mut [Wait { handle: from.0, want: news::MESSAGE, got: 0 }], abi::NEVER)?,
            other => return other,
        };
    }
}

/// Sleeps until one of these is true, or until this time.
pub fn wait(all: &mut [Wait], until: u64) -> Answer {
    ask!(WAIT, all.as_mut_ptr(), all.len(), until)
}

pub fn now() -> u64 {
    ask!(NOW).unwrap_or(0)
}

pub fn sleep(nanos: u64) {
    let _ = wait(&mut [], now().saturating_add(nanos));
}

pub fn end(code: u64) -> ! {
    let _ = ask!(END, code);
    unreachable!()
}

pub fn memory(size: usize) -> Answer<Handle> {
    ask!(MEMORY, size).map(|h| Handle(h as u32))
}

pub fn size(memory: &Handle) -> Answer<usize> {
    ask!(SIZE, memory.0).map(|n| n as usize)
}

/// Puts memory at an address of ours, which the kernel chooses.
pub fn map(memory: &Handle, size: usize, rights: u32) -> Answer<*mut u8> {
    ask!(MAP, 0, memory.0, 0, 0, size, rights).map(|at| at as *mut u8)
}

/// # Safety
/// Nobody may use this memory any more.
pub unsafe fn unmap(at: *mut u8, size: usize) -> Answer<()> {
    ask!(UNMAP, 0, at, size).map(|_| ())
}

/// Where a new program lies, in its own addresses.
pub const PROGRAM: u64 = 0x1_0000_0000;
const STACK: usize = 256 << 10;

/// Starts another program from its file. It gets this one handle, and nothing else.
pub fn start(name: &str, file: &[u8], limit: usize, gift: Handle) -> Answer<Handle> {
    let size = image::size(file).ok_or(error::VALUE)?;
    let p = Handle(ask!(PROGRAM, name.as_ptr(), name.len(), limit)? as u32);
    let code = memory(size.all)?;
    let here = map(&code, size.all, right::READ | right::WRITE)?;
    // SAFETY: the memory is new, all zero and only ours.
    let whole = unsafe { core::slice::from_raw_parts_mut(here, size.all) };
    let done = image::spread(file, whole, PROGRAM).ok_or(error::VALUE).and_then(|()| {
        for part in image::parts(whole).ok_or(error::VALUE)?.filter(|p| p.size > 0) {
            let rights = right::READ | if part.write { right::WRITE } else { 0 } | if part.run { right::RUN } else { 0 };
            ask!(MAP, p.0, code.0, part.at, PROGRAM + part.at as u64, part.size, rights)?;
        }
        Ok(())
    });
    // SAFETY: `whole` is not used after this.
    unsafe { unmap(here, size.all)? };
    done?;
    let top = PROGRAM - PAGE as u64;
    let stack = memory(STACK)?;
    ask!(MAP, p.0, stack.0, 0, top - STACK as u64, STACK, right::READ | right::WRITE)?;
    ask!(START, p.0, PROGRAM + size.first as u64, top, gift.0)?;
    gift.into_number();
    Ok(p)
}

/// So many billionths of a second this program had the processor.
pub fn ran(p: &Handle) -> Answer {
    ask!(RAN, p.0)
}

/// So many processors run programs now.
pub fn processors() -> u64 {
    ask!(PROCESSORS).unwrap_or(1)
}

/// Ends a program at once.
pub fn stop(p: &Handle) -> Answer {
    ask!(STOP, p.0)
}

/// From now on the program does not run, or it goes on.
pub fn hold(p: &Handle, yes: bool) -> Answer {
    ask!(HOLD, p.0, yes)
}

/// Waits until the program is over.
pub fn ended(p: &Handle) -> Answer<Ended> {
    wait(&mut [Wait { handle: p.0, want: news::ENDED, got: 0 }], abi::NEVER)?;
    let mut how = Ended::default();
    ask!(ENDED, p.0, &raw mut how)?;
    Ok(how)
}

/// Fills this with bytes that nobody can guess.
pub fn random(to: &mut [u8]) -> Answer<()> {
    let there = core::arch::x86_64::__cpuid(1).ecx >> 30 & 1 == 1;
    for part in to.chunks_mut(8) {
        let (mut n, mut good) = (0u64, 0u8);
        for _ in 0..100 {
            if there && good == 0 {
                // SAFETY: the processor has this command.
                unsafe { asm!("rdrand {n}", "setc {good}", n = out(reg) n, good = out(reg_byte) good, options(nomem, nostack)) };
            }
        }
        if good == 0 {
            return Err(error::VALUE); // better nothing than something that somebody can guess
        }
        part.copy_from_slice(&n.to_le_bytes()[..part.len()]);
    }
    Ok(())
}

/// Only one thread at a time gets what is inside. The others sleep.
pub struct Lock<T>(AtomicU32, UnsafeCell<T>);
// SAFETY: see above.
unsafe impl<T: Send> Sync for Lock<T> {}

impl<T: Default> Default for Lock<T> {
    fn default() -> Lock<T> {
        Lock::new(T::default())
    }
}

impl<T> Lock<T> {
    pub const fn new(inside: T) -> Lock<T> {
        Lock(AtomicU32::new(0), UnsafeCell::new(inside))
    }

    pub fn with<A>(&self, what: impl FnOnce(&mut T) -> A) -> A {
        // 0: free, 1: taken, 2: taken, and somebody sleeps.
        if self.0.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.0.swap(2, Ordering::Acquire) != 0 {
                let _ = ask!(SLEEP_ON, self.0.as_ptr(), 2, abi::NEVER);
            }
        }
        // SAFETY: we have the lock.
        let answer = what(unsafe { &mut *self.1.get() });
        if self.0.swap(0, Ordering::Release) == 2 {
            let _ = ask!(WAKE, self.0.as_ptr(), 1);
        }
        answer
    }
}

/// The serial line, for `say!`.
static LOG: AtomicU32 = AtomicU32::new(0);

pub fn log_to(log: Handle) {
    LOG.store(log.into_number(), Ordering::Relaxed);
}

pub fn log() -> u32 {
    LOG.load(Ordering::Relaxed)
}

/// For another program that may also write there.
pub fn log_copy() -> Answer<Handle> {
    ask!(COPY, log(), right::ALL).map(|h| Handle(h as u32))
}

pub struct Log;

impl Write for Log {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        ask!(SAY, log(), text.as_ptr(), text.len()).map(|_| ()).map_err(|_| fmt::Error)
    }
}

#[macro_export]
macro_rules! say {
    ($($what:tt)*) => {{
        use core::fmt::Write;
        let _ = $crate::Log.write_str(&$crate::format!($($what)*));
    }};
}
#[doc(hidden)]
pub use alloc::format;

/// The program begins with this function. It gets the one handle that the starter gave.
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[cfg(target_os = "uefi")]
        #[unsafe(no_mangle)]
        extern "efiapi" fn efi_main(gift: u64) -> ! {
            $main($crate::Handle(gift as u32));
            $crate::end(0)
        }
        #[cfg(not(target_os = "uefi"))]
        fn main() {
            let _ = $main;
            println!("This runs only on our own kernel. See scripts\\appliance.ps1.");
        }
    };
}

#[cfg(target_os = "uefi")]
mod own {
    use super::*;
    use core::alloc::{GlobalAlloc, Layout};
    use os_core::heap::Heap;

    /// For all small and large pieces. A page takes memory only after its first use.
    const AT: usize = 0x20_0000_0000;
    const SIZE: usize = 64 << 30;

    struct Pieces(Lock<Heap>);

    // SAFETY: the kernel puts memory at all these addresses.
    unsafe impl GlobalAlloc for Pieces {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            self.0.with(|heap| {
                let more = |at: usize, _| {
                    at > AT || {
                        let Ok(m) = ask!(MEMORY, SIZE) else { return false };
                        let there = ask!(MAP, 0, m, 0, AT, SIZE, right::READ | right::WRITE).is_ok();
                        let _ = ask!(CLOSE, m);
                        there
                    }
                };
                // SAFETY: see above.
                unsafe { heap.take(layout, more) }
            })
        }

        unsafe fn dealloc(&self, piece: *mut u8, layout: Layout) {
            // SAFETY: it comes from `alloc`.
            self.0.with(|heap| unsafe { heap.give(piece, layout) })
        }
    }

    #[global_allocator]
    static PIECES: Pieces = Pieces(Lock::new(Heap::new(AT, AT + SIZE)));

    #[panic_handler]
    fn panicked(info: &core::panic::PanicInfo) -> ! {
        say!("{info}");
        end(101)
    }
}
