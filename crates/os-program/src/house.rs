//! Keeps the house: asks for the password, starts the window and the agent's service, starts each one
//! again after a mistake, and ends all in the right order. On Linux, the first process does this
//! (`os-shell/src/init.rs`), and both speak in the same way with the password screen.
use crate::clients::Disk;
use crate::files::{self, how, state};
use crate::linux::{self, Start};
use crate::manager::{GIVEN_UP, find};
use crate::{Answer, Handle, channel, ended, format, hold, input, linux::SOUND, look, now, pack, receive, say, send, sleep, sound, unpack, update, wait};
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{AGAIN, Ended, NEVER, SECOND, Wait, error, news, right, why};
use zeroize::Zeroizing;

/// What the window may use. It never sees the user's files or the agent's data.
pub const WINDOW: [&str; 10] = ["sound0", "sound1", "sound2", "sound3", "screen0", "keys0", "mouse0", "power0", "talk0", "files0 /dev=r /sys=r /run/meeting=r /run/update=r /run/screen=w"];
/// The password screen: the same, but it can call nobody.
pub const PASSWORD: [&str; 5] = ["screen0", "keys0", "mouse0", "power0", "files0 /dev=r /sys=r /run/screen=w"];
/// The service has the data and the way to the internet, and no device.
pub const SERVICE: [&str; 3] = ["talk0 listen", "net0", "files0 /sys=r /data=w /home/Mascot=w /run/mascot=w /run/meeting=w /tmp=w"];

/// The planning model answers only here, and may also read its own disk. It has nothing else.
const MODEL: &str = "talk0 listen=11434";

/// What the house itself may use, beside bringing others. "alone": while the computer sleeps, nobody else
/// gets the keys. "woke": the network looks for its address again.
pub const HOUSE: [&str; 19] = [
    "others", "disk0 read", "disk1 read", "disk2 read", "disk3 read", "disk4 read", "disk5 read", "disk6 read", "disk7 read",
    "screen0", "keys0 alone", "power0 alone", "net0 woke", "update0", "sound0", "sound1", "sound2", "sound3", "files0 /=w keys",
];

const OF_WINDOW: [&str; 4] = ["HOME=/run/screen", "XDG_RUNTIME_DIR=/run/screen", MEETING, TIME];
const OF_SERVICE: [&str; 6] = ["HOME=/home/Mascot", "XDG_RUNTIME_DIR=/run/mascot", MEETING, TIME, "MASCOT_HOME=/data", "MASCOT_FOLDER=/home/Mascot"];
/// Here the service leaves its address for the window, which can only read.
const MEETING: &str = "MASCOT_MEETING=/run/meeting";
const TIME: &str = "TZ=IST-5:30"; // India, until there is a place to choose it

/// So much memory the window may use, and also the service.
const LIMIT: usize = 768 << 20;
/// And the planning model.
const LIMIT_OF_MODEL: usize = 2 << 30;
/// So much the house needs. What the programs use that it starts counts for it, too.
pub const MEMORY: usize = (32 << 20) + 2 * LIMIT + LIMIT_OF_MODEL;
/// The window ends with this number when the user wants the computer to sleep.
const SLEEP: u64 = 3;
/// And with this one when the user wants the newer system.
const INSTALL: u64 = 4;
/// The window reads here which newer system there is. It can't write here.
const OFFER: &str = "/run/update";
/// The window makes this file when the board is on.
const SHOWN: &str = "/run/screen/shown";
/// So long the service may take to end by itself, and the check of the log to finish.
const PATIENCE: u64 = 60 * SECOND;

/// The number of an error of Linux.
type Answers = Result<Vec<u8>, u64>;

pub struct House<'a> {
    manager: Handle,
    /// This program's file, for the helper, and the one with the window and the service.
    me: &'a [u8],
    mascot: &'a [u8],
    /// All files of our system.
    system: Handle,
    started: u64,
    files: Handle,
    /// The program with the files is a new one, and has forgotten all that was only in memory.
    lost: bool,
    /// The same, until the service knows it, too: what it had open is gone.
    stale: bool,
    /// Nobody keeps the files any more, and nobody will.
    gone: bool,
    /// The key for the agent's own files, if the disk is open.
    key: Option<Zeroizing<Vec<u8>>>,
    /// The program for a newer system, if our loader said which place is in use.
    update: Option<Handle>,
    /// We asked it, and it did not answer yet.
    asked: bool,
    /// What the window should read about it.
    offer: Option<String>,
    /// The board was on the screen, so this system works.
    works: bool,
    /// The disk with the planning model, if there is one, and the program that uses it.
    brain: Option<String>,
    model: Option<Handle>,
    /// For tests: who gets each program that we start.
    pub watch: Option<Handle>,
}

/// Returns when the computer should turn off (0) or start again.
pub fn run(manager: Handle, me: &[u8], mascot: &[u8], system: Handle, started: u64) -> Answer<u64> {
    House::new(manager, me, mascot, system, started)?.run()
}

fn random(to: &mut [u8]) -> Result<(), String> {
    crate::random(to).map_err(|_| "there are no random numbers".into())
}

fn is_good(e: &Ended) -> bool {
    (e.why, e.code) == (why::DONE, 0)
}

impl<'a> House<'a> {
    pub fn new(manager: Handle, me: &'a [u8], mascot: &'a [u8], system: Handle, started: u64) -> Answer<House<'a>> {
        let files = one(&manager, "files0")?;
        Ok(House { manager, me, mascot, system, started, files, lost: true, stale: false, gone: false, key: None, update: None, asked: false, offer: None, works: false, brain: None, model: None, watch: None })
    }

    pub fn run(&mut self) -> Answer<u64> {
        match find(&self.manager, "screen0") {
            Err(error::EMPTY | GIVEN_UP) => {
                say!("there is no screen, so I only wait for the power button");
                return receive(&one(&self.manager, "power0")?).map(|_| 0);
            }
            other => drop(other?),
        }
        self.update = one(&self.manager, "update0").ok();
        if self.ask_update(update::RECOVERY).is_some_and(|(yes, _)| yes == 1) {
            return self.repair();
        }
        self.brain = (0..8).map(|n| format!("disk{n}")).find(|name| Disk::new(&self.manager, name).and_then(|mut d| d.read(0, 1)).is_ok_and(|b| b.starts_with(b"GGUF")));
        self.think();
        let disk = self.state() != state::NONE;
        let mut service = Service::No;
        if disk && !self.open(false, &service) {
            return self.save();
        }
        // The service goes on while the window is closed, so no task is lost.
        let end = loop {
            let end = self.keep_running(&mut service)?;
            if end != SLEEP {
                break end;
            }
            if !disk {
                self.sleep(&service, None); // there is no password to ask for
            } else if !self.open(true, &service) {
                break end;
            }
        };
        // It holds nothing that could be lost.
        if let Some(p) = self.model.take() {
            let _ = crate::stop(&p);
        }
        if let Service::Yes(p) = service {
            // It ends by itself: the window has told it.
            let _ = wait(&mut [Wait { handle: p.0, want: news::ENDED, got: 0 }], now() + PATIENCE);
            let _ = crate::stop(&p);
        }
        self.refresh();
        if let Err(e) = self.check_log() {
            say!("audit log: I could not check it: {e}");
        }
        self.save()?;
        if end != INSTALL {
            return Ok(0);
        }
        match self.ask_update(update::INSTALL) {
            Some((_, why)) if why.is_empty() => say!("update: it is in"),
            Some((_, why)) => say!("update: {why}"),
            None => say!("update: the program for it ended"),
        }
        say!("starting again");
        Ok(AGAIN)
    }

    /// Starts the planning model, if there is one. What it says about its mistakes is thrown away.
    fn think(&mut self) {
        let Some(disk) = &self.brain else { return };
        let may = format!("{disk} read");
        self.model = self.start(&["model", "think", &format!("/dev/{disk}")], &[MODEL, &may], &[], None, true).inspect_err(|e| say!("model: error {e}")).ok();
    }

    fn check_log(&self) -> Answer<()> {
        let log = self.start(&["log", "check-log"], &SERVICE, &OF_SERVICE, None, false)?;
        let done = wait(&mut [Wait { handle: log.0, want: news::ENDED, got: 0 }], now() + PATIENCE);
        let _ = crate::stop(&log);
        done?;
        if is_good(&ended(&log)?) { Ok(()) } else { Err(error::VALUE) }
    }

    /// Asks the program for a newer system, and waits. After a mistake it asks the next one: all that it
    /// can do may be done twice. `None`: there is none, or it ended too often.
    fn ask_update(&mut self, what: u64) -> Option<(u64, String)> {
        loop {
            let to = self.update.as_ref()?;
            match send(to, &pack(&[what]), vec![]).and_then(|()| receive(to)) {
                Ok(m) => return update::answer(&m.bytes),
                Err(_) => self.update = one(&self.manager, "update0").ok(),
            }
        }
    }

    /// As soon as the board was on, says that this system works, and then looks for a newer one. That can
    /// take some seconds, so nobody waits for the answer.
    fn look_for_update(&mut self) {
        if self.update.is_none() || (!self.works && self.ask(&[files::LOOK, files::BY_PATH, 1], SHOWN.as_bytes()).is_err()) {
            return;
        }
        let Some(to) = &self.update else { return };
        let mut there = Ok(());
        if !self.works {
            there = send(to, &pack(&[update::WORKS]), vec![]);
            self.works = there.is_ok();
        }
        if there.is_err() {
            // The next one comes below.
        } else if self.asked {
            match look(to) {
                Ok(m) => {
                    let (version, why) = update::answer(&m.bytes).unwrap_or_default();
                    if version > 0 {
                        say!("update: there is {version}");
                    }
                    let offer = if version > 0 { format!("{version}") } else { why };
                    self.write(OFFER, offer.as_bytes());
                    (self.asked, self.offer) = (false, Some(offer));
                }
                Err(error::EMPTY) => {}
                Err(e) => there = Err(e),
            }
        } else if self.offer.is_none() {
            there = send(to, &pack(&[update::NEWS]), vec![]);
            self.asked = true;
        }
        if there.is_err() {
            // It ended. If it does that too often, there is no more of it.
            (self.update, self.asked) = (one(&self.manager, "update0").ok(), false);
        }
    }

    /// We started from a recovery disk. It never opens the user's data.
    fn repair(&mut self) -> Answer<u64> {
        say!("this is a recovery disk");
        loop {
            self.refresh();
            let trouble = self.ask_update(update::NEWS).map_or("I can't look at the disks.".into(), |(_, why)| why);
            let [ours, theirs] = channel()?;
            let screen = self.start(&["window", "recovery"], &PASSWORD, &OF_WINDOW, Some(theirs), false)?;
            if !trouble.is_empty() {
                say!("recovery: {trouble}");
                send(&ours, format!("{trouble}\n").as_bytes(), vec![])?;
            }
            while let Ok(m) = receive(&ours) {
                let answer = match &m.bytes[..] {
                    b"sleep\n" => {
                        self.sleep(&Service::No, Some(&screen));
                        "awake".into()
                    }
                    b"repair\n" => {
                        let why = self.ask_update(update::INSTALL).map_or("its program ended".into(), |(_, why)| why);
                        say!("recovery: {}", if why.is_empty() { "done" } else { &why });
                        if why.is_empty() { "done".into() } else { format!("I could not repair it: {why}.") }
                    }
                    _ => continue,
                };
                let _ = send(&ours, format!("{answer}\n").as_bytes(), vec![]);
            }
            if is_good(&ended(&screen)?) {
                return Ok(0);
            }
            say!("window: it ended, starting it again");
            sleep(SECOND);
        }
    }

    fn save(&mut self) -> Answer<u64> {
        match self.ask(&[files::KEEP, files::BY_PATH], b"") {
            Ok(_) => say!("all is saved"),
            Err(e) => say!("not all is saved: {e}"),
        }
        Ok(0)
    }

    /// The computer sleeps until somebody presses a key or the power button. The mouse does not wake it:
    /// a closed laptop in a bag would never sleep.
    fn sleep(&mut self, service: &Service, window: Option<&Handle>) {
        let _ = self.ask(&[files::KEEP, files::BY_PATH], b""); // perhaps the battery gets empty
        let held: Vec<&Handle> = window.into_iter().chain(if let Service::Yes(p) = service { Some(p) } else { None }).chain(&self.model).collect();
        let hold = |yes| {
            for p in &held {
                let _ = hold(p, yes); // it can have ended
            }
        };
        // From here on, only we hear the keys.
        let lines: Vec<Handle> = ["keys0", "power0"].iter().filter_map(|name| one(&self.manager, name).ok()).collect();
        hold(true);
        say!("sleeping");
        // Whoever holds the sleep key too long must not wake it with that.
        let mut let_go = false;
        'asleep: while !lines.is_empty() {
            let mut all: Vec<Wait> = lines.iter().map(|h| Wait { handle: h.0, want: news::MESSAGE, got: 0 }).collect();
            let _ = wait(&mut all, NEVER);
            for line in &lines {
                let m = match look(line) {
                    Ok(m) => m,
                    Err(error::EMPTY) => continue,
                    Err(_) => break 'asleep, // the driver ended, so nobody else could wake us
                };
                let mut rest = &m.bytes[..];
                while let Some(([kind, code, down], more)) = unpack::<3>(rest) {
                    rest = more;
                    let_go |= (code, down) == (input::SLEEP, 0);
                    if (kind, down) == (input::KEY, 1) && (code != input::SLEEP || let_go) {
                        break 'asleep;
                    }
                }
            }
        }
        drop(lines);
        hold(false);
        let _ = find(&self.manager, "net0");
        say!("awake");
    }

    /// Asks the program that keeps the files.
    fn ask(&mut self, numbers: &[u64], bytes: &[u8]) -> Answers {
        let mut all = Zeroizing::new(pack(numbers));
        all.reserve_exact(bytes.len()); // else a copy stays in the memory
        all.extend(bytes);
        loop {
            match send(&self.files, &all, vec![]).and_then(|()| receive(&self.files)) {
                Ok(mut m) => {
                    return match unpack::<1>(&m.bytes) {
                        Some(([0], _)) => Ok(m.bytes.split_off(8)),
                        Some(([e], _)) => Err(e),
                        None => Err(5),
                    };
                }
                Err(_) => match one(&self.manager, "files0") {
                    Ok(new) => (self.files, self.lost, self.stale) = (new, true, true),
                    Err(_) => {
                        self.gone = true;
                        return Err(5);
                    }
                },
            }
        }
    }

    fn state(&mut self) -> u64 {
        self.ask(&[files::STATE], b"").ok().and_then(|a| Some(unpack::<1>(&a)?.0[0])).unwrap_or(state::BAD)
    }

    /// Makes what is only in memory, if it is not there.
    fn refresh(&mut self) {
        self.state();
        while core::mem::take(&mut self.lost) {
            for (folder, mode) in [("/run/mascot", 0o700), ("/run/screen", 0o700), ("/run/meeting", 0o750), ("/dev/input", 0o755), ("/dev/snd", 0o755)] {
                let _ = self.ask(&[files::FOLDER, mode], folder.as_bytes());
            }
            for n in 0..3 {
                self.write(&format!("/dev/input/event{n}"), &[]);
            }
            for (n, end) in self.sounds() {
                self.write(&format!("{SOUND}{n}D0{end}"), &[]);
            }
            if let Some(offer) = self.offer.clone() {
                self.write(OFFER, offer.as_bytes());
            }
            if let Some(key) = self.key.clone() {
                // `storage` looks for its key here.
                self.write("/run/mascot/mascot.key", &key);
            }
        }
    }

    /// Each speaker ("p") and microphone ("c"), with the number of its card.
    fn sounds(&self) -> Vec<(usize, char)> {
        let mut all = vec![];
        for n in 0..4 {
            let Ok(card) = one(&self.manager, &format!("sound{n}")) else { continue };
            let there = send(&card, &pack(&[sound::INFO, 0, 0, 0]), vec![]).and_then(|()| receive(&card));
            let there = there.ok().and_then(|m| Some(unpack::<2>(&m.bytes)?.0[1])).unwrap_or(0);
            all.extend([(sound::SPEAKER, 'p'), (sound::MICROPHONE, 'c')].iter().filter(|e| there & e.0 != 0).map(|e| (n, e.1)));
        }
        all
    }

    fn write(&mut self, path: &str, bytes: &[u8]) {
        let done = self.ask(&[files::OPEN, how::WRITE | how::NEW | how::EMPTY, 0o600], path.as_bytes()).and_then(|a| {
            let ([n, _], _) = unpack(&a).ok_or(5u64)?;
            self.ask(&[files::WRITE, n, 0], bytes)?;
            self.ask(&[files::CLOSE, n], b"")
        });
        if let Err(e) = done {
            say!("{path}: error {e}");
        }
    }

    /// Starts one of the programs in the other file. `may`: what it may ask the manager for.
    fn start(&self, words: &[&str], may: &[&str], settings: &[&str], first: Option<Handle>, quiet: bool) -> Answer<Handle> {
        let [here, there] = channel()?;
        send(&self.manager, may.join("\n").as_bytes(), vec![here])?;
        receive(&self.manager)?;
        // Only the board hears and speaks, and needs the files for it.
        let system = if words == ["window", "shell"] { Some(self.system.copy(right::READ | right::GIVE)?) } else { None };
        let p = linux::launch(self.me, self.mascot, Start { words, settings, first, quiet, system }, self.started, if words[0] == "model" { LIMIT_OF_MODEL } else { LIMIT }, there)?;
        if let Some(to) = &self.watch {
            let _ = send(to, words[0].as_bytes(), vec![p.copy(right::ALL)?]);
        }
        Ok(p)
    }

    /// Shows the password screen until the disk is open. False: the user wants to turn it off.
    /// `asleep`: it is open already, and the screen hides the board.
    fn open(&mut self, asleep: bool, service: &Service) -> bool {
        loop {
            self.refresh();
            match self.password(asleep, service) {
                Ok(Some(open)) => return open,
                Ok(None) => say!("window: it ended, starting it again"),
                Err(e) => say!("window: error {e}"),
            }
            sleep(SECOND);
        }
    }

    /// The screen sends lines, and gets one answer for each: see `ask` in `os-shell/src/init.rs`.
    /// `None`: the screen made a mistake.
    fn password(&mut self, asleep: bool, service: &Service) -> Answer<Option<bool>> {
        let state = self.state();
        say!("disk: {}", ["None", "New", "Locked", "Locked", "Damaged"][state as usize]);
        let page = if state == state::NEW { "choose-password" } else if asleep { "sleep" } else { "ask-password" };
        let [ours, theirs] = channel()?;
        let screen = self.start(&["window", page], &PASSWORD, &OF_WINDOW, Some(theirs), false)?;
        let mut talk = Talk { chooses: state == state::NEW, fresh: None };
        let (mut opened, mut seen) = (false, false);
        let mut typed = Zeroizing::new(Vec::with_capacity(4096));
        while let Ok(m) = receive(&ours) {
            let bytes = Zeroizing::new(m.bytes);
            if typed.len() + bytes.len() > typed.capacity() {
                typed.clear(); // nobody types so much
            }
            typed.extend(&*bytes);
            while let Some(end) = typed.iter().position(|b| *b == b'\n') {
                let line = Zeroizing::new(typed.drain(..=end).take(end).collect::<Vec<u8>>());
                if opened {
                    seen = true;
                    continue;
                }
                if **line == *b"sleep" {
                    self.sleep(service, Some(&screen));
                    let _ = send(&ours, b"awake\n", vec![]);
                    continue;
                }
                let answer = talk.answer(self, &line).unwrap_or_else(|e| e.replace('\n', " ").into());
                opened = *answer == "open";
                say!("disk: {}", if answer.starts_with("code ") { "code" } else { &answer }); // never the code itself
                let _ = send(&ours, Zeroizing::new(format!("{}\n", *answer)).as_bytes(), vec![]);
            }
        }
        let good = is_good(&ended(&screen)?);
        // Without `seen`, the user turned it off while the disk was being opened.
        Ok(if opened && (seen || !good) { Some(true) } else { good.then_some(false) })
    }

    /// Keeps the window and the service running until the window ends on purpose.
    fn keep_running(&mut self, service: &mut Service) -> Answer<u64> {
        let mut window: Option<Handle> = None;
        loop {
            self.refresh();
            if self.gone {
                return Err(GIVEN_UP); // the whole computer has to start again
            }
            // Perhaps this happened while the password screen was there.
            if core::mem::take(&mut self.stale) && let Service::Yes(p) = service {
                say!("the files were away, so the service starts again");
                let _ = crate::stop(p);
                *service = Service::No;
            }
            if let Service::No = service {
                match self.start(&["service", "serve"], &SERVICE, &OF_SERVICE, None, true) {
                    Ok(p) => *service = Service::Yes(p),
                    Err(e) => say!("service: error {e}"),
                }
            }
            if window.is_none() {
                window = self.start(&["window", "shell"], &WINDOW, &OF_WINDOW, None, false).inspect_err(|e| say!("window: error {e}")).ok();
            }
            self.look_for_update();
            if self.model.is_none() {
                self.think();
            }
            let all = [window.as_ref(), if let Service::Yes(p) = &*service { Some(p) } else { None }, self.model.as_ref()];
            // Something did not start, or the board is not there yet: again in a second.
            let soon = self.update.is_some() && !self.asked && self.offer.is_none();
            let until = if soon || window.is_none() || matches!(service, Service::No) { now() + SECOND } else { NEVER };
            let mut all: Vec<Wait> = all.into_iter().flatten().chain([&self.files]).map(|h| Wait { handle: h.0, want: 0, got: 0 }).collect();
            all.extend(self.update.iter().filter(|_| self.asked).map(|h| Wait { handle: h.0, want: news::MESSAGE, got: 0 }));
            let _ = wait(&mut all, until);
            let how = |h: &Handle| {
                let mut e = Ended::default();
                (ask!(ENDED, h.0, &raw mut e).is_ok() && e.why != why::NOT).then_some(e)
            };
            if let Some(e) = window.as_ref().and_then(how) {
                if e.why == why::DONE && [0, SLEEP, INSTALL].contains(&e.code) {
                    return Ok(e.code);
                }
                say!("window: it ended, starting it again");
                window = None;
                sleep(SECOND);
            }
            if self.model.as_ref().and_then(how).is_some() {
                say!("model: it ended, starting it again");
                self.model = None;
                sleep(SECOND);
            }
            if let Service::Yes(p) = service
                && let Some(e) = how(p)
            {
                if is_good(&e) {
                    *service = Service::Over; // the window sees it, and ends too
                    continue;
                }
                say!("service: it ended, starting it again");
                *service = Service::No;
                sleep(SECOND);
            }
        }
    }
}

fn one(manager: &Handle, name: &str) -> Answer<Handle> {
    find(manager, name)?.into_iter().next().ok_or(error::VALUE)
}

enum Service {
    No,
    Yes(Handle),
    /// The user ended it, so it does not start again.
    Over,
}

/// How far the password screen is.
struct Talk {
    /// The next line is a new password.
    chooses: bool,
    /// The new password and its code. They count after one more line.
    fresh: Option<(Zeroizing<String>, Zeroizing<String>)>,
}

impl Talk {
    fn answer(&mut self, h: &mut House, line: &[u8]) -> Result<Zeroizing<String>, String> {
        let line = core::str::from_utf8(line).map_err(|e| e.to_string())?;
        let say = |what: &str| Ok(Zeroizing::new(what.into()));
        let trouble = |e: u64| -> String {
            match e {
                5 | 22 => "The kernel can't read it: it is damaged, or it can't be changed.".into(),
                28 => "The disk is full, or too small.".into(),
                e => format!("The disk gives the error {e}."),
            }
        };
        let key = if self.chooses {
            let Some((password, code)) = &self.fresh else {
                let code = disk_keys::recovery_code(random)?;
                let answer = Zeroizing::new(format!("code {}", *code));
                self.fresh = Some((Zeroizing::new(line.into()), code));
                return Ok(answer);
            };
            let mut both = Zeroizing::new(Vec::with_capacity(password.len() + code.len()));
            both.extend(password.as_bytes());
            both.extend(code.as_bytes());
            h.ask(&[files::NEW_KEYS, password.len() as u64], &both).map_err(trouble)?
        } else {
            let (what, typed) = line.split_once(' ').unwrap_or_default();
            let mut open = || h.ask(&[files::UNLOCK], typed.as_bytes());
            let mut answer = match open() {
                Err(13) => return say("wrong"),
                other => other.map_err(trouble)?,
            };
            let ([by_code], _) = unpack::<1>(&answer).ok_or("the answer is too short")?;
            if by_code == 1 || what == "change" {
                if by_code == 0 {
                    // The first time only opens the disk. The second time allows a new password.
                    open().map_err(trouble)?;
                }
                self.chooses = true;
                return say("choose");
            }
            answer.split_off(8)
        };
        h.key = Some(Zeroizing::new(key));
        h.lost = true; // so the key goes to its place
        h.refresh();
        say("open")
    }
}
