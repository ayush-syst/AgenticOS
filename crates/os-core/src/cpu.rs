//! Everything that only the processor itself understands.
use crate::start::{ROOM, STACK, STACK_PAGES};
use crate::{kernel, system};
use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use os_core::pages::PAGE;

/// Something that only one processor uses at a time: the one with the kernel's lock (see `system`), or, at
/// the start, the only one that runs.
pub struct Alone<T>(pub T);
// SAFETY: see above.
unsafe impl<T> Sync for Alone<T> {}

pub unsafe fn out8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags)) }
}

pub unsafe fn out16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags)) }
}

pub unsafe fn out32(port: u16, value: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags)) }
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
#[derive(Clone, Copy, Default)]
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
    ".globl ways_in",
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

// The way in for a call of a program. It makes the same list as above, with the number 256.
global_asm!(
    ".balign 16",
    ".globl call_in",
    "call_in:",
    // "gs" is ours only here, and nothing can interrupt us: it shows what this processor has for itself.
    "swapgs",
    "mov gs:[8], rsp",
    "mov rsp, gs:[0]",
    "push {data}", "push gs:[8]",
    "swapgs",
    "push r11", "push {code}", "push rcx", "push 0", "push 256",
    "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
    "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
    "mov rdi, rsp",
    "cld",
    "call {happened}",
    "ud2",
    // The way out to a program. "rdi" is the list.
    ".globl way_out",
    "way_out:",
    "mov rsp, rdi",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop r11", "pop r10", "pop r9", "pop r8",
    "pop rbp", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rbx", "pop rax",
    "add rsp, 16",
    "iretq",
    data = const USER_DATA, code = const USER_CODE, happened = sym happened,
);

unsafe extern "C" {
    static ways_in: u8;
    static call_in: u8;
    fn way_out();
}

/// The timer's number, the one for a word from another processor, and the one for an interrupt that went
/// away again.
const TIMER: u8 = 32;
pub const WORD: u8 = 33;
const NOTHING: u8 = 255;

/// The number for a call of a program.
pub const CALL: u64 = 256;
/// All processors have to stop for ever.
static OVER: AtomicBool = AtomicBool::new(false);

extern "sysv64" fn happened(m: &Moment) {
    if m.number == 2 && OVER.load(Ordering::Relaxed) {
        stop();
    }
    let device = (m.number as usize).wrapping_sub(DEVICES);
    if let Some(bits) = HAPPENED.get(device / 64) {
        bits.fetch_or(1 << (device % 64), Ordering::Relaxed);
    }
    if m.number == TIMER.into() || m.number == WORD.into() || device < MOST_DEVICES {
        apic(0xB0, 0);
    }
    // The processor itself is broken, or somebody reports broken memory.
    if m.number < 32 && (m.part & 3 == 0 || m.number == 2 || m.number == 8 || m.number == 18) {
        kernel::fault(m);
    }
    if m.part & 3 != 0 {
        system::from_program(m);
    }
}

/// Goes on with a program.
pub fn go(m: &Moment) -> ! {
    // SAFETY: the list came from a program, or `system` made it for a new one.
    unsafe { asm!("jmp {}", sym way_out, in("rdi") m, options(noreturn)) }
}

/// The registers for decimal numbers. We never use them, so they stay until another thread runs.
#[repr(C, align(64))]
pub struct Fpu([u8; 1024]);

impl Fpu {
    pub fn new() -> Fpu {
        let mut f = Fpu([0; 1024]);
        f.0[..2].copy_from_slice(&0x37Fu16.to_le_bytes());
        f.0[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
        f
    }

    pub fn save(&mut self) {
        // SAFETY: the place is large enough for the parts that `start` turned on.
        unsafe {
            if LONG.load(Ordering::Relaxed) {
                asm!("xsave64 [{}]", in(reg) self, in("eax") 7, in("edx") 0, options(nostack));
            } else {
                asm!("fxsave64 [{}]", in(reg) self, options(nostack));
            }
        }
    }

    pub fn load(&self) {
        // SAFETY: only `new` and `save` write there.
        unsafe {
            if LONG.load(Ordering::Relaxed) {
                asm!("xrstor64 [{}]", in(reg) self, in("eax") 7, in("edx") 0, options(nostack));
            } else {
                asm!("fxrstor64 [{}]", in(reg) self, options(nostack));
            }
        }
    }
}

/// The processor has the long registers (AVX).
static LONG: AtomicBool = AtomicBool::new(false);

/// Where the running thread has its own data.
pub fn own_data(at: u64) {
    // SAFETY: only programs use this register.
    unsafe { set(0xC000_0100, at) }
}

const CODE: u16 = 8;
const DATA: u16 = 16;
/// Each processor has its own task, and each one takes two places.
const TASK: u16 = 56;
const PARTS_OF_ALL: usize = 7 + 2 * MOST;
// For programs. The 3 says how little they may do.
pub const USER_DATA: u16 = 40 | 3;
pub const USER_CODE: u16 = 48 | 3;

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
static PARTS: Alone<UnsafeCell<[u64; PARTS_OF_ALL]>> = Alone(UnsafeCell::new([0; PARTS_OF_ALL]));

/// What each processor has for itself. `call_in` uses the first two.
#[repr(C)]
struct Own {
    stack: u64,
    /// The stack of the program that calls. Only for one moment.
    theirs: u64,
    task: Task,
}

static OWN: Alone<UnsafeCell<[Own; MOST]>> = Alone(UnsafeCell::new(
    [const { Own { stack: 0, theirs: 0, task: Task { _0: 0, stacks: [0; 3], _1: 0, others: [0; 7], _2: 0, _3: 0, ports: size_of::<Task>() as u16 } } }; MOST],
));

/// We never use more processors than this. QEMU can't have more than 64, so the image for the tests has a
/// lower number.
pub const MOST: usize = if cfg!(feature = "tries") { 8 } else { 64 };
/// The numbers under which the others hear us. `NOBODY`: this one is not here.
static IDS: [AtomicU32; MOST] = [const { AtomicU32::new(NOBODY) }; MOST];
const NOBODY: u32 = u32::MAX;

/// Which processor runs this: 0 is the first one.
pub fn number() -> usize {
    let task: u16;
    // SAFETY: it only reads. `start` has chosen the task. Before that, it is 0.
    unsafe { asm!("str {:x}", out(reg) task, options(nomem, nostack, preserves_flags)) }
    usize::from(task.saturating_sub(TASK)) / 16
}

#[repr(C, packed)]
struct List(u16, u64);

/// From now on, we decide what happens at a fault or an interrupt on this processor. The first one comes
/// alone, and before all others.
pub fn start(number: usize) {
    // SAFETY: each processor runs this once. The first one fills the common lists, and each one its own
    // places.
    unsafe {
        let parts = PARTS.0.get().cast::<u64>();
        if number == 0 {
            for n in 0..256 {
                let at = &raw const ways_in as u64 + 16 * n as u64;
                let stack = u64::from(n < 32);
                (*WAYS.0.get())[n] = [at & 0xFFFF | u64::from(CODE) << 16 | stack << 32 | 0x8E << 40 | (at >> 16 & 0xFFFF) << 48, at >> 32];
            }
            for (n, part) in [(1, 0x00AF_9B00_0000_FFFF), (2, 0x00CF_9300_0000_FFFF), (5, 0x00CF_F300_0000_FFFF), (6, 0x00AF_FB00_0000_FFFF)] {
                parts.add(n).write(part);
            }
        }
        let own = &mut *OWN.0.get().cast::<Own>().add(number);
        own.stack = STACK - number as u64 * ROOM;
        own.task.stacks[0] = own.stack;
        // `memory::stacks` has made the ones of the others.
        let faults = if number == 0 { FAULTS.0.0.get() as u64 + size_of::<Stack>() as u64 } else { own.stack - (STACK_PAGES + 1) * PAGE as u64 };
        own.task.others[0] = faults;
        let at = &raw const own.task as u64;
        let place = usize::from(TASK) / 8 + 2 * number;
        parts.add(place).write((size_of::<Task>() as u64 - 1) | (at & 0xFF_FFFF) << 16 | 0x89 << 40 | (at >> 24 & 0xFF) << 56);
        parts.add(place + 1).write(at >> 32);
        let (parts, ways) = (List(size_of::<[u64; PARTS_OF_ALL]>() as u16 - 1, parts as u64), List(size_of::<[[u64; 2]; 256]>() as u16 - 1, WAYS.0.get() as u64));
        asm!(
            "lgdt [{parts}]", "lidt [{ways}]",
            "push {code}", "lea {t}, [rip + 2f]", "push {t}", "retfq", "2:",
            "mov ds, {data:x}", "mov es, {data:x}", "mov ss, {data:x}", "mov fs, {zero:x}", "mov gs, {zero:x}", "ltr {task:x}",
            parts = in(reg) &raw const parts, ways = in(reg) &raw const ways, code = const CODE, t = out(reg) _,
            data = in(reg) DATA, zero = in(reg) 0, task = in(reg) TASK + 16 * number as u16,
        );
        // For `call_in`: what "gs" shows after "swapgs".
        set(0xC000_0102, &raw const *own as u64);
        // We too have to obey the tables when we write.
        asm!("mov {t}, cr0", "or {t}, 0x10000", "mov cr0, {t}", t = out(reg) _, options(nostack));
        // The second kind of page collects its writes. See `maps::COLLECT`.
        set(PAT, 0x0007_0406_0007_0106);
        // The way in for calls. All flags of the program are off then, also the one for interrupts.
        set(EFER, setting(EFER) | 1);
        set(0xC000_0081, u64::from(CODE) << 32);
        set(0xC000_0082, &raw const call_in as u64);
        set(0xC000_0084, 0x25_7FD5);
        // What the processor can do, and what we want: registers for decimal numbers, and that we can
        // never by mistake run or read what belongs to a program.
        let (one, seven) = (__cpuid(1), __cpuid_count(7, 0));
        let long = one.ecx >> 26 & 1 == 1;
        let mut cr4 = 1 << 5 | 1 << 9 | 1 << 10 | u64::from(long) << 18;
        for (there, bit) in [(seven.ebx >> 7, 20), (seven.ebx >> 20, 21), (seven.ecx >> 2, 11)] {
            cr4 |= u64::from(there & 1) << bit;
        }
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
        asm!("mov {t}, cr0", "and {t}, ~0xC", "or {t}, 0x22", "mov cr0, {t}", t = out(reg) _, options(nostack));
        if long {
            let can = __cpuid_count(13, 0).eax & 7;
            asm!("xsetbv", in("ecx") 0, in("eax") can, in("edx") 0, options(nostack));
        }
        LONG.store(long, Ordering::Relaxed);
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

/// The number that others use for this processor.
pub fn me() -> u32 {
    __cpuid(1).ebx >> 24
}

/// Perhaps programs can read all memory on this processor, whatever the tables say ("Meltdown"): it is from
/// Intel, and does not say that it is free of this.
pub fn leaks() -> bool {
    let intel = __cpuid(0).ebx == u32::from_le_bytes(*b"Genu");
    let tells = __cpuid(0).eax >= 7 && __cpuid_count(7, 0).edx >> 29 & 1 == 1;
    // SAFETY: it only reads, and the processor has said that this is there. Bit 0: it has no such mistake.
    intel && !(tells && unsafe { setting(0x10A) } & 1 == 1)
}

/// Whether the first processor uses the newer way to its timer.
static NEWER: AtomicBool = AtomicBool::new(false);

/// This processor can hear the timer and others, and others know its number.
pub fn ready() {
    if number() == 0 {
        NEWER.store(timer_at().is_none(), Ordering::Relaxed);
    } else if NEWER.load(Ordering::Relaxed) {
        // SAFETY: the first one does it like this, too.
        unsafe { set(APIC_BASE, setting(APIC_BASE) | 3 << 10) };
    }
    apic(0xF0, 0x100 | u32::from(NOTHING));
    apic(0x3E0, 3); // the timer counts every 16th step
    apic(0x320, 1 << 16 | u32::from(TIMER)); // and says nothing yet
    IDS[number()].store(me(), Ordering::SeqCst);
}

/// Says something to another processor: `what` as its maker wants it.
pub fn tell(id: u32, what: u32) {
    // SAFETY: the kernel has mapped the place before. The numbers only interrupt or start a processor.
    unsafe {
        match timer_at() {
            Some(_) => {
                while ((kernel::DEVICES + 0x300) as *const u32).read_volatile() >> 12 & 1 == 1 {
                    core::hint::spin_loop();
                }
                apic(0x310, id << 24);
                apic(0x300, what);
            }
            None => {
                asm!("mfence", options(nostack, preserves_flags));
                set(0x830, u64::from(id) << 32 | u64::from(what));
            }
        }
    }
}

/// Another processor comes into the kernel, or wakes up.
pub fn interrupt(number: usize) {
    tell(IDS[number].load(Ordering::Relaxed), 0x4000 | u32::from(WORD));
}

/// No other processor does anything any more, also if it does not listen.
pub fn stop_others() {
    OVER.store(true, Ordering::SeqCst);
    for (n, id) in IDS.iter().enumerate() {
        let id = id.load(Ordering::SeqCst);
        if id != NOBODY && n != number() {
            tell(id, 0x4400);
        }
    }
}

/// The interrupts of devices have the numbers from here on.
pub const DEVICES: usize = 48;
/// Which of them have happened, one bit each.
static HAPPENED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
pub const MOST_DEVICES: usize = 64 * HAPPENED.len();

/// The device interrupts since the last time.
pub fn devices(mut each: impl FnMut(usize)) {
    for (n, bits) in HAPPENED.iter().enumerate() {
        let mut bits = bits.swap(0, Ordering::Relaxed);
        while bits != 0 {
            each(64 * n + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
    }
}

/// Measures the timer: how far it counts while `meanwhile` runs.
pub fn measure(meanwhile: impl FnOnce()) -> u32 {
    apic(0x380, u32::MAX);
    meanwhile();
    u32::MAX - apic_count()
}

/// The timer interrupts once, after it counted so far.
pub fn wake_after(steps: u32) {
    apic(0x320, u32::from(TIMER));
    apic(0x380, steps.max(1));
}
