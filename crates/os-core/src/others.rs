//! The other processors. Each one begins like a computer from 1978, and only in the first megabyte. So
//! a few commands and three tables lie there, and lead it to our own addresses.
use crate::kernel::{self, nanos, say};
use crate::start::{ALL, KERNEL, ROOM, STACK};
use crate::{cpu, memory, system};
use core::arch::global_asm;
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{AtomicU32, Ordering};
use os_core::pages::PAGE;

/// The commands, and the tables with the first three steps.
pub const PAGES: usize = 4;

global_asm!(
    ".code16",
    ".balign 16",
    ".globl low_in", "low_in:",
    "cli",
    "mov ax, cs",
    "mov ds, ax",
    ".byte 0x66, 0x0F, 0x01, 0x16", ".word low_list - low_in", // lgdt [low_list]
    "mov eax, 0x20",
    "mov cr4, eax",
    ".byte 0x66, 0xA1", ".word low_root - low_in", // mov eax, [low_root]
    "mov cr3, eax",
    // 64 bits, and tables that may forbid to run something.
    "mov ecx, 0xC0000080",
    "rdmsr",
    "or eax, 0x901",
    "wrmsr",
    "mov eax, 0x10033",
    "mov cr0, eax",
    "mov eax, 0x80010033",
    "mov cr0, eax",
    ".byte 0x66, 0xFF, 0x2E", ".word low_far - low_in", // jmp far [low_far]
    ".code64",
    "low_long:",
    "mov rax, [rip + low_to]",
    "jmp rax",
    ".balign 8",
    "low_parts:", ".quad 0, 0x00AF9B000000FFFF",
    // What `start` fills in: where these things are.
    ".globl low_list", "low_list:", ".word 15", ".long low_parts - low_in",
    ".globl low_root", "low_root:", ".long 0",
    ".globl low_far", "low_far:", ".long low_long - low_in", ".word 8",
    ".globl low_to", "low_to:", ".quad 0",
    ".globl low_end", "low_end:",
    // From here on at our own address. Each one takes the next number, and with it a stack.
    ".balign 16",
    ".globl high_in", "high_in:",
    "mov edi, 1",
    "lock xadd [rip + {next}], edi",
    "cmp edi, [rip + {count}]",
    "jae 2f",
    "mov eax, edi",
    "imul rax, rax, {room}",
    "movabs rsp, {stack}",
    "sub rsp, rax",
    "xor ebp, ebp",
    "call {joins}",
    "2:", "cli", "hlt", "jmp 2b",
    next = sym NEXT, count = sym COUNT, room = const ROOM, stack = const STACK, joins = sym joins,
);

unsafe extern "C" {
    static low_in: u8;
    static low_list: u8;
    static low_root: u8;
    static low_far: u8;
    static low_to: u8;
    static low_end: u8;
    static high_in: u8;
}

/// The number for the next one that comes. The first processor has 0.
static NEXT: AtomicU32 = AtomicU32::new(1);
/// So many have a stack, with the first one.
static COUNT: AtomicU32 = AtomicU32::new(1);

/// Wakes the other processors. Each one joins us when it can. Nobody waits for them, so one that never
/// comes does no harm. `low`: free pages in the first megabyte.
pub fn start(low: Option<u64>) {
    let mut ids = [0; cpu::MOST];
    let mut count = 1;
    for id in kernel::processors().filter(|id| *id != cpu::me() && *id < 255) {
        if count < cpu::MOST && !ids[1..count].contains(&id) && memory::stacks(count) {
            ids[count] = id;
            count += 1;
        }
    }
    let Some(low) = low.filter(|_| count > 1) else { return };
    let to = (ALL + low) as *mut u8;
    let at = |what: *const u8| what as usize - &raw const low_in as usize;
    let page = PAGE as u64;
    // SAFETY: these pages are free, and only we use them.
    unsafe {
        to.write_bytes(0, PAGES * PAGE);
        copy_nonoverlapping(&raw const low_in, to, at(&raw const low_end));
        for place in [at(&raw const low_list) + 2, at(&raw const low_far)] {
            let old = to.add(place).cast::<u32>();
            old.write_unaligned(old.read_unaligned() + low as u32);
        }
        to.add(at(&raw const low_root)).cast::<u32>().write_unaligned((low + page) as u32);
        to.add(at(&raw const low_to)).cast::<u64>().write_unaligned(&raw const high_in as u64);
        // The first 2 MB are at their old addresses, and the upper half is ours as always.
        let table = |n: u64| (ALL + low + n * page) as *mut u64;
        copy_nonoverlapping(((ALL + memory::root()) as *const u64).add(256), table(1).add(256), 256);
        table(1).write((low + 2 * page) | 3);
        table(2).write((low + 3 * page) | 3);
        table(3).write(0x83);
    }
    debug_assert!(&raw const high_in as u64 >= KERNEL);
    COUNT.store(count as u32, Ordering::SeqCst);
    kernel::mark();
    let wait = |time: u64| {
        let until = nanos() + time;
        while nanos() < until {
            core::hint::spin_loop();
        }
    };
    // The way that the makers of the processors want: "begin anew", and then twice where.
    #[cfg(feature = "tries")]
    let ids = &ids[..count - usize::from(crate::tries::one_never_comes())];
    #[cfg(not(feature = "tries"))]
    let ids = &ids[..count];
    for (what, time) in [(0x4500, 10_000_000), (0x4600 | (low as u32 / PAGE as u32), 200_000), (0x4600 | (low as u32 / PAGE as u32), 0)] {
        ids[1..].iter().for_each(|id| cpu::tell(*id, what));
        wait(time);
    }
    say!("processors: {count}");
}

/// The first thing that another processor does at our addresses.
extern "sysv64" fn joins(n: u32) -> ! {
    cpu::use_tables(memory::root());
    cpu::start(n as usize);
    #[cfg(feature = "tries")]
    let more = crate::tries::wrong_clock(n);
    #[cfg(not(feature = "tries"))]
    let more = 0;
    let good = kernel::clock_is_right(more);
    cpu::ready();
    system::join(good)
}
