//! The acceptance tests of Phase 1, milestone 1 (SPEC.md): the real image in QEMU, used like a
//! person does: with a keyboard, a mouse, a screen and a power button. The serial line only says
//! how each task ends. `scripts/appliance.ps1 test` runs this.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Color = [u8; 3];
const SKY: Color = [0xdf, 0xea, 0xf4];
const BODY: Color = [0x2b, 0x5d, 0x8c];
const YES: Color = [0x1d, 0x7a, 0x4b];
/// The colours of the mascot's lamp.
const ASKING: Color = [0xff, 0xb8, 0x2e];
const HAPPY: Color = [0x57, 0xd9, 0x8a];
const SAD: Color = [0xe8, 0x5d, 0x4a];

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

struct Vm {
    qemu: Child,
    commands: BufReader<TcpStream>,
    serial: Arc<Mutex<String>>,
    pictures: PathBuf,
    /// How much of the serial text the test has used.
    read: usize,
}

impl Drop for Vm {
    fn drop(&mut self) {
        let _ = self.qemu.kill();
        let _ = self.qemu.wait();
    }
}

impl Vm {
    /// `MASCOT_QEMU` holds the program and its options, one per line.
    fn start() -> Vm {
        let line = std::env::var("MASCOT_QEMU").expect("start this with scripts\\appliance.ps1 test");
        let mut args = line.lines();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut qemu = Command::new(args.next().unwrap())
            .args(args)
            .args(["-display", "none", "-serial", "stdio", "-qmp", &format!("tcp:127.0.0.1:{port},server=on,wait=off")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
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
                Err(e) if start.elapsed().as_secs() > 20 => panic!("QEMU does not answer: {e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let pictures = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("boot");
        std::fs::create_dir_all(&pictures).unwrap();
        let mut vm = Vm { qemu, commands: BufReader::new(stream), serial, pictures, read: 0 };
        vm.tell("qmp_capabilities", json!({}));
        vm
    }

    fn tell(&mut self, what: &str, how: Value) {
        writeln!(self.commands.get_mut(), "{}", json!({"execute": what, "arguments": how})).unwrap();
        loop {
            let mut line = String::new();
            assert!(self.commands.read_line(&mut line).unwrap() > 0, "QEMU ended. Serial line:\n{}", self.serial());
            let v: Value = serde_json::from_str(&line).unwrap();
            assert!(v.get("error").is_none(), "{what}: {line}");
            if v.get("return").is_some() {
                return;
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
            if start.elapsed() > Duration::from_secs(40) {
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
            let Some((_, state)) = line.trim().strip_prefix("task ").and_then(|l| l.split_once(": ")) else { return false };
            got = state.into();
            state != "Running"
        });
        assert_eq!(got, wanted, "Serial line:\n{}", self.serial());
    }

    fn write(&mut self, text: &str) {
        for c in text.chars().chain(['\n']) {
            let name = match c {
                ' ' => "spc".into(),
                '.' => "dot".into(),
                '\n' => "ret".into(),
                c => c.to_ascii_lowercase().to_string(),
            };
            let shift = c.is_ascii_uppercase().then_some("shift");
            let keys: Vec<_> = shift.into_iter().chain([&*name]).map(|k| json!({"type": "qcode", "data": k})).collect();
            self.tell("send-key", json!({"keys": keys, "hold-time": 20}));
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn click(&mut self, x: usize, y: usize) {
        let s = self.screen();
        let place = |at: usize, all: usize| at * 0x7fff / all;
        let moves = [("x", place(x, s.width)), ("y", place(y, s.dots.len() / s.width))];
        let events: Vec<_> = moves.iter().map(|(axis, value)| json!({"type": "abs", "data": {"axis": axis, "value": value}})).collect();
        self.tell("input-send-event", json!({"events": events}));
        for down in [true, false] {
            std::thread::sleep(Duration::from_millis(150));
            self.tell("input-send-event", json!({"events": [{"type": "btn", "data": {"button": "left", "down": down}}]}));
        }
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
    let image = std::env::var("MASCOT_IMAGE").expect("start this with scripts\\appliance.ps1 test");
    let before = std::fs::read(Path::new(&image)).unwrap();
    let mut vm = Vm::start();

    // 1. First there is QEMU's own text, and then the firmware. From the moment our loader starts, the screen is
    // empty, and then our board comes.
    let (mut started, mut other) = (false, 0);
    vm.until("the mascot and the board", |vm| {
        let s = vm.screen();
        if s.count(SKY) == 0 && s.dots.iter().any(|d| *d != [0; 3]) {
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
    vm.tell("system_powerdown", json!({}));
    let start = Instant::now();
    let end = loop {
        match vm.qemu.try_wait().unwrap() {
            Some(end) => break end,
            None if start.elapsed().as_secs() > 60 => panic!("it does not turn off. Serial line:\n{}", vm.serial()),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let serial = vm.serial();
    assert!(end.success() && serial.contains("audit log: complete"), "{end}\n{serial}");
    for private in ["Test Shop", "note.txt", "milk"] {
        assert!(!serial.contains(private), "the serial line shows what the user wrote:\n{serial}");
    }
    assert!(std::fs::read(&image).unwrap() == before, "the image changed");
    println!("{serial}");
}
