//! What our kernel tries for the tests in `os-shell/tests/kernel`. QEMU says which try. This is never
//! in a real image.
use crate::cpu;
use crate::kernel::{nanos, now, run as kernel_run, say, slow_clock, wake_at};
use crate::memory;
use crate::start::ALL;
use core::hint::black_box;
use core::sync::atomic::{AtomicU32, Ordering};
use os_core::pages::{PAGE, Pages};

static DATA: [u8; 1] = [0xC3]; // "go back"
static mut OTHER: [u8; 1] = [0xC3];

/// The text that somebody gave QEMU for us (its "fw_cfg"): `-fw_cfg name=opt/try,string=...`.
fn wanted(to: &mut [u8]) -> &str {
    // SAFETY: only QEMU has something at these ports, and it only gives us bytes.
    let (choose, next) = (|n: u16| unsafe { cpu::out16(0x510, n) }, || unsafe { cpu::in8(0x511) });
    choose(0x19); // the list of all texts
    let count = u32::from_be_bytes([0; 4].map(|_| next()));
    for _ in 0..count.min(1000) {
        let one = [0; 64].map(|_| next());
        if one[8..].starts_with(b"opt/try\0") {
            let size = (one[3] as usize).min(to.len());
            choose(u16::from_be_bytes([one[4], one[5]]));
            to[..size].fill_with(next);
            return str::from_utf8(&to[..size]).unwrap_or_default();
        }
    }
    ""
}

/// The last processor stays asleep.
pub fn one_never_comes() -> bool {
    wanted(&mut [0; 50]) == "one never comes"
}

/// So far away is the clock of this processor.
pub fn wrong_clock(n: u32) -> u64 {
    if WRONG.load(Ordering::SeqCst) == n { 1 << 30 } else { 0 }
}

/// The processor with a wrong clock. Only one processor at a time may ask QEMU, so the first one does.
static WRONG: AtomicU32 = AtomicU32::new(0);

pub fn run() {
    let mut text = [0; 50];
    let what = wanted(&mut text);
    if what == "a wrong clock" {
        WRONG.store(2, Ordering::SeqCst);
    }
    if what.is_empty() {
        return; // the programs try something
    }
    say!("try: {what}");
    let code = kernel_run as *const () as usize;
    // SAFETY: none of this is safe. That is what we want to see.
    unsafe {
        match what {
            "pages" => memory::all_pages(all_pages),
            "clock" => clock(),
            "write to code" => (code as *mut u8).write_volatile(0xC3),
            "write to code elsewhere" => ((ALL + memory::place(code as u64).unwrap_or(0)) as *mut u8).write_volatile(0xC3),
            "write to a constant" => (&raw const DATA).cast_mut().cast::<u8>().write_volatile(1),
            "run data" => core::mem::transmute::<usize, extern "C" fn()>(&raw const OTHER as usize)(),
            "run memory" => core::mem::transmute::<u64, extern "C" fn()>(ALL + memory::page().unwrap_or(0))(),
            "read nothing" => _ = black_box((black_box(8) as *const u8).read_volatile()),
            "endless stack" => _ = black_box(deeper(1)),
            "panic" => panic!("somebody wanted it"),
            _ => return,
        }
    }
    say!("done: {what}");
}

#[allow(unconditional_recursion)]
fn deeper(n: u64) -> u64 {
    black_box([n; 64]).iter().sum::<u64>() + deeper(black_box(n + 1))
}

/// Takes every free page, writes all over it, and finds each one again.
fn all_pages(pages: &mut Pages) {
    let all = pages.free();
    for round in 1..=2 {
        let (mut last, mut count) = (0, 0);
        while let Some(page) = pages.take() {
            let at = (ALL + (page * PAGE) as u64) as *mut usize;
            // SAFETY: the page is free. If it is not, we want to see that.
            unsafe {
                at.write_bytes(0xA5, PAGE / 8);
                at.write(last);
                at.add(1).write(page);
            }
            (last, count) = (page, count + 1);
        }
        assert_eq!(count, all, "so many pages were free");
        let mut found = 0;
        while last != 0 {
            // SAFETY: we wrote this.
            let (before, page) = unsafe { ((ALL + (last * PAGE) as u64) as *const [usize; 2]).read().into() };
            assert_eq!(page, last, "somebody else has this page, too");
            pages.give(last);
            (last, found) = (before, found + 1);
        }
        assert_eq!(found, all, "each page was there once");
        say!("round {round}: {found} pages, each one once");
    }
}

fn clock() {
    let (from, mut woke, mut slow, mut last) = (now(), 0, 0.0, 0);
    slow_clock(&mut last);
    while now() < from + 2000 {
        wake_at(nanos() + 100_000_000);
        cpu::sleep();
        woke += 1;
        slow += slow_clock(&mut last);
    }
    let fast = now() - from;
    say!("clock: {fast} ms, the firmware's clock: {} ms, woke up {woke} times", slow as u64);
}
