//! The acceptance tests of Phase 1, milestones 1 to 9 and 11 (SPEC.md): the real image in QEMU, used like a
//! person does: with a keyboard, a mouse, a screen and a power button. The serial line only says
//! how each task ends. `scripts/appliance.ps1 test` runs this.
use os_update::Tries;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "kernel/mod.rs"]
mod our_kernel;

type Color = [u8; 3];
const SKY: Color = [0xdf, 0xea, 0xf4];
const BODY: Color = [0x2b, 0x5d, 0x8c];
const YES: Color = [0x1d, 0x7a, 0x4b];
/// The colours of the mascot's lamp.
const ASKING: Color = [0xff, 0xb8, 0x2e];
const HAPPY: Color = [0x57, 0xd9, 0x8a];
const SAD: Color = [0xe8, 0x5d, 0x4a];
/// Red words.
const WARNING: Color = [0xb5, 0x3a, 0x2a];

const PASSWORD: &str = "three red buses";
/// Words that must not come out of the machine: the password, and what the user writes.
const PRIVATE: [&str; 5] = [PASSWORD, "Test Shop", "note.txt", "buy milk", "wallet"];

/// So long a test waits before it says that the machine hangs. A slow computer is no error: with a
/// weak charger, the firmware alone once took more than 40 seconds.
const HANGS: Duration = Duration::from_secs(300);

/// On battery, Windows slows down programs in the background, and the start takes up to eight times
/// longer. This asks for full speed, only for this one program (DECISIONS.md, 30).
#[cfg(windows)]
fn at_full_speed(program: &Child) {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetProcessInformation(process: RawHandle, class: i32, value: *const [u32; 3], size: u32) -> i32;
    }
    // PROCESS_POWER_THROTTLING_STATE: version 1, about the speed (1), not slowed down (0).
    // SAFETY: the handle is open as long as `program`, and the value has the size that is said.
    let done = unsafe { SetProcessInformation(program.as_raw_handle(), 4, &[1, 1, 0], 12) };
    assert!(done != 0, "{}", std::io::Error::last_os_error());
}

struct Screen {
    width: usize,
    dots: Vec<Color>,
}

impl Screen {
    fn count(&self, color: Color) -> usize {
        self.dots.iter().filter(|d| **d == color).count()
    }

    /// Left, right and middle of the first large area with this colour. Letters are too thin.
    fn area(&self, color: Color) -> Option<(usize, usize, usize)> {
        let rows = self.dots.chunks_exact(self.width).enumerate();
        let mut hits = rows.filter_map(|(y, row)| {
            let start = row.windows(20).position(|w| w.iter().all(|d| *d == color))?;
            Some((start, row.iter().rposition(|d| *d == color)?, y))
        });
        let (left, right, top) = hits.next()?;
        let bottom = hits.take_while(|h| h.2 < top + 60).last()?.2;
        Some((left, right, (top + bottom) / 2))
    }
}

thread_local! {
    /// This test is about our own kernel, and not about Linux.
    static OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn ours() -> bool {
    OURS.get()
}

fn qemu() -> String {
    std::env::var("MASCOT_QEMU").expect("start this with scripts\\appliance.ps1 test")
}

/// The image that this test is about.
fn image() -> String {
    std::env::var(if ours() { "MASCOT_CORE" } else { "MASCOT_IMAGE" }).expect("start this with scripts\\appliance.ps1 test")
}

/// Tests of both systems run at the same time, so each has its own names.
fn own(name: &str) -> String {
    if ours() { format!("ours-{name}") } else { name.into() }
}

struct Vm {
    qemu: Child,
    commands: BufReader<TcpStream>,
    serial: Arc<Mutex<String>>,
    pictures: PathBuf,
    /// How much of the serial text the test has used.
    read: usize,
    /// How long it may take until something happens.
    patience: Duration,
}

impl Drop for Vm {
    fn drop(&mut self) {
        let _ = self.qemu.kill();
        let _ = self.qemu.wait();
    }
}

impl Vm {
    /// `MASCOT_QEMU` holds the program and its options, one per line. `name` is for the pictures.
    fn start(name: &str, disk: Option<&Path>) -> Vm {
        Vm::start_with(name, disk, &[])
    }

    fn start_with(name: &str, disk: Option<&Path>, more: &[&str]) -> Vm {
        Vm::start_line(&qemu().replace(&std::env::var("MASCOT_IMAGE").unwrap(), &image()), &own(name), disk, more)
    }

    fn start_line(line: &str, name: &str, disk: Option<&Path>, more: &[&str]) -> Vm {
        let mut args = line.lines();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut qemu = Command::new(args.next().unwrap())
            .args(args)
            .args(disk.into_iter().flat_map(|d| ["-drive".into(), format!("if=virtio,format=raw,file={}", d.display())]))
            .args(more)
            .args(["-display", "none", "-serial", "stdio", "-qmp", &format!("tcp:127.0.0.1:{port},server=on,wait=off")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        #[cfg(windows)]
        at_full_speed(&qemu);
        let serial: Arc<Mutex<String>> = Arc::default();
        let (mut from, to) = (BufReader::new(qemu.stdout.take().unwrap()), serial.clone());
        std::thread::spawn(move || {
            let mut line = vec![];
            while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                to.lock().unwrap().push_str(&String::from_utf8_lossy(&line));
                line.clear();
            }
        });
        let start = Instant::now();
        let stream = loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => break s,
                Err(e) if start.elapsed() > HANGS => panic!("QEMU does not answer: {e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        // A QEMU that hangs is a failure, and not an endless test.
        stream.set_read_timeout(Some(HANGS)).unwrap();
        let pictures = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("boot").join(name);
        std::fs::create_dir_all(&pictures).unwrap();
        let mut vm = Vm { qemu, commands: BufReader::new(stream), serial, pictures, read: 0, patience: HANGS };
        vm.tell("qmp_capabilities", json!({}));
        vm
    }

    /// Gives QEMU a command, and returns its answer.
    fn tell(&mut self, what: &str, how: Value) -> Value {
        writeln!(self.commands.get_mut(), "{}", json!({"execute": what, "arguments": how})).unwrap();
        loop {
            let mut line = String::new();
            assert!(self.commands.read_line(&mut line).unwrap() > 0, "QEMU ended. Serial line:\n{}", self.serial());
            let v: Value = serde_json::from_str(&line).unwrap();
            assert!(v.get("error").is_none(), "{what}: {line}");
            if let Some(answer) = v.get("return") {
                return answer.clone();
            }
        }
    }

    fn serial(&self) -> String {
        self.serial.lock().unwrap().clone()
    }

    fn screen(&mut self) -> Screen {
        let file = self.pictures.join("now.ppm");
        self.tell("screendump", json!({"filename": file}));
        let raw = std::fs::read(file).unwrap();
        // "P6 width height 255", then three bytes for each dot.
        let mut parts = raw.splitn(4, u8::is_ascii_whitespace);
        let mut number = || String::from_utf8_lossy(parts.next().unwrap()).parse::<usize>();
        let (_, width, height) = (number(), number().unwrap(), number().unwrap());
        let dots = raw[raw.len() - width * height * 3..].as_chunks::<3>().0.to_vec();
        Screen { width, dots }
    }

    /// For people who want to see it.
    fn picture(&mut self, name: &str) {
        let file = self.pictures.join(format!("{name}.png"));
        self.tell("screendump", json!({"filename": file, "format": "png"}));
    }

    fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Vm) -> bool) {
        let start = Instant::now();
        while !ok(self) {
            if start.elapsed() > self.patience {
                self.picture("trouble");
                panic!("I waited too long for: {what}. Serial line:\n{}", self.serial());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits for the lamp of the mascot. The colour is nowhere else.
    fn lamp(&mut self, what: &str, color: Color) {
        self.until(what, |vm| vm.screen().count(color) > 30);
    }

    /// The next news about a task on the serial line, such as "Waiting".
    fn state(&mut self, wanted: &str) {
        let mut got = String::new();
        self.until(&format!("a task that says {wanted}"), |vm| {
            let all = vm.serial();
            let Some((line, _)) = all[vm.read..].split_once('\n') else { return false };
            vm.read += line.len() + 1;
            let Some((_, state)) = line.trim().trim_start_matches("window: ").strip_prefix("task ").and_then(|l| l.split_once(": ")) else { return false };
            got = state.into();
            state != "Running"
        });
        if got != wanted {
            self.picture("trouble");
        }
        assert_eq!(got, wanted, "Serial line:\n{}", self.serial());
    }

    fn write(&mut self, text: &str) {
        self.press(&format!("{text}\n"));
    }

    fn press(&mut self, text: &str) {
        for c in text.chars() {
            let name = match c {
                ' ' => "spc".into(),
                '.' => "dot".into(),
                '\n' => "ret".into(),
                '@' => "2".into(),
                '\t' => "tab".into(),
                '-' => "minus".into(),
                '/' => "slash".into(),
                ':' => "semicolon".into(),
                c => c.to_ascii_lowercase().to_string(),
            };
            let shift = (c.is_ascii_uppercase() || "@:".contains(c)).then_some("shift");
            let keys: Vec<_> = shift.into_iter().chain([&*name]).map(|k| json!({"type": "qcode", "data": k})).collect();
            self.tell("send-key", json!({"keys": keys, "hold-time": 20}));
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn point(&mut self, x: usize, y: usize) {
        let s = self.screen();
        let place = |at: usize, all: usize| at * 0x7fff / all;
        let moves = [("x", place(x, s.width)), ("y", place(y, s.dots.len() / s.width))];
        let events: Vec<_> = moves.iter().map(|(axis, value)| json!({"type": "abs", "data": {"axis": axis, "value": value}})).collect();
        self.tell("input-send-event", json!({"events": events}));
    }

    fn click(&mut self, x: usize, y: usize) {
        self.hold((x, y), true);
        self.hold((x, y), false);
    }

    /// Presses the mouse button there, or lets it go.
    fn hold(&mut self, (x, y): (usize, usize), down: bool) {
        self.point(x, y);
        std::thread::sleep(Duration::from_millis(150));
        self.tell("input-send-event", json!({"events": [{"type": "btn", "data": {"button": "left", "down": down}}]}));
    }

    fn says(&mut self, words: &str) {
        self.until(words, |vm| vm.serial().contains(words));
    }

    /// The recovery code is only on the screen and in the memory of the machine. So this looks
    /// there: five groups of five signs.
    fn code(&mut self) -> String {
        let file = self.pictures.join("memory");
        self.tell("pmemsave", json!({"val": 0, "size": 1u64 << 30, "filename": file}));
        let mut memory = BufReader::with_capacity(1 << 20, std::fs::File::open(&file).unwrap());
        let (mut part, mut groups) = (vec![], vec![]);
        let group = |g: &[u8]| g.len() == 5 && g.iter().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
        let code = loop {
            part.clear();
            assert!(memory.read_until(b'-', &mut part).unwrap() > 0, "there is no code in the memory");
            let word = part.strip_suffix(b"-").unwrap_or(&part);
            // The last group ends with something else, and the first one begins after it.
            if groups.len() == 4 && word.len() >= 5 && group(&word[..5]) {
                groups.push(word[..5].to_vec());
                break groups.join(&b'-');
            }
            if group(word) && !groups.is_empty() {
                groups.push(word.to_vec());
                continue;
            }
            let last = &word[word.len().saturating_sub(5)..];
            groups = if group(last) { vec![last.to_vec()] } else { vec![] };
        };
        std::fs::remove_file(file).unwrap();
        String::from_utf8(code).unwrap()
    }

    /// After a new password: waits for the page with the code, reads it and goes on to the board.
    fn note_the_code(&mut self) -> String {
        self.says("disk: code");
        let code = self.code();
        // The page of before can still be on the screen, or a half of it, and its button is at another
        // place. The right one is just below the red words.
        let mut place = None;
        self.until("the page with the code", |vm| {
            let s = vm.screen();
            let red = s.dots.chunks_exact(s.width).rposition(|row| row.contains(&WARNING));
            place = vm.blue().filter(|(_, y)| red.is_some_and(|red| (red..red + 60).contains(y)));
            place.is_some()
        });
        let (x, y) = place.unwrap();
        self.picture("code");
        assert!(!self.serial().contains("the board") && !self.serial().contains(&code[..5]), "{}", self.serial());
        // A slow hand. A click that takes long still counts.
        self.hold((x, y), true);
        std::thread::sleep(Duration::from_secs(1));
        self.hold((x, y), false);
        self.board();
        code
    }

    /// Waits for the blue button on a page such as the password screen.
    fn button(&mut self, what: &str) -> (usize, usize) {
        let mut place = None;
        self.until(what, |vm| {
            place = vm.blue();
            place.is_some()
        });
        place.unwrap()
    }

    fn blue(&mut self) -> Option<(usize, usize)> {
        // The mascot on the left has the same blue.
        let mut s = self.screen();
        let half = s.width / 2;
        s.dots = s.dots.chunks_exact(s.width).flat_map(|row| &row[half..]).copied().collect();
        s.width = half;
        s.area(BODY).map(|(left, right, y)| (half + (left + right) / 2, y))
    }

    /// Opens a disk that has a password, and waits for the board.
    fn unlock(&mut self) {
        self.says("the password screen is on");
        self.write(PASSWORD);
        self.board();
    }

    fn board(&mut self) {
        self.says("the board is on the screen");
        self.until("the mascot", |vm| vm.screen().count(BODY) > 2000);
    }

    /// Presses the power button and gives the whole serial text.
    fn off(mut self) -> String {
        self.tell("system_powerdown", json!({}));
        self.ends()
    }

    /// It turns off cleanly. Gives the whole serial text.
    fn ends(self) -> String {
        let serial = self.stops();
        for private in PRIVATE {
            assert!(!serial.contains(private), "the serial line shows what the user wrote:\n{serial}");
        }
        serial
    }

    /// The same, when the serial line holds only names of tests.
    fn stops(mut self) -> String {
        let start = Instant::now();
        let end = loop {
            match self.qemu.try_wait().unwrap() {
                Some(end) => break end,
                None if start.elapsed() > HANGS => panic!("it does not turn off. Serial line:\n{}", self.serial()),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let serial = self.serial();
        assert!(end.success(), "{end}\n{serial}");
        assert!(!serial.contains("(step 4)"), "the disk was not closed:\n{serial}");
        serial
    }

    /// The green Yes button, when it can be pressed.
    fn yes_button(&mut self) -> (usize, usize, usize) {
        let mut place = None;
        self.until("the Yes button", |vm| {
            place = vm.screen().area(YES);
            place.is_some()
        });
        place.unwrap()
    }
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn the_image_starts_and_does_what_the_spec_says() {
    let image = image();
    let before = std::fs::read(Path::new(&image)).unwrap();
    let mut vm = Vm::start("no-disk", None);

    // 1. First there is QEMU's own text, and then the firmware. From the moment our loader starts, the screen is
    // empty, and then our board comes.
    let (mut started, mut other) = (false, 0);
    vm.until("the mascot and the board", |vm| {
        let s = vm.screen();
        // Our own kernel shows the mascot at once, on this dark blue.
        let first = ours() && s.count([14, 24, 38]) > s.dots.len() / 2;
        if s.count(SKY) == 0 && !first && s.dots.iter().any(|d| *d != [0; 3]) {
            other += 1;
            vm.picture(&format!("0-not-ours-{other}"));
            assert!(!started, "something else was on the screen, see 0-not-ours-{other}.png");
        }
        // Our loader begins with the order to clear the screen. This counts for the next picture.
        let serial = vm.serial();
        started = serial.split_once("BdsDxe: starting").is_some_and(|(_, ours)| ours.contains("\x1b[2J"));
        serial.contains("the board is on the screen") && s.count(BODY) > 2000
    });
    vm.picture("1-start");

    // 2. The battery and the storage, with no AI in the image.
    vm.write("How much battery and storage do I have");
    vm.state("Done");
    vm.lamp("a happy mascot", HAPPY);
    vm.picture("2-battery");

    // 3. A small payment asks first. The mouse says yes.
    vm.write("Pay 20 rupees to Test Shop for a pen");
    vm.state("Waiting");
    vm.lamp("an asking mascot", ASKING);
    let (left, right, y) = vm.yes_button();
    vm.picture("3-asks");
    vm.click((left + right) / 2, y);
    vm.state("Done");
    vm.lamp("a happy mascot", HAPPY);
    vm.picture("3-paid");

    // 4. A large payment is blocked without a question.
    vm.write("Pay 90000 rupees to Test Shop for a car");
    vm.state("Failed");
    vm.lamp("a sad mascot", SAD);
    vm.picture("4-blocked");

    // 5. A No keeps the file.
    vm.write("Write a file called note.txt saying buy milk");
    vm.state("Done");
    vm.write("Delete the file note.txt");
    vm.state("Waiting");
    let (_, right, y) = vm.yes_button();
    vm.picture("5-asks");
    vm.click(right + 24, y); // No is next to Yes
    vm.state("Stopped");
    vm.write("Read the file note.txt");
    vm.state("Done");
    vm.picture("5-still-there");

    // 6. The kill switch acts at once and is no task. The payment that only asked before now fails.
    vm.write("Freeze my wallet");
    vm.write("Pay 20 rupees to Test Shop for a pen");
    vm.state("Failed");
    vm.picture("6-frozen");

    // Edge case: a command that needs a planning model says so.
    vm.write("Write a poem about the sea in the style of an old sailor");
    vm.state("Failed");
    vm.picture("7-no-model");

    // 7. The power button.
    let serial = vm.off();
    assert!(serial.contains("audit log: complete"), "{serial}");
    assert!(std::fs::read(&image).unwrap() == before, "the image changed");
    println!("{serial}");
}

/// A network card with a cable. Behind it is the laptop's internet.
const CABLE: [&str; 4] = ["-netdev", "user,id=cable", "-device", "virtio-net-pci,netdev=cable"];

#[test]
#[ignore = "needs QEMU, the image and the internet: scripts\\appliance.ps1 test"]
fn it_goes_online_by_cable() {
    goes_online();
}

fn goes_online() {
    let mut vm = Vm::start_with("online", None, &CABLE);

    // 1. It connects by itself.
    vm.board();
    vm.says("network: connected");
    vm.write("How much battery and storage do I have");
    vm.state("Done");
    vm.picture("1-connected");

    // 2. Real sources from Wikipedia.
    vm.write("Research solar eclipses");
    vm.state("Done");
    vm.picture("2-research");

    // A website: its words, and one of its links.
    vm.write("Go to en.wikipedia.org/wiki/Tea");
    vm.state("Done");
    vm.picture("2-website");
    vm.write("Click Camellia sinensis");
    vm.state("Done");
    vm.picture("2-link");
    // A page on the laptop itself: nothing goes there before the yes.
    let laptop = TcpListener::bind("127.0.0.1:0").unwrap();
    laptop.set_nonblocking(true).unwrap();
    vm.write(&format!("Go to http://10.0.2.2:{}", laptop.local_addr().unwrap().port()));
    vm.state("Waiting");
    vm.picture("2-home");
    assert!(laptop.accept().is_err(), "it asked the laptop before the yes");
    let (_, right, y) = vm.yes_button();
    vm.click(right + 24, y);
    vm.state("Stopped");
    assert!(laptop.accept().is_err(), "it asked the laptop after a no");

    // 7. Private words ask first. No keeps them here.
    vm.write("Research tax rules for asha@example.org");
    vm.state("Waiting");
    let (_, right, y) = vm.yes_button();
    vm.picture("3-asks");
    vm.click(right + 24, y);
    vm.state("Stopped");

    // 3. Without the cable, research says why it fails. Other work goes on.
    vm.tell("set_link", json!({"name": "cable", "up": false}));
    vm.says("network: not connected");
    vm.write("Research the moon");
    vm.state("Failed");
    vm.picture("4-no-cable");
    vm.write("How much battery and storage do I have");
    vm.state("Done");
    vm.picture("5-not-connected");

    // 4. It comes back without a restart.
    vm.tell("set_link", json!({"name": "cable", "up": true}));
    vm.until("the network again", |vm| vm.serial().matches("network: connected").count() == 2);
    vm.write("Research the moon");
    vm.state("Done");
    vm.picture("6-back");
    vm.off();
}

/// A new disk as `scripts/appliance.ps1` makes it. Each test has its own copy.
fn new_disk(name: &str) -> PathBuf {
    let made = std::env::var("MASCOT_DISK").expect("start this with scripts\\appliance.ps1 test");
    let disk = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}.img", own(name)));
    std::fs::copy(made, &disk).unwrap();
    disk
}

/// The first start with this disk, up to the board.
fn set_up(name: &str, disk: &Path) -> Vm {
    let mut vm = Vm::start(name, Some(disk));
    vm.says("disk: New");
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    vm.note_the_code();
    vm
}

/// The number of lines in the log, which must be complete.
fn log_lines(serial: &str) -> usize {
    let (_, rest) = serial.split_once("audit log: complete, ").unwrap_or_else(|| panic!("no complete log:\n{serial}"));
    rest.split(' ').next().unwrap().parse().unwrap()
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn it_remembers_on_an_encrypted_disk() {
    let disk = new_disk("remembers");
    let empty = std::fs::read(&disk).unwrap();

    // 1. The first start asks for a new password. Bad ones change nothing on the disk.
    let mut vm = Vm::start("first-start", Some(&disk));
    vm.says("the password screen is on");
    vm.picture("1-new");
    for (first, second, name) in [("short", "short", "2-too-short"), (PASSWORD, "three red bus", "3-not-the-same")] {
        vm.write(first);
        vm.write(second);
        std::thread::sleep(Duration::from_millis(500)); // the second time it is sad already
        vm.lamp("a sad mascot", SAD);
        vm.picture(name);
        // The short password is still in the first box.
        if first == "short" {
            for _ in 0..5 {
                vm.tell("send-key", json!({"keys": [{"type": "qcode", "data": "backspace"}], "hold-time": 20}));
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    }
    assert!(!vm.serial().contains("the board"), "{}", vm.serial());
    assert!(std::fs::read(&disk).unwrap() == empty, "the disk changed before there was a password");

    // 2. Then the board comes, and the work is saved.
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    let code = vm.note_the_code();
    vm.picture("4-board");
    vm.write("Write a file called note.txt saying buy milk");
    vm.state("Done");
    vm.write("Pay 20 rupees to Test Shop for a pen");
    vm.state("Waiting");
    let (_, right, y) = vm.yes_button();
    vm.click(right + 24, y);
    vm.state("Stopped");
    vm.write("Freeze my wallet");
    std::thread::sleep(Duration::from_millis(500)); // it is no task, so there is no news to wait for
    let lines = log_lines(&vm.off());

    // 5. Nothing can be read from outside.
    // Most of the disk was never used. Without those zeros the search is fast.
    let raw = std::fs::read(&disk).unwrap();
    let used: Vec<_> = raw.chunks(4096).filter(|b| **b != [0; 4096]).flatten().copied().collect();
    // Linux also writes much about the disk itself.
    assert!(used.len() > if ours() { 1 << 16 } else { 1 << 20 }, "{}", used.len());
    for word in PRIVATE.iter().chain(&["Mascot", "audit", "lost+found", "Freeze", "hash", &code, &code.replace('-', "")]) {
        assert!(!used.windows(word.len()).any(|w| w == word.as_bytes()), "\"{word}\" can be read on the disk");
    }

    // 3. The next start asks for it. A wrong one is refused.
    let mut vm = Vm::start("next-start", Some(&disk));
    vm.says("the password screen is on");
    vm.picture("1-asks");
    vm.write("three blue buses");
    vm.says("disk: wrong");
    vm.lamp("a sad mascot", SAD);
    vm.picture("2-wrong");
    assert!(!vm.serial().contains("the board"), "{}", vm.serial());

    // 4. Everything is still there.
    vm.write(PASSWORD);
    vm.board();
    vm.write("Read the file note.txt");
    vm.state("Done");
    vm.picture("3-still-there");
    vm.write("Pay 20 rupees to Test Shop for a pen");
    vm.state("Failed");
    vm.picture("4-still-frozen");
    let serial = vm.off();
    assert!(log_lines(&serial) > lines, "the log began anew:\n{serial}");
    std::fs::remove_file(disk).unwrap();
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_forgotten_password_is_not_the_end() {
    let disk = new_disk("forgotten");
    // 1. The code comes after the first password.
    let mut vm = Vm::start("forgotten-1", Some(&disk));
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    let code = vm.note_the_code();
    vm.write("Write a file called note.txt saying buy milk");
    vm.state("Done");
    vm.off();

    // Edge case: turning off in the middle changes nothing.
    let before = std::fs::read(&disk).unwrap()[..512].to_vec();
    let mut vm = Vm::start("forgotten-2", Some(&disk));
    vm.says("the password screen is on");
    vm.write(&code);
    vm.says("disk: choose");
    std::thread::sleep(Duration::from_millis(500));
    vm.write("five green cars");
    vm.write("five green cars");
    vm.says("disk: code");
    vm.off();
    assert!(std::fs::read(&disk).unwrap()[..512] == before);

    // 2. The code opens it, typed by hand in small letters. Then there is a new password.
    let mut vm = Vm::start("forgotten-3", Some(&disk));
    vm.says("the password screen is on");
    vm.write(&code.to_lowercase().replace('-', ""));
    vm.says("disk: choose");
    std::thread::sleep(Duration::from_millis(500));
    vm.picture("1-choose");
    vm.write("five green cars");
    vm.write("five green cars");
    let second = vm.note_the_code();
    assert_ne!(code, second);
    vm.write("Read the file note.txt");
    vm.state("Done");
    vm.off();

    // 3. What was used before is worth nothing now.
    let mut vm = Vm::start("forgotten-4", Some(&disk));
    vm.says("the password screen is on");
    for (n, old) in [PASSWORD, &code].into_iter().enumerate() {
        vm.write(old);
        vm.until("a no to the old one", |vm| vm.serial().matches("disk: wrong").count() == n + 1);
    }
    // 4. A change without need, with the keyboard only: the password, the second small box, the button.
    std::thread::sleep(Duration::from_millis(500));
    vm.press("five green cars\t\t ");
    vm.picture("2-change");
    vm.press("\t ");
    vm.says("disk: choose");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    let third = vm.note_the_code();
    assert!(third != second && third != code);
    vm.off();
    let mut vm = Vm::start("forgotten-5", Some(&disk));
    vm.unlock();
    vm.off();
    std::fs::remove_file(disk).unwrap();
}

/// Presses the sleep key and makes sure that the computer sleeps.
fn sleep(vm: &mut Vm) {
    let before = vm.serial().matches("sleeping").count();
    vm.tell("send-key", json!({"keys": [{"type": "qcode", "data": "sleep"}]}));
    vm.until("sleep", |vm| vm.serial().matches("sleeping").count() == before + 1);
    // It says so a moment before it really sleeps, and on a busy computer this moment is long. A
    // computer that is awake draws the arrow of the mouse at the new place, each time.
    let mut place = 3000 + 2000 * before;
    vm.until("a picture that stays", |vm| {
        let still = vm.screen().dots;
        place += 900;
        let to = |axis, value| json!({"type": "abs", "data": {"axis": axis, "value": value}});
        vm.tell("input-send-event", json!({"events": [to("x", place), to("y", 3000)]}));
        std::thread::sleep(Duration::from_secs(2));
        vm.screen().dots == still
    });
    assert_eq!(vm.serial().matches("awake").count(), before, "{}", vm.serial());
}

fn wakes(vm: &mut Vm) {
    vm.until("it wakes", |vm| vm.serial().matches("awake").count() == vm.serial().matches("sleeping").count());
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn it_sleeps_and_asks_for_the_password() {
    let disk = new_disk("sleep");
    let mut vm = Vm::start_with("sleep", Some(&disk), &CABLE);
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    let code = vm.note_the_code();
    vm.says("network: connected");
    vm.write("Write a file called note.txt saying buy milk");
    vm.state("Done");

    // 3. A key wakes it and is not a part of the password. What is not sent yet stays.
    vm.press("Read the file ");
    std::thread::sleep(Duration::from_millis(300));
    sleep(&mut vm);
    vm.picture("1-sleeps");
    vm.press(" ");
    wakes(&mut vm);
    // 4. There is no board before the right password.
    let boards = |vm: &mut Vm| vm.serial().matches("the board is on the screen").count();
    vm.write("three red cars");
    vm.says("disk: wrong");
    assert_eq!(boards(&mut vm), 1);
    vm.picture("2-asks");
    vm.write(PASSWORD);
    vm.until("the board again", |vm| boards(vm) == 2);
    vm.write("note.txt");
    vm.state("Done");
    vm.picture("3-back");
    // 5. The network, too.
    vm.until("the network again", |vm| vm.serial().matches("network: connected").count() == 2);

    // The power button wakes it, and does not turn it off. The code opens it, too.
    sleep(&mut vm);
    vm.tell("system_powerdown", json!({}));
    wakes(&mut vm);
    vm.write(&code);
    vm.says("disk: choose");
    std::thread::sleep(Duration::from_millis(500));
    vm.write("five green cars");
    vm.write("five green cars");
    vm.until("a new code", |vm| vm.serial().matches("disk: code").count() == 2);
    std::thread::sleep(Duration::from_millis(500));
    vm.picture("4-code");
    // Turning off here keeps the old password, and the disk is closed well.
    let serial = vm.off();
    assert!(serial.contains("audit log: complete"), "{serial}");
    let mut vm = Vm::start("sleep-2", Some(&disk));
    vm.unlock();
    vm.write("Read the file note.txt");
    vm.state("Done");
    vm.off();
    std::fs::remove_file(disk).unwrap();
}

/// A make-believe battery in the kernel's own language for such things (ACPI). Each look at it
/// takes 2 of the 100 parts that it can hold.
fn battery(name: &str, full: u8) -> PathBuf {
    // A list, a method or a device begins with its length, and that counts itself.
    let long = |mut body: Vec<u8>| {
        let n = body.len() + 1;
        let head = if n < 64 { vec![n as u8] } else { vec![0x40 | ((n + 1) & 15) as u8, ((n + 1) >> 4) as u8] };
        body.splice(0..0, head);
        body
    };
    let join = |parts: &[&[u8]]| parts.concat();
    let number = |n: u32| join(&[&[0x0C], &n.to_le_bytes()]);
    let named = |name: &[u8], value: &[u8]| join(&[&[0x08], name, value]);
    let device = |name: &[u8], body: &[u8]| join(&[&[0x5B, 0x82], &long(join(&[name, body]))]);

    let facts: Vec<u8> = [0, 100, 100, 1, 12_000, 10, 3, 1, 1].iter().flat_map(|n| number(*n)).chain([0x0D, 0, 0x0D, 0, 0x0D, 0, 0x0D, 0]).collect();
    let facts = join(&[&[0x12], &long(join(&[&[13], &facts]))]);
    let state: Vec<u8> = [1, 10, 0, 12_000].iter().flat_map(|n| number(*n)).collect();
    let state = join(&[&[0x12], &long(join(&[&[4], &state]))]);
    let less = join(&[&[0xA0], &long(b"\x94LEFT\x0A\x02\x74LEFT\x0A\x02LEFT".to_vec())]);
    let look = join(&[b"_BST\x08", &less, b"\x70", &state, b"\x60\x70LEFT\x88\x60\x0A\x02\0\xA4\x60"]);
    let bat = join(&[
        &named(b"_HID", &[0x0C, 0x41, 0xD0, 0x0C, 0x0A]),
        &named(b"_STA", &[0x0A, 0x1F]),
        &named(b"LEFT", &number(full.into())),
        &named(b"_BIF", &facts),
        &[0x14],
        &long(look),
    ]);
    let code = join(&[&[0x10], &long(join(&[b"\x5C_SB_", &device(b"BAT0", &bat)]))]);

    let mut table = join(&[b"SSDT", &(36 + code.len() as u32).to_le_bytes(), &[2, 0], b"MASCOTBATTERY ", &1u32.to_le_bytes(), b"MASC", &1u32.to_le_bytes(), &code]);
    table[9] = table.iter().fold(0u8, |sum, b| sum.wrapping_sub(*b));
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.aml"));
    std::fs::write(&file, table).unwrap();
    file
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn an_empty_battery_turns_it_off_cleanly() {
    let file = battery(&own("battery"), 20).display().to_string();
    // For QEMU a ":" is the end of a name here, so the letter of the drive goes.
    let file = format!("file={}", file.split_once(':').map_or(&*file, |(_, path)| path));
    let mut vm = Vm::start_with("battery", None, &["-acpitable", &file]);
    // 1. How full it is.
    vm.board();
    vm.write("How much battery and storage do I have");
    vm.state("Done");
    vm.picture("1-battery");
    // 2. First a warning, then it turns off by itself.
    vm.says("battery: low");
    std::thread::sleep(Duration::from_millis(500));
    vm.picture("2-low");
    vm.says("battery: empty");
    // A lid or a sleep key right after that does not stop it.
    vm.tell("send-key", json!({"keys": [{"type": "qcode", "data": "sleep"}]}));
    let serial = vm.ends();
    assert!(serial.contains("audit log: complete") && !serial.contains("sleeping"), "{serial}");
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_power_cut_loses_nothing() {
    let disk = new_disk("power-cut");
    let mark = std::fs::read(&disk).unwrap()[..512].to_vec();
    // As large as the real one, so the file system has several groups. The script sets this flag, too.
    assert!(Command::new("fsutil").args(["sparse", "setflag"]).arg(&disk).status().unwrap().success());
    std::fs::OpenOptions::new().write(true).open(&disk).unwrap().set_len(1 << 30).unwrap();
    // The power goes just before the very last step of the setup: the keys are not there yet.
    drop(set_up("cut-in-setup", &disk));
    std::fs::OpenOptions::new().write(true).open(&disk).unwrap().write_all(&mark).unwrap();

    // 6. The setup starts again. Then the power goes right after the work is done.
    let mut vm = set_up("cut-after-work", &disk);
    vm.write("Write a file called note.txt saying buy milk");
    vm.state("Done");
    drop(vm);
    let mut vm = Vm::start("after-the-cut", Some(&disk));
    vm.unlock();
    vm.write("Read the file note.txt");
    vm.state("Done");
    log_lines(&vm.off());
    std::fs::remove_file(disk).unwrap();
}

/// The power button works on the password screen, too.
#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_damaged_disk_is_not_set_up_anew() {
    let disk = new_disk("damaged");
    set_up("before-the-damage", &disk).off();

    // Turning off while the disk is being opened works.
    let mut vm = Vm::start("off-while-opening", Some(&disk));
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.off();

    let mut raw = std::fs::read(&disk).unwrap();
    // The first blocks with a list of all others.
    raw[if ours() { 4096 } else { 2048 * 512 }..][..8192].fill(0);
    std::fs::write(&disk, &raw).unwrap();
    let mut vm = Vm::start("damaged", Some(&disk));
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.says("disk: The kernel can't read it");
    vm.lamp("a sad mascot", SAD);
    vm.picture("1-says-so");
    let serial = vm.off();
    assert!(!serial.contains("the board"), "{serial}");
    assert!(std::fs::read(&disk).unwrap() == raw, "the damaged disk was changed");
    std::fs::remove_file(disk).unwrap();
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_disk_that_is_not_ours_is_never_changed() {
    // 7. An empty one, and one that belongs to somebody else.
    for (name, first) in [("empty", &b""[..]), ("foreign", b"somebody else's data")] {
        let disk = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}.img", own(name)));
        let mut raw = vec![0; 64 << 20];
        raw[..first.len()].copy_from_slice(first);
        std::fs::write(&disk, &raw).unwrap();
        let mut vm = Vm::start(name, Some(&disk));
        vm.board();
        vm.picture("1-start");
        let serial = vm.off();
        assert!(!serial.contains("disk:") && !serial.contains("password"), "{serial}");
        assert!(std::fs::read(&disk).unwrap() == raw, "the {name} disk was changed");
        std::fs::remove_file(disk).unwrap();
    }
}

/// The appliance's own disk as a normal file that it can change, as on a real computer.
struct Installed(PathBuf);

impl Installed {
    fn new(name: &str) -> Installed {
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-system.img", own(name)));
        std::fs::copy(image(), &file).unwrap();
        Installed(file)
    }

    /// As our image builder made it until 24 December 2026, with places of 128 MB.
    fn small(name: &str, system: &Path) -> Installed {
        let mut image = std::fs::File::open(image()).unwrap();
        let mut first = [0; 512];
        image.read_exact(&mut first).unwrap();
        let start = os_update::places(&first).unwrap()[0].start as u32;
        let size: u32 = (128 << 20) / 512;
        first[474..478].copy_from_slice(&size.to_le_bytes());
        first[486..490].copy_from_slice(&(start + size).to_le_bytes());
        first[490..494].copy_from_slice(&size.to_le_bytes());
        let mut all = vec![0; start as usize * 512];
        image.seek(SeekFrom::Start(0)).unwrap();
        image.read_exact(&mut all).unwrap();
        all[..512].copy_from_slice(&first);
        all.extend(std::fs::read(system).unwrap());
        all.resize((start + 2 * size) as usize * 512, 0);
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-system.img", own(name)));
        std::fs::write(&file, all).unwrap();
        Installed(file)
    }

    fn start(&self, name: &str, disk: Option<&Path>, updates: &[&Path]) -> Vm {
        let (image, line) = (std::env::var("MASCOT_IMAGE").unwrap(), qemu());
        let line = line.replace(&format!("readonly=on,file={image}"), &format!("file={}", self.0.display()));
        assert!(line.contains(&*self.0.to_string_lossy()), "{line}");
        let more: Vec<_> = updates.iter().flat_map(|u| ["-drive".into(), format!("if=virtio,format=raw,readonly=on,file={}", u.display())]).collect();
        Vm::start_line(&line, &own(name), disk, &more.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// Some bytes of one place.
    fn read(&self, place: usize, at: u64) -> [u8; 512] {
        let mut out = [0; 512];
        let mut file = std::fs::File::open(&self.0).unwrap();
        file.read_exact(&mut out).unwrap();
        let start = os_update::places(&out).unwrap()[place].start * 512;
        file.seek(SeekFrom::Start(start + at)).unwrap();
        file.read_exact(&mut out).unwrap();
        out
    }

    fn damage(&self, place: usize, at: u64) {
        let mut first = [0; 512];
        let mut file = std::fs::OpenOptions::new().read(true).write(true).open(&self.0).unwrap();
        file.read_exact(&mut first).unwrap();
        let other = !self.read(place, at)[0];
        file.seek(SeekFrom::Start(os_update::places(&first).unwrap()[place].start * 512 + at)).unwrap();
        file.write_all(&[other]).unwrap();
    }
}

/// All of a system disk but the partition with the loader: there, QEMU's firmware keeps a file "NvVars".
fn places(file: &Path) -> Vec<u8> {
    let mut all = std::fs::read(file).unwrap();
    all.split_off(os_update::places(all.first_chunk().unwrap()).unwrap()[0].start as usize * 512)
}

fn update(name: &str) -> PathBuf {
    Path::new(&image()).with_file_name(own(name))
}

/// The version that runs now.
fn version(serial: &str) -> u32 {
    let (_, rest) = serial.split_once("version: ").unwrap_or_else(|| panic!("no version:\n{serial}"));
    rest.split_whitespace().next().unwrap().parse().unwrap()
}

/// Waits for the question on the board, says yes, and waits until the new system is in.
fn say_yes(vm: &mut Vm) {
    vm.says("update: there is");
    let mut place = None;
    vm.until("the button for the new version", |vm| {
        // The box around it has a thin line in the same blue, and the mascot is further down.
        let mut s = vm.screen();
        s.dots = s.dots[s.width * 40..s.dots.len() / 4].to_vec();
        place = s.area(BODY);
        place.is_some()
    });
    let (left, _, y) = place.unwrap();
    vm.picture("update");
    vm.click(left + 60, y + 40);
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_newer_version_comes_in_after_a_yes() {
    let (system, disk, newer) = (Installed::new("newer"), new_disk("newer"), update("newer.update"));
    let mut vm = system.start("newer", Some(&disk), &[]);
    vm.says("disk: New");
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    vm.note_the_code();
    vm.write("Remember that buy milk");
    vm.state("Done");
    vm.until("the mark that it works", |_| Tries::read(&system.read(0, 512)).good);
    let old = version(&vm.off());

    // 1. It asks, and nothing changes without a yes.
    let mut vm = system.start("newer", Some(&disk), &[&newer]);
    vm.unlock();
    vm.says("update: there is");
    assert_eq!(system.read(1, 0), [0; 512]);
    // 2. After the yes it puts the new one in and starts again. The log is complete.
    say_yes(&mut vm);
    let serial = vm.ends();
    assert!(serial.contains("update: it is in") && serial.contains("starting again"), "{serial}");
    let lines = log_lines(&serial);

    // The new one runs, the data is there, and there is nothing newer.
    let mut vm = system.start("newer", Some(&disk), &[&newer]);
    vm.unlock();
    vm.says("update: refused, it is not newer");
    vm.until("the mark that it works", |_| Tries::read(&system.read(1, 512)).good);
    let serial = vm.off();
    assert!(version(&serial) > old && log_lines(&serial) >= lines, "{serial}");

    // 5. Somebody changes one byte of it, so the old one starts.
    system.damage(1, 5_000_000);
    let mut vm = system.start("newer", Some(&disk), &[]);
    vm.unlock();
    assert_eq!(version(&vm.off()), old);
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_version_that_is_too_large_for_an_old_disk_is_refused() {
    let (system, disk, large) = (Installed::small("small", &update("newer.update")), new_disk("small"), update("large.update"));
    assert!(std::fs::metadata(&large).unwrap().len() > 128 << 20, "it must not fit");
    let before = places(&system.0);

    // 7. This version is new and the disk is old. It runs, and it is marked as good.
    let mut vm = system.start("small", Some(&disk), &[&large]);
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    vm.note_the_code();
    vm.write("Remember that buy milk");
    vm.state("Done");
    vm.until("the mark that it works", |_| Tries::read(&system.read(0, 512)).good);
    // 6. The large one is refused, in plain words and without a question.
    vm.says("update: refused, it is too large for this disk");
    vm.picture("too-large");
    let serial = vm.off();
    assert!(!serial.contains("update: there is") && !serial.contains("no place"), "{serial}");
    let mut after = places(&system.0);
    after[512..1024].copy_from_slice(&before[512..1024]);
    assert!(after == before, "something was written beside the mark");
    let lines = log_lines(&serial);

    // The documented way out: a new system disk, and the same disk with the user's data.
    let system = Installed::new("small");
    let mut vm = system.start("small", Some(&disk), &[]);
    vm.unlock();
    assert!(log_lines(&vm.off()) >= lines);
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn a_bad_new_version_does_no_harm() {
    let (system, newer, broken) = (Installed::new("bad"), update("newer.update"), update("broken.update"));
    // 3. Not signed by us, damaged, or old: no question.
    let changed = |name: &str, at: usize| {
        let mut bytes = std::fs::read(&newer).unwrap();
        bytes[at] ^= 1;
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(own(name));
        std::fs::write(&file, bytes).unwrap();
        file
    };
    let (foreign, damaged) = (changed("foreign.update", 16), changed("damaged.update", 9_000_000));
    let mut vm = system.start("bad", None, &[&foreign, &damaged]);
    vm.board();
    vm.says("update: refused, nobody we trust made it");
    vm.says("update: refused, it is damaged");
    let serial = vm.off();
    assert!(!serial.contains("update: there is"), "{serial}");
    let old = version(&serial);

    // 4. The power goes away while the new one is written.
    let mut vm = system.start("bad", None, &[&newer]);
    vm.board();
    say_yes(&mut vm);
    vm.until("the first bytes", |_| system.read(1, 4096) != [0; 512]);
    drop(vm);
    let mut vm = system.start("bad", None, &[]);
    vm.board();
    let now = version(&vm.off());
    assert!(now >= old);

    // 5. One of ours that does not start. After three tries the one of before comes back.
    let mut vm = system.start("bad", None, &[&broken]);
    vm.board();
    say_yes(&mut vm);
    vm.ends();
    for _ in 0..3 {
        let mut vm = system.start("bad", None, &[]);
        vm.says(if ours() { "FAULT: " } else { "Kernel panic" });
    }
    let mut vm = system.start("bad", None, &[&broken]);
    vm.board();
    vm.says("update: refused, it did not work before");
    let serial = vm.off();
    assert_eq!(version(&serial), now);
    assert!(!serial.contains("update: there is"), "{serial}");
}

#[test]
#[ignore = "needs QEMU and the image: scripts\\appliance.ps1 test"]
fn it_hears_what_somebody_says_and_answers_aloud() {
    // QEMU plays a file in place of the microphone, and then silence.
    let talk = std::fs::read(std::env::var("MASCOT_TALK").expect("start this with scripts\\appliance.ps1 test")).unwrap();
    let start = talk.windows(4).position(|w| w == b"data").unwrap() + 8;
    let sound = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(if ours() { "talk-ours.raw" } else { "talk.raw" });
    // With a second of silence at the end: some sound is still on its way when the file is over.
    std::fs::write(&sound, [&talk[start..], &vec![0; 96_000]].concat()).unwrap();
    // What the speaker says goes into this file. The script gives it to our ears afterwards. The speaker is
    // a card of its own, with QEMU's own recorder: the one that plays the file above stops for ever when
    // Windows refuses to write once.
    let mut speaker = PathBuf::from(std::env::var("MASCOT_SPEAKER").unwrap());
    if ours() {
        speaker.set_extension("ours.wav");
    }
    let _ = std::fs::remove_file(&speaker);
    // SAFETY: the other tests do not look at these two.
    unsafe {
        std::env::set_var("SDL_AUDIODRIVER", "disk");
        std::env::set_var("SDL_DISKAUDIOFILEIN", &sound);
    }
    let mouth = format!("wav,id=mouth,path={},out.frequency=48000,out.channels=2,out.format=s16", speaker.display());
    let ear = "sdl,id=ear,in.frequency=48000,in.channels=1,in.format=s16";
    let mut vm = Vm::start_with("hears", None, &["-audiodev", &mouth, "-device", "virtio-sound-pci,audiodev=mouth,streams=1", "-audiodev", ear, "-device", "virtio-sound-pci,audiodev=ear"]);
    vm.board();
    // The answer to a typed request stays silent. QEMU makes the file when something plays. At first it
    // has only its head.
    const HEAD: u64 = 44;
    let played = || std::fs::metadata(&speaker).map_or(0, |m| m.len().saturating_sub(HEAD));
    vm.write("How much battery and storage do I have");
    vm.state("Done");
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(played(), 0, "it speaks although nobody asked aloud");
    let button = (700, 753);
    // Where something blue begins at the bottom: the bar that shows the sound, or the Send button.
    let blue = |vm: &mut Vm| {
        let mut s = vm.screen();
        s.dots.drain(..s.width * 740);
        s.area(BODY).map(|a| a.0)
    };
    vm.hold(button, true);
    // While QEMU reads the file, nobody can give it another name. So this does not depend on a clock: on a
    // busy computer, all takes longer.
    let is_free = || std::fs::rename(&sound, sound.with_extension("over")).is_ok();
    let begin = Instant::now();
    while std::fs::OpenOptions::new().write(true).open(&sound).is_ok() {
        assert!(begin.elapsed() < vm.patience, "nobody listens. Serial line:\n{}", vm.serial());
        std::thread::sleep(Duration::from_millis(20));
    }
    vm.picture("1-talking");
    vm.until("the end of the sound", |_| is_free());
    vm.hold(button, false);
    let start = Instant::now();
    // The words are in the box, and nothing runs before the user sends them.
    vm.until("the words in the box", |vm| blue(vm).is_some_and(|left| left > 1100));
    println!("the words came after {:?}", start.elapsed());
    vm.picture("2-heard");
    let serial = vm.serial();
    assert!(!serial.contains("task 2") && !serial.contains("storage"), "{serial}");
    if ours() {
        let (_, after) = serial.split_once("the microphone is on").expect(&serial);
        assert!(after.contains("the microphone is off"), "{serial}");
    }
    vm.write("");
    vm.state("Done");
    let start = Instant::now();
    vm.picture("3-done");
    vm.until("the voice", |_| played() > 0);
    println!("the voice came after {:?}", start.elapsed());
    std::thread::sleep(Duration::from_secs(25)); // no answer is longer
    let serial = vm.serial();
    assert!(!serial.contains("storage") && !serial.contains("Storage"), "{serial}");
    vm.off();
}

#[test]
#[ignore = "needs QEMU, the image and the planning model: scripts\\appliance.ps1 test"]
fn it_plans_inside_the_virtual_machine() {
    let more = std::env::var("MASCOT_THINKING").expect("start this with scripts\\appliance.ps1 test");
    // There is no network card, so no word can leave.
    let mut vm = Vm::start_with("plans", None, &more.lines().collect::<Vec<_>>());
    vm.board();
    // A clear command does not wait for the model.
    vm.write("How much battery and storage do I have");
    vm.state("Done");

    // 1. A free request becomes a step, and the step is done.
    vm.write("could you jot down a few words about tea in a file called tea.txt");
    vm.state("Done");
    vm.picture("1-planned");
    vm.write("Read the file tea.txt");
    vm.state("Done");
    vm.picture("1-written");
    vm.write("put a shopping list with milk and bread into shop.txt and then show me all my files");
    vm.state("Done");
    vm.picture("1-two-steps");
    vm.write("Read the file shop.txt");
    vm.state("Done");

    // 2. The model can only suggest to delete something. No keeps the file, and yes does not.
    let please = "i no longer need tea.txt so get rid of it for me";
    vm.write(please);
    vm.state("Waiting");
    vm.picture("2-asks");
    let (_, right, y) = vm.yes_button();
    vm.click(right + 24, y);
    vm.state("Stopped");
    vm.write("Read the file tea.txt");
    vm.state("Done");
    vm.write(please);
    vm.state("Waiting");
    let (left, right, y) = vm.yes_button();
    vm.click((left + right) / 2, y);
    vm.state("Done");
    vm.write("Read the file tea.txt");
    vm.state("Failed");

    // A question, answered by the model.
    vm.write("what is the capital of Japan");
    vm.state("Done");
    vm.picture("3-question");

    // 5. "Stop" ends the work of the model, and the next request is done.
    vm.write("write a very long story about a dragon and a castle into dragon.txt");
    vm.write("stop");
    vm.state("Stopped");
    vm.write("which files are here at the moment");
    vm.state("Done");
    vm.picture("5-after-stop");
    let serial = vm.off();
    assert!(serial.contains("model: ready"), "{serial}");
    for private in ["tea.txt", "dragon", "Japan", "shop.txt"] {
        assert!(!serial.contains(private), "the serial line shows what the user wrote:\n{serial}");
    }
}

#[test]
#[ignore = "needs QEMU, the image and the planning model: scripts\\appliance.ps1 test"]
fn a_model_that_can_not_be_used_is_no_harm() {
    let real = std::env::var("MASCOT_MODEL").expect("start this with scripts\\appliance.ps1 test");
    let damaged = Path::new(env!("CARGO_TARGET_TMPDIR")).join("damaged.gguf");
    std::fs::write(&damaged, [&b"GGUF"[..], &[0; 1 << 20]].concat()).unwrap();
    // This machine has 1 GB of memory, and the model alone is larger.
    for (name, model, why) in [("damaged-model", &*damaged.to_string_lossy(), "its file is damaged"), ("little-memory", &*real, "too little free memory")] {
        let mut vm = Vm::start_with(name, None, &["-drive", &format!("if=virtio,format=raw,readonly=on,file={model}")]);
        vm.board();
        vm.says(why);
        vm.write("could you jot down a few words about tea in a file called tea.txt");
        vm.state("Failed");
        vm.picture("says-why");
        vm.write("How much battery and storage do I have");
        vm.state("Done");
        vm.off();
    }
}
