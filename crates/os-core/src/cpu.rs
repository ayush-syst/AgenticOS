//! Everything that only the processor itself understands.
use crate::kernel;
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;

/// Something that only one part of the kernel uses. Only one processor runs.
pub struct Alone<T>(pub T);
// SAFETY: see above.
unsafe impl<T> Sync for Alone<T> {}

pub unsafe fn out8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags)) }
}

pub unsafe fn out16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags)) }
}

pub unsafe fn in8(port: u16) -> u8 {
    let value;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags)) }
    value
}

pub unsafe fn in16(port: u16) -> u16 {
    let value;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags)) }
    value
}

pub unsafe fn in32(port: u16) -> u32 {
    let value;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags)) }
    value
}

const EFER: u32 = 0xC000_0080;
const PAT: u32 = 0x277;
const APIC_BASE: u32 = 0x1B;

unsafe fn setting(number: u32) -> u64 {
    let (low, high): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") number, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags)) }
    u64::from(high) << 32 | u64::from(low)
}

unsafe fn set(number: u32, value: u64) {
    unsafe { asm!("wrmsr", in("ecx") number, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nostack, preserves_flags)) }
}

/// The processor's own counter. It goes on with the same speed all the time.
pub fn count() -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: it only reads.
    unsafe { asm!("lfence", "rdtsc", out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags)) }
    u64::from(high) << 32 | u64::from(low)
}

/// The firmware uses tables with five steps. Ours have four.
pub fn five_steps() -> bool {
    let all: u64;
    // SAFETY: it only reads.
    unsafe { asm!("mov {}, cr4", out(reg) all, options(nomem, nostack, preserves_flags)) }
    all >> 12 & 1 == 1
}

/// No device interrupts us from now on, and our tables may forbid to run something.
pub fn quiet() {
    // SAFETY: nobody waits for an interrupt any more. 0x21 and 0xA1 belong to the old interrupt chips.
    unsafe {
        asm!("cli", options(nomem, nostack));
        out8(0x21, 0xFF);
        out8(0xA1, 0xFF);
        set(EFER, setting(EFER) | 1 << 11);
    }
}

pub fn stop() -> ! {
    loop {
        // SAFETY: nothing runs any more.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) }
    }
}

/// Sleeps until something happens.
pub fn sleep() {
    // SAFETY: `start` has set what happens at an interrupt. "sti" works only after the next command,
    // so nothing can happen between the two.
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) }
}

/// The tables have changed: the processor forgets what it knew about them.
pub fn use_tables(root: u64) {
    // SAFETY: the kernel is in all tables of ours.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) }
}

/// The address that a program or we wanted at the last page fault.
pub fn wanted() -> u64 {
    let at;
    // SAFETY: it only reads.
    unsafe { asm!("mov {}, cr2", out(reg) at, options(nomem, nostack, preserves_flags)) }
    at
}

/// What the processor was doing when something happened.
#[repr(C)]
pub struct Moment {
    pub registers: [u64; 15],
    pub number: u64,
    pub error: u64,
    pub at: u64,
    pub part: u64,
    pub flags: u64,
    pub stack: u64,
    pub stack_part: u64,
}

// One way in for each of the 256 numbers, each 16 bytes long. "call" leaves its own address on the
// stack, and this says which one it was. The processor itself adds an error only for some.
global_asm!(
    ".balign 16",
    "ways_in:",
    ".set way, 0",
    ".rept 256",
    ".balign 16",
    ".if (way == 8) || (way >= 10 && way <= 14) || (way == 17) || (way == 21) || (way == 29) || (way == 30)",
    ".else",
    "push 0",
    ".endif",
    "call way_in",
    ".set way, way + 1",
    ".endr",
    ".balign 16",
    "way_in:",
    "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
    "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
    "mov rax, [rsp + 120]",
    "lea rcx, [rip + ways_in]",
    "sub rax, rcx",
    "shr rax, 4",
    "mov [rsp + 120], rax",
    "mov rdi, rsp",
    "cld",
    "call {happened}",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop r11", "pop r10", "pop r9", "pop r8",
    "pop rbp", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rbx", "pop rax",
    "add rsp, 16",
    "iretq",
    happened = sym happened,
);

unsafe extern "C" {
    static ways_in: u8;
}

/// The timer's number, and the one for an interrupt that went away again.
const TIMER: u8 = 32;
const NOTHING: u8 = 255;

extern "sysv64" fn happened(m: &mut Moment) {
    match m.number {
        ..32 => kernel::fault(m),
        n if n == TIMER.into() => apic(0xB0, 0),
        _ => {}
    }
}

const CODE: u16 = 8;
const DATA: u16 = 16;
const TASK: u16 = 24;

#[repr(C, packed)]
struct Task {
    _0: u32,
    stacks: [u64; 3],
    _1: u64,
    /// The first one is for faults. So a stack that is too long can still be reported.
    others: [u64; 7],
    _2: u64,
    _3: u16,
    /// No program may use ports: the list of ports is behind the end.
    ports: u16,
}

#[repr(align(16))]
struct Stack(#[allow(dead_code)] UnsafeCell<[u8; 32 << 10]>);

static FAULTS: Alone<Stack> = Alone(Stack(UnsafeCell::new([0; 32 << 10])));
static WAYS: Alone<UnsafeCell<[[u64; 2]; 256]>> = Alone(UnsafeCell::new([[0; 2]; 256]));
static PARTS: Alone<UnsafeCell<[u64; 5]>> = Alone(UnsafeCell::new([0, 0x00AF_9B00_0000_FFFF, 0x00CF_9300_0000_FFFF, 0, 0]));
static THE_TASK: Alone<UnsafeCell<Task>> =
    Alone(UnsafeCell::new(Task { _0: 0, stacks: [0; 3], _1: 0, others: [0; 7], _2: 0, _3: 0, ports: size_of::<Task>() as u16 }));

#[repr(C, packed)]
struct List(u16, u64);

/// From now on, we decide what happens at a fault or an interrupt.
pub fn start() {
    // SAFETY: this runs once, at the start, and nobody else uses these lists.
    unsafe {
        let (ways, parts, task) = (&mut *WAYS.0.get(), &mut *PARTS.0.get(), &mut *THE_TASK.0.get());
        for (n, way) in ways.iter_mut().enumerate() {
            let at = &raw const ways_in as u64 + 16 * n as u64;
            let stack = u64::from(n < 32);
            *way = [at & 0xFFFF | u64::from(CODE) << 16 | stack << 32 | 0x8E << 40 | (at >> 16 & 0xFFFF) << 48, at >> 32];
        }
        task.others[0] = FAULTS.0.0.get() as u64 + size_of::<Stack>() as u64;
        let at = THE_TASK.0.get() as u64;
        parts[3] = (size_of::<Task>() as u64 - 1) | (at & 0xFF_FFFF) << 16 | 0x89 << 40 | (at >> 24 & 0xFF) << 56;
        parts[4] = at >> 32;
        let (parts, ways) = (List(size_of::<[u64; 5]>() as u16 - 1, PARTS.0.get() as u64), List(size_of::<[[u64; 2]; 256]>() as u16 - 1, WAYS.0.get() as u64));
        asm!(
            "lgdt [{parts}]", "lidt [{ways}]",
            "push {code}", "lea {t}, [rip + 2f]", "push {t}", "retfq", "2:",
            "mov ds, {data:x}", "mov es, {data:x}", "mov ss, {data:x}", "mov fs, {zero:x}", "mov gs, {zero:x}", "ltr {task:x}",
            parts = in(reg) &raw const parts, ways = in(reg) &raw const ways, code = const CODE, t = out(reg) _,
            data = in(reg) DATA, zero = in(reg) 0, task = in(reg) TASK,
        );
        // We too have to obey the tables when we write.
        asm!("mov {t}, cr0", "or {t}, 0x10000", "mov cr0, {t}", t = out(reg) _, options(nostack));
        // The second kind of page collects its writes. See `maps::COLLECT`.
        set(PAT, 0x0007_0406_0007_0106);
    }
}

/// Where the processor's own timer is ("APIC"), as a place in the memory. `None`: it needs none.
pub fn timer_at() -> Option<u64> {
    // SAFETY: it only reads.
    let base = unsafe { setting(APIC_BASE) };
    (base >> 10 & 1 == 0).then_some(base & 0x000F_FFFF_FFFF_F000)
}

fn apic(what: u32, value: u32) {
    // SAFETY: the kernel has mapped it before the first use, and these numbers only change the timer.
    unsafe {
        match timer_at() {
            Some(_) => ((kernel::DEVICES + u64::from(what)) as *mut u32).write_volatile(value),
            None => set(0x800 + (what >> 4), value.into()),
        }
    }
}

fn apic_count() -> u32 {
    // SAFETY: the same.
    unsafe {
        match timer_at() {
            Some(_) => ((kernel::DEVICES + 0x390) as *const u32).read_volatile(),
            None => setting(0x839) as u32,
        }
    }
}

/// Measures the timer: how far it counts while `meanwhile` runs.
pub fn measure(meanwhile: impl FnOnce()) -> u32 {
    apic(0xF0, 0x100 | u32::from(NOTHING));
    apic(0x3E0, 3); // it counts every 16th step
    apic(0x320, 1 << 16 | u32::from(TIMER)); // and says nothing yet
    apic(0x380, u32::MAX);
    meanwhile();
    u32::MAX - apic_count()
}

/// The timer wakes us each time after it counted so far.
pub fn wake_every(steps: u32) {
    apic(0x320, 1 << 17 | u32::from(TIMER));
    apic(0x380, steps.max(1));
}
