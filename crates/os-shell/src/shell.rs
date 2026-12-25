//! The window on the appliance. It draws straight into the screen's memory and reads the
//! keyboard and the mouse from the kernel. There is no desktop below it.
use crate::init::{INSTALL, SLEEP};
use crate::keys::{self, Input};
use crate::paint::Canvas;
use crate::update;
use egui::{Color32, Context, Event, OutputCommand, RawInput, Rect, Shape, Stroke, Ui, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use mascot_ui::lock::Lock;
use mascot_ui::LOW;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use tool_runtime::system::{self, Battery};

const SECOND: Duration = Duration::from_secs(1);

/// What fills the screen.
trait Page {
    fn frame(&mut self, ui: &mut Ui);
    /// The frame can be seen now.
    fn shown(&mut self);
    /// The power button was pressed, or the battery is empty.
    fn power(&mut self, ctx: &Context);
    /// The sleep key was pressed, the lid was closed, or nobody was here for a while.
    fn sleep(&mut self, ctx: &Context);
    /// Nobody touched anything since then. Is it time to sleep, to save the battery?
    fn bored(&self, since: Instant) -> bool;
    /// The computer sleeps or just woke. The power button did that, so it does not turn off now. On a busy
    /// computer, the kernel tells us of the button only after it woke.
    fn wakes(&self) -> bool {
        false
    }
    /// Comes every five seconds.
    fn battery(&mut self, now: Option<Battery>);
}

/// The mascot and the task board.
struct Board {
    app: mascot_ui::App,
    news: News,
    sleeps: bool,
    /// Only in memory. The first process looks into it.
    folder: PathBuf,
}

impl Page for Board {
    fn frame(&mut self, ui: &mut Ui) {
        self.app.frame(ui);
        if std::mem::take(&mut self.app.sleep) {
            self.sleep(ui.ctx());
        }
    }

    fn shown(&mut self) {
        if let Some(s) = self.app.snapshot() {
            if !self.news.board {
                let _ = fs::write(self.folder.join(update::SHOWN), "");
            }
            self.news.tell(s.tasks.iter().map(|t| (t.id, format!("{:?}", t.status))));
        }
    }

    fn power(&mut self, ctx: &Context) {
        self.app.quit(ctx);
    }

    /// Only this window ends. The service stays.
    fn sleep(&mut self, ctx: &Context) {
        self.sleeps = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn bored(&self, since: Instant) -> bool {
        since.elapsed() > 600 * SECOND && !self.app.works()
    }

    fn battery(&mut self, now: Option<Battery>) {
        self.app.battery = now;
        let offer = fs::read_to_string(update::OFFER).unwrap_or_default();
        self.app.update = offer.parse().ok();
        self.app.too_large = offer == os_update::TOO_LARGE;
    }
}

pub fn run() -> Result<(), String> {
    let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
    // Text that is not sent yet outlives the sleep.
    let draft = folder.join("draft");
    let board = show(|ctx| {
        let mut app = mascot_ui::App::new(ctx, true);
        app.input = fs::read_to_string(&draft).unwrap_or_default();
        let _ = fs::remove_file(&draft);
        Board { app, news: News::default(), sleeps: false, folder }
    })?;
    // A lid that closes right after "Turn off" does not turn that into a sleep.
    if board.sleeps && !board.app.ends {
        fs::write(&draft, &board.app.input).map_err(|e| format!("draft: {e}")).unwrap_or_else(|e| println!("{e}"));
        std::process::exit(SLEEP);
    }
    if board.app.install {
        std::process::exit(INSTALL);
    }
    Ok(())
}

/// The password screen. The first process is at the other end of `first`, and opens the disk.
struct Password {
    lock: Lock,
    first: UnixStream,
    answers: Receiver<String>,
    told: bool,
    /// The computer sleeps as soon as this screen hides the board.
    sleep_first: bool,
    /// The first process was told to sleep, and did not say "awake" yet.
    asleep: bool,
    woke: Option<Instant>,
}

impl Page for Password {
    fn frame(&mut self, ui: &mut Ui) {
        while let Ok(answer) = self.answers.try_recv() {
            match &*answer {
                "open" => {
                    let _ = self.first.write_all(b"\n");
                    self.power(ui.ctx());
                }
                "wrong" => self.lock.wrong(ui.ctx()),
                "choose" => self.lock.choose(ui.ctx()),
                "done" => self.lock.repaired(),
                "awake" => {
                    self.lock.awake(ui.ctx());
                    (self.asleep, self.woke) = (false, Some(Instant::now()));
                }
                other => match other.strip_prefix("code ") {
                    Some(code) => self.lock.code(code),
                    None => self.lock.trouble(other),
                },
            }
        }
        if let Some(line) = self.lock.frame(ui)
            && let Err(e) = self.first.write_all(format!("{line}\n").as_bytes())
        {
            self.lock.trouble(&e.to_string());
        }
    }

    fn shown(&mut self) {
        if !std::mem::replace(&mut self.told, true) {
            println!("window: the password screen is on");
            if self.sleep_first {
                self.tell_to_sleep();
            }
        }
    }

    fn power(&mut self, ctx: &Context) {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn sleep(&mut self, _: &Context) {
        self.tell_to_sleep();
    }

    fn bored(&self, since: Instant) -> bool {
        !self.asleep && Some(since).max(self.woke).is_some_and(|s| s.elapsed() > 60 * SECOND)
    }

    fn wakes(&self) -> bool {
        self.asleep || self.woke.is_some_and(|w| w.elapsed() < 3 * SECOND)
    }

    fn battery(&mut self, now: Option<Battery>) {
        self.lock.battery = now;
    }
}

impl Password {
    fn tell_to_sleep(&mut self) {
        if !std::mem::replace(&mut self.asleep, true) && self.first.write_all(b"sleep\n").is_err() {
            self.asleep = false;
        }
    }
}

/// `new`: the user chooses a password for a new disk. `sleep`: the disk is open. The computer
/// sleeps now, and asks for the password when it wakes.
pub fn password(new: bool, sleep: bool) -> Result<(), String> {
    page(move |ctx| Lock::new(ctx, new), sleep)
}

/// The page of a recovery disk. The one who started it does the work.
pub fn recovery() -> Result<(), String> {
    page(Lock::repair, false)
}

fn page(lock: impl FnOnce(&Context) -> Lock, sleep: bool) -> Result<(), String> {
    // SAFETY: the first process gave us this socket in the place of the usual input, and nothing
    // else here uses that.
    let first = unsafe { UnixStream::from_raw_fd(0) };
    let from = first.try_clone().map_err(|e| e.to_string())?;
    show(|ctx| {
        let (to, answers) = channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let _ = to.send(line);
                ctx2.request_repaint();
            }
        });
        Password { lock: lock(ctx), first, answers, told: false, sleep_first: sleep, asleep: false, woke: None }
    })
    .map(drop)
}

/// What the battery says, looked up again and again.
#[derive(Default)]
struct Watch {
    now: Option<Battery>,
    looked: Option<Instant>,
    /// How many times in a row it was empty. One wrong number must not turn the computer off.
    empty: u8,
}

impl Watch {
    /// True when it looked, every five seconds.
    fn look(&mut self) -> bool {
        if self.looked.is_some_and(|t| t.elapsed() < 5 * SECOND) {
            return false;
        }
        self.looked = Some(Instant::now());
        self.take(system::battery());
        true
    }

    fn take(&mut self, now: Option<Battery>) {
        let below = |b: Option<Battery>, percent| b.is_some_and(|b| !b.plugged && b.percent <= percent);
        if below(now, LOW) && !below(self.now, LOW) {
            println!("battery: low");
        }
        self.empty = if below(now, 3) { self.empty.saturating_add(1) } else { 0 };
        if self.empty == 2 {
            println!("battery: empty");
        }
        self.now = now;
    }
}

/// Shows the page until it closes, and gives it back.
fn show<P: Page>(make: impl FnOnce(&Context) -> P) -> Result<P, String> {
    let mut screen = Screen::open()?;
    // A screen with very small dots gets everything twice as large.
    let scale = (screen.height / 800).max(1) as f32;
    let size = vec2(screen.width as f32, screen.height as f32) / scale;
    let mut canvas = Canvas::new(screen.width, screen.height);
    let mut input = Input::new(size);
    let mut events: Vec<Event> = vec![];

    let ctx = Context::default();
    let (mut woken, wake) = io::pipe().map_err(|e| e.to_string())?;
    let waiting = Arc::new(AtomicBool::new(false));
    let flag = waiting.clone();
    ctx.set_request_repaint_callback(move |info| {
        if info.delay.is_zero() && !flag.swap(true, Ordering::SeqCst) {
            let _ = (&wake).write(&[1]);
        }
    });

    let mut page = make(&ctx);
    let mut devices = Devices::default();
    let mut watch = Watch::default();
    let start = Instant::now();
    // The first picture comes when the keys work, so no letter is lost. Without a keyboard it
    // comes anyway.
    while !devices.keyboard() && start.elapsed() < 5 * SECOND {
        devices.look();
        std::thread::sleep(SECOND / 50);
    }
    let mut touched = Instant::now();
    loop {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            time: Some(start.elapsed().as_secs_f64()),
            events: keys::next(&mut events),
            ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let mut out = ctx.run_ui(raw, |ui| {
            page.frame(ui);
            if input.seen {
                arrow(ui.ctx(), &input);
            }
        });
        for command in &out.platform_output.commands {
            if let OutputCommand::CopyText(text) = command {
                input.clipboard.clone_from(text);
            }
        }
        canvas.take_textures(&mut out.textures_delta);
        canvas.draw(&ctx.tessellate(out.shapes, out.pixels_per_point), out.pixels_per_point);
        screen.show(&canvas).map_err(|e| format!("screen: {e}"))?;
        page.shown();

        let window = out.viewport_output.get(&ViewportId::ROOT);
        if window.is_some_and(|w| w.commands.contains(&ViewportCommand::Close)) {
            return Ok(page);
        }
        let mut due = Instant::now();
        if events.is_empty() {
            due += window.map_or(SECOND, |w| w.repaint_delay).min(Duration::from_secs(60));
        }
        loop {
            devices.look();
            let left = due.saturating_duration_since(Instant::now());
            let pressed = devices.wait(&woken, left.min(SECOND), &mut input, &mut events);
            if pressed.power && !page.wakes() {
                page.power(&ctx);
            }
            if watch.look() {
                page.battery(watch.now);
                ctx.request_repaint();
                if watch.empty == 2 {
                    page.power(&ctx);
                }
            }
            if pressed.power || !events.is_empty() {
                touched = Instant::now();
            }
            if pressed.sleep || watch.now.is_some_and(|b| !b.plugged) && page.bored(touched) {
                page.sleep(&ctx);
                touched = Instant::now();
            }
            if waiting.load(Ordering::SeqCst) {
                // First the byte, then the flag. The other way round, a call in between adds a
                // second byte for this read, and the next read waits for ever.
                let _ = woken.read(&mut [0; 8]);
                waiting.store(false, Ordering::SeqCst);
                break;
            }
            if !events.is_empty() || Instant::now() >= due {
                break;
            }
        }
    }
}

/// The mouse.
fn arrow(ctx: &Context, input: &Input) {
    let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("mouse"));
    let points = [(0.0, 0.0), (0.0, 17.0), (12.0, 12.0)].map(|(x, y)| input.pointer + vec2(x, y));
    ctx.layer_painter(layer).add(Shape::convex_polygon(points.to_vec(), Color32::BLACK, Stroke::new(1.5, Color32::WHITE)));
}

/// Tells the serial line how things go, for the tests and for finding faults. Never what the
/// user wrote.
#[derive(Default)]
struct News {
    board: bool,
    tasks: HashMap<u64, String>,
}

impl News {
    fn tell(&mut self, tasks: impl Iterator<Item = (u64, String)>) {
        if !std::mem::replace(&mut self.board, true) {
            println!("window: the board is on the screen");
            self.tasks.extend(tasks); // from the time before, so they are not news
            return;
        }
        for (id, status) in tasks {
            if self.tasks.get(&id) != Some(&status) {
                println!("task {id}: {status}");
                self.tasks.insert(id, status);
            }
        }
    }
}

struct Screen {
    file: File,
    width: usize,
    height: usize,
    /// Bytes in one row of the screen's memory. It can be more than the dots need.
    row: usize,
    /// How far red, green and blue are moved to the left in the number of a dot.
    red: u32,
    green: u32,
    blue: u32,
    shown: Vec<Color32>,
    bytes: Vec<u8>,
}

impl Screen {
    /// The kernel needs a moment to find the screen, and the first process to hand it over.
    fn open() -> Result<Screen, String> {
        let start = Instant::now();
        let file = loop {
            match fs::OpenOptions::new().read(true).write(true).open("/dev/fb0") {
                Ok(f) => break f,
                Err(e) if start.elapsed() > 10 * SECOND => return Err(format!("There is no screen: {e}")),
                Err(_) => std::thread::sleep(SECOND / 20),
            }
        };
        const FBIOGET_VSCREENINFO: u32 = 0x4600;
        const FBIOGET_FSCREENINFO: u32 = 0x4602;
        let (mut var, mut fix) = ([0u32; 40], [0u32; 20]);
        // SAFETY: the kernel writes 160 bytes in the first case and 80 in the second.
        let good = unsafe {
            libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as _, var.as_mut_ptr()) == 0
                && libc::ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO as _, fix.as_mut_ptr()) == 0
        };
        let (width, height, bits, row) = (var[0] as usize, var[1] as usize, var[6], fix[12] as usize);
        if !good || bits != 32 || width == 0 || height == 0 || row < width * 4 || [var[8], var[11], var[14]].iter().any(|b| *b > 24) {
            return Err(format!("I can't use this screen: {width} x {height}, {bits} bits."));
        }
        // An impossible colour, so the first picture is written in full.
        let shown = vec![Color32::TRANSPARENT; width * height];
        Ok(Screen { file, width, height, row, red: var[8], green: var[11], blue: var[14], shown, bytes: vec![0; width * 4] })
    }

    /// Writes only the rows that changed.
    fn show(&mut self, canvas: &Canvas) -> io::Result<()> {
        let rows = canvas.pixels.chunks_exact(self.width).zip(self.shown.chunks_exact_mut(self.width));
        for (y, (new, old)) in rows.enumerate().filter(|(_, (new, old))| new != old) {
            old.copy_from_slice(new);
            for (to, p) in self.bytes.as_chunks_mut::<4>().0.iter_mut().zip(new) {
                *to = ((p.r() as u32) << self.red | (p.g() as u32) << self.green | (p.b() as u32) << self.blue).to_le_bytes();
            }
            self.file.write_all_at(&self.bytes, (y * self.row) as u64)?;
        }
        Ok(())
    }
}

struct Device {
    path: PathBuf,
    file: File,
    /// The largest place on each axis, for a device that names places.
    size: Vec2,
    keyboard: bool,
}

/// The buttons that are for the computer itself.
#[derive(Default, Debug, PartialEq)]
struct Pressed {
    power: bool,
    /// The sleep key, or the lid was closed.
    sleep: bool,
}

impl Pressed {
    fn take(&mut self, kind: u16, code: u16, value: i32) {
        self.power |= (kind, code, value) == (1, 116, 1);
        self.sleep |= matches!((kind, code, value), (1, 142, 1) | (5, 0, 1));
    }
}

#[derive(Default)]
struct Devices {
    list: Vec<Device>,
    looked: Option<Instant>,
}

impl Devices {
    fn keyboard(&self) -> bool {
        self.list.iter().any(|d| d.keyboard)
    }

    /// Looks for new ones, once a second.
    fn look(&mut self) {
        if self.keyboard() && self.looked.is_some_and(|t| t.elapsed() < SECOND) {
            return;
        }
        self.looked = Some(Instant::now());
        for path in fs::read_dir("/dev/input").into_iter().flatten().flatten().map(|f| f.path()) {
            if !path.to_string_lossy().contains("/event") || self.list.iter().any(|d| d.path == path) {
                continue;
            }
            // Not ours yet: the first process hands it over soon.
            let Ok(file) = File::open(&path) else { continue };
            let size = vec2(largest(&file, 0), largest(&file, 1));
            let keyboard = has_enter(&file);
            self.list.push(Device { path, file, size, keyboard });
        }
    }

    /// Waits for a key, the mouse or a wake-up.
    fn wait(&mut self, wake: &io::PipeReader, most: Duration, input: &mut Input, events: &mut Vec<Event>) -> Pressed {
        let watch = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let mut all: Vec<_> = self.list.iter().map(|d| watch(d.file.as_raw_fd())).collect();
        all.push(watch(wake.as_raw_fd()));
        // SAFETY: the list lives until the call is over, and its length is right.
        unsafe { libc::poll(all.as_mut_ptr(), all.len() as _, most.as_micros().div_ceil(1000) as i32) };
        let mut pressed = Pressed::default();
        let mut ready = all.iter().map(|p| p.revents != 0);
        self.list.retain_mut(|d| {
            if !ready.next().unwrap_or(false) {
                return true;
            }
            const MESSAGE: usize = size_of::<libc::input_event>();
            let mut raw = [0; MESSAGE * 64];
            let n = d.file.read(&mut raw).unwrap_or(0);
            if n == 0 {
                input.let_go(events); // it was unplugged
                return false;
            }
            for m in raw[..n].as_chunks::<MESSAGE>().0 {
                let (kind, code) = (u16::from_ne_bytes([m[16], m[17]]), u16::from_ne_bytes([m[18], m[19]]));
                let value = i32::from_ne_bytes([m[20], m[21], m[22], m[23]]);
                pressed.take(kind, code, value);
                input.take(kind, code, value, d.size, events);
            }
            true
        });
        pressed
    }
}

/// A keyboard has the Enter key. A mouse and the power button don't.
fn has_enter(device: &File) -> bool {
    const EVIOCGBIT_KEYS: u32 = 0x8060_4521;
    let mut keys = [0u8; 96];
    // SAFETY: the kernel writes 96 bytes, one bit for each key.
    let good = unsafe { libc::ioctl(device.as_raw_fd(), EVIOCGBIT_KEYS as _, keys.as_mut_ptr()) } >= 0;
    good && keys[28 / 8] >> (28 % 8) & 1 == 1
}

/// The largest place on an axis, or 0 when the device has no such axis.
fn largest(device: &File, axis: u32) -> f32 {
    const EVIOCGABS: u32 = 0x8018_4540;
    let mut info = [0i32; 6];
    // SAFETY: the kernel writes 24 bytes.
    let good = unsafe { libc::ioctl(device.as_raw_fd(), (EVIOCGABS + axis) as _, info.as_mut_ptr()) } == 0;
    if good { info[2] as f32 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_empty_battery_without_a_charger_turns_it_off() {
        let empty = |list: &[(u8, bool)]| {
            let mut w = Watch::default();
            list.iter().any(|(percent, plugged)| {
                w.take(Some(Battery { percent: *percent, plugged: *plugged }));
                w.empty >= 2
            })
        };
        assert!(empty(&[(4, false), (3, false), (2, false)]));
        assert!(!empty(&[(50, false), (0, false), (50, false), (0, false)]), "wrong numbers, one at a time");
        assert!(!empty(&[(2, true), (2, true), (3, true)]), "it is charging");
        let mut w = Watch::default();
        (0..5).for_each(|_| w.take(None));
        assert_eq!(w.empty, 0, "no battery is not an empty one");
    }

    #[test]
    fn the_lid_and_the_sleep_key_mean_sleep() {
        let pressed = |kind, code, value| {
            let mut p = Pressed::default();
            p.take(kind, code, value);
            (p.power, p.sleep)
        };
        assert_eq!(pressed(1, 116, 1), (true, false));
        assert_eq!(pressed(1, 142, 1), (false, true));
        assert_eq!(pressed(5, 0, 1), (false, true));
        for other in [(1, 116, 0), (1, 142, 0), (5, 0, 0), (5, 1, 1), (1, 30, 1)] {
            assert_eq!(pressed(other.0, other.1, other.2), (false, false), "{other:?}");
        }
    }
}
