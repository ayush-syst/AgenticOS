//! The acceptance tests of Phase 1, milestones 1 to 4 (SPEC.md): the real image in QEMU, used like a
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

const PASSWORD: &str = "three red buses";
/// Words that must not come out of the machine: the password, and what the user writes.
const PRIVATE: [&str; 5] = [PASSWORD, "Test Shop", "note.txt", "buy milk", "wallet"];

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
    /// `MASCOT_QEMU` holds the program and its options, one per line. `name` is for the pictures.
    fn start(name: &str, disk: Option<&Path>) -> Vm {
        Vm::start_with(name, disk, &[])
    }

    fn start_with(name: &str, disk: Option<&Path>, more: &[&str]) -> Vm {
        let line = std::env::var("MASCOT_QEMU").expect("start this with scripts\\appliance.ps1 test");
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
        // A QEMU that hangs is a failure, and not an endless test.
        stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let pictures = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("boot").join(name);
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
                c => c.to_ascii_lowercase().to_string(),
            };
            let shift = (c.is_ascii_uppercase() || c == '@').then_some("shift");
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
        let mut place = None;
        self.until("the page with the code", |vm| {
            // The mascot on the left has the same blue.
            let mut s = vm.screen();
            let half = s.width / 2;
            s.dots = s.dots.chunks_exact(s.width).flat_map(|row| &row[half..]).copied().collect();
            s.width = half;
            place = s.area(BODY).map(|(left, right, y)| (half + (left + right) / 2, y));
            place.is_some()
        });
        self.picture("code");
        let code = self.code();
        assert!(!self.serial().contains("the board") && !self.serial().contains(&code[..5]), "{}", self.serial());
        let (x, y) = place.unwrap();
        self.click(x, y);
        self.board();
        code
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
        let start = Instant::now();
        let end = loop {
            match self.qemu.try_wait().unwrap() {
                Some(end) => break end,
                None if start.elapsed().as_secs() > 60 => panic!("it does not turn off. Serial line:\n{}", self.serial()),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let serial = self.serial();
        assert!(end.success(), "{end}\n{serial}");
        assert!(!serial.contains("(step 4)"), "the disk was not closed:\n{serial}");
        for private in PRIVATE {
            assert!(!serial.contains(private), "the serial line shows what the user wrote:\n{serial}");
        }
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
    let image = std::env::var("MASCOT_IMAGE").expect("start this with scripts\\appliance.ps1 test");
    let before = std::fs::read(Path::new(&image)).unwrap();
    let mut vm = Vm::start("no-disk", None);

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
    let disk = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.img"));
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
    assert!(used.len() > 1 << 20, "{}", used.len());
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
    raw[2048 * 512..][..8192].fill(0);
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
        let disk = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.img"));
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
