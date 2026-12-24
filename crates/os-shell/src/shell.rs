//! The window on the appliance. It draws straight into the screen's memory and reads the
//! keyboard and the mouse from the kernel. There is no desktop below it.
use crate::keys::{Input, POWER};
use crate::paint::Canvas;
use egui::{Color32, Context, Event, OutputCommand, RawInput, Rect, Shape, Stroke, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);

pub fn run() -> Result<(), String> {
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

    let mut app = mascot_ui::App::new(&ctx, true);
    let mut devices = Devices::default();
    let mut news = News::default();
    let start = Instant::now();
    loop {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            time: Some(start.elapsed().as_secs_f64()),
            events: std::mem::take(&mut events),
            ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let mut out = ctx.run_ui(raw, |ui| {
            app.frame(ui);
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
        if let Some(s) = app.snapshot() {
            news.tell(s.tasks.iter().map(|t| (t.id, format!("{:?}", t.status))));
        }

        let window = out.viewport_output.get(&ViewportId::ROOT);
        if window.is_some_and(|w| w.commands.contains(&ViewportCommand::Close)) {
            return Ok(());
        }
        let due = Instant::now() + window.map_or(SECOND, |w| w.repaint_delay).min(Duration::from_secs(60));
        loop {
            devices.look();
            let left = due.saturating_duration_since(Instant::now());
            if devices.wait(&woken, left.min(SECOND), &mut input, &mut events) {
                app.quit(&ctx);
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
}

#[derive(Default)]
struct Devices {
    list: Vec<Device>,
    looked: Option<Instant>,
}

impl Devices {
    /// Looks for new ones, once a second.
    fn look(&mut self) {
        if self.looked.is_some_and(|t| t.elapsed() < SECOND) {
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
            self.list.push(Device { path, file, size });
        }
    }

    /// Waits for a key, the mouse or a wake-up. True when the power button was pressed.
    fn wait(&mut self, wake: &io::PipeReader, most: Duration, input: &mut Input, events: &mut Vec<Event>) -> bool {
        let watch = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let mut all: Vec<_> = self.list.iter().map(|d| watch(d.file.as_raw_fd())).collect();
        all.push(watch(wake.as_raw_fd()));
        // SAFETY: the list lives until the call is over, and its length is right.
        unsafe { libc::poll(all.as_mut_ptr(), all.len() as _, most.as_micros().div_ceil(1000) as i32) };
        let mut power = false;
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
                power |= (kind, code, value) == (1, POWER, 1);
                input.take(kind, code, value, d.size, events);
            }
            true
        });
        power
    }
}

/// The largest place on an axis, or 0 when the device has no such axis.
fn largest(device: &File, axis: u32) -> f32 {
    const EVIOCGABS: u32 = 0x8018_4540;
    let mut info = [0i32; 6];
    // SAFETY: the kernel writes 24 bytes.
    let good = unsafe { libc::ioctl(device.as_raw_fd(), (EVIOCGABS + axis) as _, info.as_mut_ptr()) } == 0;
    if good { info[2] as f32 } else { 0.0 }
}
