//! What our kernel does after it has the computer for itself.
use crate::cpu::{self, Alone, Moment, in8, in16, in32, out8, out16};
use crate::memory;
use crate::system;
use crate::start::{ALL, Found, KERNEL, MOST, Shown, Tables};
use core::cell::OnceCell;
use core::fmt::{self, Write};
use core::panic::PanicInfo;
use core::slice::{from_raw_parts, from_raw_parts_mut};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use os_core::acpi::{self, BUTTON, CLOCK, Lines, Power};
use os_core::draw::Screen;
use os_core::maps::{COLLECT, DEVICE, NO_RUN, WRITE, look, map};
use os_core::pages::{PAGE, Pages};
use uefi::Status;
use uefi::runtime::ResetType;

/// The memory of the screen, and the processor's own timer.
const SCREEN: u64 = 0xFFFF_FE00_0000_0000;
pub const DEVICES: u64 = 0xFFFF_FD00_0000_0000;

/// The chip that collects the old interrupt lines.
const LINES_AT: u64 = DEVICES + PAGE as u64;

const BACK: [u8; 3] = [14, 24, 38];
const LIGHT: [u8; 3] = [235, 242, 250];

static FOUND: Alone<OnceCell<Found>> = Alone(OnceCell::new());
static TIME: Alone<OnceCell<Time>> = Alone(OnceCell::new());
/// The firmware's lists that have code, and then empty ones. No computer has more.
static CODE: Alone<OnceCell<[&[u8]; 64]>> = Alone(OnceCell::new());
static LINES: Alone<OnceCell<Lines>> = Alone(OnceCell::new());
/// The firmware's list with the processors.
static PROCESSORS: Alone<OnceCell<&[u8]>> = Alone(OnceCell::new());

/// The serial line. Whoever starts us in a virtual machine can read along.
pub struct Serial;

const LINE: u16 = 0x3F8;

impl Serial {
    fn start() {
        // SAFETY: these ports belong to the serial line. 115200 signs in a second, no interrupts.
        for (port, value) in [(1, 0), (3, 0x80), (0, 1), (1, 0), (3, 3), (2, 7), (4, 3)] {
            unsafe { out8(LINE + port, value) }
        }
    }
}

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for b in text.bytes() {
            // SAFETY: the same. A computer without this line gives 0xFF, so we never wait for ever.
            unsafe {
                while in8(LINE + 5) & 0x20 == 0 {}
                out8(LINE, b);
            }
        }
        Ok(())
    }
}

macro_rules! say {
    ($($what:tt)*) => {{
        use core::fmt::Write;
        let _ = writeln!($crate::kernel::Serial, $($what)*);
    }};
}
pub(crate) use say;

/// A short text. What does not fit is left out.
struct Text([u8; 200], usize);

impl Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            let mut b = [0; 4];
            let c = c.encode_utf8(&mut b).as_bytes();
            self.0.get_mut(self.1..self.1 + c.len()).ok_or(fmt::Error)?.copy_from_slice(c);
            self.1 += c.len();
        }
        Ok(())
    }
}

fn write(screen: &mut Screen, at: (usize, usize), size: usize, what: fmt::Arguments) {
    let mut text = Text([0; 200], 0);
    let _ = text.write_fmt(what);
    screen.text(at, size, LIGHT, str::from_utf8(&text.0[..text.1]).unwrap_or_default());
}

/// The processor's counter, as a clock.
struct Time {
    start: u64,
    second: u64,
    /// The timer's steps in a second.
    steps: u64,
    power: Option<Power>,
}

/// The firmware's slow clock and the processor's counter at the same moment. Something may stop us
/// between the two, so the closest of some tries counts.
fn both(clock: u16) -> (u64, u64) {
    let one = |_| {
        let before = cpu::count();
        // SAFETY: it only reads a clock.
        let slow = unsafe { in32(clock) };
        (cpu::count() - before, (u64::from(slow), before))
    };
    (0..16).map(one).min().map(|(_, both)| both).unwrap_or_default()
}

impl Time {
    fn start(power: Option<Power>) -> Time {
        let start = cpu::count();
        // Without the firmware's clock we can only guess.
        let mut second = 2_000_000_000;
        let mut steps = 0;
        if let Some(p) = &power {
            let passed = |from: u64, to: u64| to.wrapping_sub(from) & u64::from(p.clock_end);
            let mut both_ends = (0, 0);
            steps = cpu::measure(|| {
                let (slow, fast) = both(p.clock);
                both_ends = loop {
                    let now = both(p.clock);
                    if passed(slow, now.0) >= u64::from(CLOCK / 20) {
                        break (passed(slow, now.0), now.1 - fast);
                    }
                };
            });
            second = both_ends.1 * u64::from(CLOCK) / both_ends.0;
            steps = (u64::from(steps) * u64::from(CLOCK) / both_ends.0) as u32;
        }
        Time { start, second: second.max(1), steps: if steps == 0 { 10_000_000 } else { steps.into() }, power }
    }
}

/// Thousandths of a second since the start.
pub fn now() -> u64 {
    nanos() / 1_000_000
}

/// Billionths of a second since the start. The counters of two processors can differ a little, but no time
/// is ever before one that somebody has seen.
pub fn nanos() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = TIME.0.get().map_or(0, |t| (u128::from(cpu::count().saturating_sub(t.start)) * 1_000_000_000 / u128::from(t.second)) as u64);
    LAST.fetch_max(now, Ordering::Relaxed).max(now)
}

/// Both clocks at one moment, for the processors that come later.
static BOTH: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Keeps this moment.
pub fn mark() {
    if let Some(p) = TIME.0.get().and_then(|t| t.power.as_ref()) {
        let (slow, fast) = both(p.clock);
        BOTH[0].store(slow, Ordering::Relaxed);
        BOTH[1].store(fast, Ordering::Release);
    }
}

/// Does this processor's counter say the same as the first one's? All have the slow clock in common.
/// `more`: for tests, so far away is it.
pub fn clock_is_right(more: u64) -> bool {
    let Some((t, p)) = TIME.0.get().and_then(|t| Some((t, t.power.as_ref()?))) else { return true };
    let fast = BOTH[1].load(Ordering::Acquire);
    let now = both(p.clock);
    let steps = |n: u64| (u128::from(n) * u128::from(t.second) / u128::from(CLOCK)) as i64;
    let slow = now.0.wrapping_sub(BOTH[0].load(Ordering::Relaxed)) & u64::from(p.clock_end);
    let differs = (now.1 + more).wrapping_sub(fast) as i64 - steps(slow);
    // The slow clock starts again after some seconds, so whole rounds of it don't count.
    let round = steps(u64::from(p.clock_end) + 1);
    let differs = differs.rem_euclid(round);
    differs.min(round - differs) < (t.second / 100) as i64
}

/// The timer interrupts us at this time, but at the latest after a tenth of a second.
pub fn wake_at(nanos_then: u64) {
    let Some(t) = TIME.0.get() else { return };
    let wait = nanos_then.saturating_sub(nanos()).min(100_000_000);
    cpu::wake_after((u128::from(wait) * u128::from(t.steps) / 1_000_000_000) as u32);
}

/// Thousandths of a second on the firmware's clock since `last`. It starts again after 4 seconds.
#[cfg(feature = "tries")]
pub fn slow_clock(last: &mut u64) -> f64 {
    let Some(p) = TIME.0.get().and_then(|t| t.power.as_ref()) else { return 0.0 };
    let (now, before) = (both(p.clock).0, *last);
    *last = now;
    (now.wrapping_sub(before) & u64::from(p.clock_end)) as f64 * 1000.0 / f64::from(CLOCK)
}

/// # Safety
/// Only one part of the kernel may use the screen at the same time.
unsafe fn screen() -> Option<Screen<'static>> {
    let s = FOUND.0.get()?.screen?;
    // SAFETY: `run` has mapped all of it.
    let dots = unsafe { from_raw_parts_mut(SCREEN as *mut u32, s.size / 4) };
    Some(Screen { dots, width: s.width, height: s.height, line: s.line, red_first: s.red_first })
}

pub extern "sysv64" fn run(found: *const Found) -> ! {
    // SAFETY: `start` gives a good one. The memory under it is free only after this copy.
    let mut found = unsafe { *found };
    cpu::start(0);
    Serial::start();
    say!("\nMascotOS core {}", env!("CARGO_PKG_VERSION"));
    // SAFETY: the list lies there, and only we use it.
    let bits = unsafe { from_raw_parts_mut((ALL + found.pages.0) as *mut u64, found.pages.1) };
    let mut pages = Pages::again(bits);
    prepare(&mut found, &mut pages).expect("no memory for our own tables");
    let found = *FOUND.0.get_or_init(|| found);
    let mb = found.memory >> 20;
    say!("memory: {mb} MB, {} pages of it are free", pages.free());
    if cpu::leaks() {
        say!("this processor does not say that it is free of the mistake \"Meltdown\": the walls between programs can be weak");
    }
    say!("files: {} KB", found.files.1.div_ceil(1024));
    let mut bytes = |at: u64, size: usize| {
        let whole = at < MOST && (at / PAGE as u64..=(at + size as u64) / PAGE as u64).all(|n| place(found.root, &mut pages, ALL + n * PAGE as u64).is_some());
        // SAFETY: this memory is there, and nobody writes to it.
        if whole { unsafe { from_raw_parts((ALL + at) as *const u8, size) } } else { &[][..] }
    };
    let mut list = |name| acpi::find(found.lists?, name, &mut bytes);
    let (power, processors) = (list(b"FACP").and_then(Power::read), list(b"APIC").unwrap_or_default());
    let _ = PROCESSORS.0.set(processors);
    let lines = Lines::read(processors);
    let mut code = [&[][..]; 64];
    if let Some(root) = found.lists {
        acpi::code(root, &mut code, &mut bytes);
    }
    let _ = CODE.0.set(code);
    if let Some(lines) = lines.filter(|l| l.at.is_multiple_of(PAGE as u64)) {
        map(&mut Tables { pages: &mut pages, offset: ALL }, found.root, LINES_AT, lines.at, PAGE, WRITE | NO_RUN | DEVICE).expect("no memory for our own tables");
        let _ = LINES.0.set(lines);
    }
    cpu::ready();
    let time = TIME.0.get_or_init(|| Time::start(power));
    if let Some(p) = &time.power {
        listen(p);
    }
    memory::begin(pages, found.root);
    // SAFETY: nobody else draws.
    let screen = unsafe { screen() };
    say!("screen: {}", if screen.is_some() { "ready" } else { "none" });
    if let Some(mut s) = screen {
        picture(&mut s, mb);
    }
    // SAFETY: `start` has put all files there.
    let files = unsafe { from_raw_parts((ALL + found.files.0) as *const u8, found.files.1) };
    #[cfg(feature = "tries")]
    crate::tries::run();
    system::begin(files, found.files.0, found.low)
}

/// If somebody pressed the power button since the last time.
pub fn button() -> bool {
    let Some(p) = TIME.0.get().and_then(|t| t.power.as_ref()).filter(|p| pressed(p)) else { return false };
    // SAFETY: the same port as in `pressed`. This takes only this one bit away.
    unsafe { out16(p.happened, BUTTON) };
    true
}

/// Our own addresses for the screen and the timer. The old addresses of the firmware go away, and
/// its memory becomes free.
fn prepare(found: &mut Found, pages: &mut Pages) -> Result<(), &'static str> {
    let root = found.root;
    let mut t = Tables { pages, offset: ALL };
    if let Some(s) = &found.screen {
        let inside = s.at % PAGE as u64;
        if inside != 0 {
            found.screen = None;
        } else {
            for at in (0..s.size as u64).step_by(PAGE) {
                map(&mut t, root, SCREEN + at, s.at + at, PAGE, WRITE | NO_RUN | COLLECT)?;
            }
        }
    }
    if let Some(at) = cpu::timer_at() {
        map(&mut t, root, DEVICES, at, PAGE, WRITE | NO_RUN | DEVICE)?;
    }
    // SAFETY: we run at our own addresses. Only the firmware needs the old ones, see `leave`.
    unsafe { (*((ALL + root) as *mut u64)) = 0 };
    cpu::use_tables(root);
    for (from, to) in found.later {
        (from..to).step_by(PAGE).for_each(|at| t.pages.give(at as usize / PAGE));
    }
    Ok(())
}

/// The place in the memory that this address means.
fn place(root: u64, pages: &mut Pages, address: u64) -> Option<u64> {
    look(&Tables { pages, offset: ALL }, root, address).map(|(at, _)| at)
}

/// Shows who we are, until a program draws.
fn picture(s: &mut Screen, mb: u64) {
    let (width, height) = (s.width, s.height);
    let size = (width / 480).clamp(1, 6);
    s.fill(BACK);
    s.mascot((width / 2, height * 2 / 5), height / 5);
    let left = |letters: usize, size: usize| (width / 2).saturating_sub(letters * 4 * size);
    let y = height * 7 / 10;
    write(s, (left(8, 2 * size), y), 2 * size, format_args!("MascotOS"));
    write(s, (left(36, size), y + 28 * size), size, format_args!("Our own kernel {}, {mb} MB memory", env!("CARGO_PKG_VERSION")));
}

/// From now on, this old interrupt line arrives at the processor with this number. False: there is no
/// such line, or it is a slow one, which we don't know yet.
pub fn connect(line: usize, number: u8) -> bool {
    let Some(to) = LINES.0.get().and_then(|l| *l.to.get(line)?) else { return false };
    for (place, value) in [(0x11 + 2 * u32::from(to), cpu::me() << 24), (0x10 + 2 * u32::from(to), number.into())] {
        // SAFETY: `run` has mapped this chip, and only we use it.
        unsafe {
            (LINES_AT as *mut u32).write_volatile(place);
            ((LINES_AT + 0x10) as *mut u32).write_volatile(value);
        }
    }
    true
}

/// The kernel needs this device itself.
pub fn ours(place: u64) -> bool {
    [cpu::timer_at(), LINES.0.get().map(|l| l.at)].contains(&Some(place))
}

/// The firmware gives us the power button.
fn listen(p: &Power) {
    // SAFETY: the firmware's own list says that these ports are for this.
    unsafe {
        if p.ours.0 != 0 && in16(p.control) & 1 == 0 {
            out8(p.ours.0, p.ours.1);
            let from = now();
            while in16(p.control) & 1 == 0 && now() < from + 3000 {}
        }
        out16(p.happened, BUTTON);
        out16(p.wanted, BUTTON);
    }
}

fn pressed(p: &Power) -> bool {
    // SAFETY: the same.
    unsafe { in16(p.happened) & BUTTON != 0 }
}

/// What our loader said to us.
pub fn options() -> impl Iterator<Item = u8> {
    FOUND.0.get().map(|f| f.options).unwrap_or([0; 128]).into_iter().take_while(|b| *b != 0)
}

/// The firmware's lists that have code.
pub fn code() -> impl Iterator<Item = &'static [u8]> {
    CODE.0.get().into_iter().flatten().copied()
}

/// All processors that the firmware knows.
pub fn processors() -> impl Iterator<Item = u32> {
    acpi::processors(PROCESSORS.0.get().copied().unwrap_or_default())
}

/// The screen, for the program that draws there.
pub fn shown() -> Option<Shown> {
    FOUND.0.get()?.screen
}

/// Turns the computer off, or starts it again.
pub fn leave(how: ResetType) -> ! {
    cpu::stop_others();
    if let Some(found) = FOUND.0.get() {
        // SAFETY: the firmware works at its old addresses, so it gets them back. We never go on after
        // this. The upper half of all addresses has the same tables, but forbids to run anything.
        unsafe {
            let root = (ALL + found.root) as *mut u64;
            *root = *root.add(256) & !NO_RUN;
            cpu::use_tables(found.root);
            (found.reset)(how, Status::SUCCESS, 0, core::ptr::null());
        }
    }
    if how == ResetType::COLD { restart() } else { cpu::stop() }
}

/// Without the firmware.
fn restart() -> ! {
    // SAFETY: on every computer with PCI, this port starts it again.
    unsafe { out8(0xCF9, 6) };
    cpu::stop()
}

/// The processor could not go on.
pub fn fault(m: &Moment) -> ! {
    let what = match m.number {
        0 => "division by zero",
        6 => "a command that does not exist",
        8 => "a fault while handling a fault",
        13 => "something that is not allowed",
        14 if m.error & 16 != 0 => "running what is not a program",
        14 if m.error & 1 == 0 => "an address without memory",
        14 if m.error & 2 != 0 => "writing where it is not allowed",
        14 => "reading where it is not allowed",
        _ => "an unknown fault",
    };
    let (at, wanted) = (m.at.wrapping_sub(KERNEL), if m.number == 14 { cpu::wanted() } else { 0 });
    broken(format_args!("{what} (number {}, error {:x}, at {at:x}, address {wanted:x})", m.number, m.error))
}

#[panic_handler]
fn panicked(info: &PanicInfo) -> ! {
    match info.location() {
        Some(l) => broken(format_args!("{} ({}:{})", info.message(), l.file(), l.line())),
        None => broken(format_args!("{}", info.message())),
    }
}

/// Says what happened, waits so that somebody can read it, and starts again.
pub fn broken(what: fmt::Arguments) -> ! {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::Relaxed) {
        restart(); // even this went wrong
    }
    cpu::stop_others();
    say!("\nFAULT: {what}");
    // SAFETY: whoever used the screen before never goes on.
    if let Some(s) = &mut unsafe { screen() } {
        let size = (s.width / 480).clamp(1, 6);
        s.fill([110, 20, 30]);
        write(s, (20 * size, 20 * size), size, format_args!("MascotOS made a mistake.\nThe computer starts again in 10 seconds.\n\n{what}"));
    }
    let from = now();
    while TIME.0.get().is_some() && now() < from + 10_000 {
        core::hint::spin_loop();
    }
    leave(ResetType::COLD)
}
