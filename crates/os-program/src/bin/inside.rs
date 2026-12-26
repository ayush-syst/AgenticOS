//! The first program of a test image. It runs programs for Linux on our own kernel: all signed files
//! that begin with "test-". The normal image does not hold this one.
//!
//! With a data disk, it also does what a user does at the first start and at the next ones.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{Ended, Wait, SECOND, error, right, why};
use os_core::archive;
use os_program::linux::{self, Start};
use os_program::machine::Machine;
use os_program::manager::{Manager, drive, find, form, name, options};
use os_program::{Handle, Message, channel, disk, end, ended, files, format, hold, house, log_copy, log_to, map, now, pack, ran, receive, say, send, size, sleep, sound, start, stop, talk, unpack, wait};

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    match name(&m.bytes.clone()) {
        "" => first(m),
        "linux" => linux::run(m),
        "stops" => stops(&m.handles[0], core::str::from_utf8(&m.bytes[8..]).unwrap()),
        "user" => user(&m.handles[0]),
        "asks" => asks(&m.handles[0], m.bytes.len() > 8),
        "hears" => hears(&m.handles[0]),
        "whole" => assert!(os_program::clients::Disk::new(&m.handles[0], "disk1").unwrap().keep().is_ok()),
        "model" => model(&m.handles[0]),
        "house" => keep_house(m),
        "crashes" => crashes(&m.handles[0], &m.handles[1]),
        name => drive(name, &from, m),
    }
}

os_program::program!(begin);

const MB: usize = 1 << 20;
const SETTINGS: [&str; 5] = ["HOME=/home/Mascot", "TMPDIR=/data", "XDG_RUNTIME_DIR=/run", "RUST_BACKTRACE=0", "NOBODY=\u{e4}"];
const ALL: &str = "files0 /tmp=w /run=w /data=w /home/Mascot=w; talk0 listen; net0";

struct Inside<'a> {
    me: &'a [u8],
    files: &'a [u8],
    started: u64,
    manager: Manager<'a>,
    /// "FAR=" and where somebody outside is.
    far: String,
}

impl Inside<'_> {
    /// Starts another program of this file. `may`: what it may ask for.
    fn role(&mut self, role: &str, more: &str, may: &[&str]) -> Handle {
        let ([here, there], [side, begin]) = (channel().unwrap(), channel().unwrap());
        self.manager.serve(here, may);
        let mut first = vec![0; 8];
        first[..role.len()].copy_from_slice(role.as_bytes());
        first.extend(more.as_bytes());
        send(&side, &first, vec![log_copy().unwrap(), there]).unwrap();
        start(role, self.me, 16 * MB, begin).unwrap()
    }

    /// Runs these at the same time, and says how each ended.
    fn run(&mut self, limit: usize, all: &[(&[&str], &str)]) -> Vec<Ended> {
        let programs: Vec<Handle> = all
            .iter()
            .map(|(words, may)| {
                let file = archive::files(self.files).find(|f| f.0.starts_with(words[0])).expect("the file is there").1;
                let [here, there] = channel().unwrap();
                self.manager.serve(here, &may.split("; ").collect::<Vec<_>>());
                let mut settings = SETTINGS.to_vec();
                settings.push(&self.far);
                linux::launch(self.me, file, Start { words, settings: &settings, first: None, quiet: false, system: None }, self.started, limit, there).unwrap()
            })
            .collect();
        self.manager.run();
        programs.iter().map(|p| ended(p).unwrap()).collect()
    }
}

const PASSWORD: &str = "three red buses";
const CODE: &str = "7K2MQ-7K2MQ-7K2MQ-7K2MQ-7K2MQ";

/// The text that the test gave QEMU for us: `-fw_cfg name=opt/far,string=...`.
fn far(machine: &Machine) -> String {
    let ports = machine.ports(0x510, 2).unwrap();
    let choose = |n: u32| ports.set(0, 2, n);
    let next = || ports.get(1, 1) as u8;
    choose(0x19); // the list of all texts
    let count = u32::from_be_bytes([0; 4].map(|_| next()));
    let one = (0..count.min(1000)).map(|_| [0; 64].map(|_| next())).find(|one| one[8..].starts_with(b"opt/far\0")).expect("the test says who is outside");
    choose(u32::from_be_bytes([0, 0, one[4], one[5]]));
    let text = (0..u32::from_be_bytes([one[0], one[1], one[2], one[3]])).map(|_| next()).collect();
    format!("FAR={}", String::from_utf8(text).unwrap())
}

/// Does what the user would do with the disk. Its code at the end says what the disk was like.
fn user(manager: &Handle) {
    let to = find(manager, "files0").unwrap().remove(0);
    let ask = |numbers: &[u64], text: &str| {
        let mut all = pack(numbers);
        all.extend(text.as_bytes());
        send(&to, &all, vec![]).unwrap();
        let m = receive(&to).unwrap();
        let ([code], rest) = unpack::<1>(&m.bytes).unwrap();
        if code == 0 { Ok(rest.to_vec()) } else { Err(code) }
    };
    let what = unpack::<1>(&ask(&[files::STATE], "").unwrap()).unwrap().0[0];
    let there = |path: &str| ask(&[files::LOOK, files::BY_PATH, 1], path).is_ok();
    assert_eq!(there("/data"), what == files::state::NONE, "without the password, nothing is there");
    match what {
        files::state::NEW => {
            assert!(ask(&[files::UNLOCK], PASSWORD).is_err(), "there is no password yet");
            let length = PASSWORD.len() as u64;
            assert!(ask(&[files::NEW_KEYS, length], &format!("{PASSWORD}no code")).is_err());
            assert_eq!(ask(&[files::NEW_KEYS, length], &format!("{PASSWORD}{CODE}")).unwrap().len(), 32);
        }
        files::state::LOCKED => {
            let length = PASSWORD.len() as u64;
            assert!(ask(&[files::NEW_KEYS, length], &format!("{PASSWORD}{CODE}")).is_err(), "first the old one");
            for wrong in ["", "three red buse", "Three red buses", "7K2MQ-7K2MQ-7K2MQ-7K2MQ-7K2MR"] {
                assert_eq!(ask(&[files::UNLOCK], wrong), Err(13), "{wrong}");
            }
            assert!(!there("/data"));
            let first = ask(&[files::UNLOCK], PASSWORD);
            if first == Err(5) {
                // The password is right, but the disk is damaged.
                assert!(ask(&[files::UNLOCK], PASSWORD).is_err() && !there("/data"));
                assert_eq!(unpack::<1>(&ask(&[files::STATE], "").unwrap()).unwrap().0, [files::state::BAD]);
                end(files::state::BAD);
            }
            let first = first.unwrap();
            assert!(ask(&[files::NEW_KEYS, length], &format!("{PASSWORD}{CODE}")).is_err(), "the password has to be typed again");
            let code = ask(&[files::UNLOCK], CODE).unwrap();
            assert_eq!((first[0], code[0], &first[8..]), (0, 1, &code[8..]));
            // A new password, and the same files. Then back to the first one.
            assert_eq!(ask(&[files::NEW_KEYS, 8], &format!("12345678{CODE}")).unwrap(), &first[8..]);
            assert_eq!(ask(&[files::UNLOCK], PASSWORD), Err(13));
            assert!(ask(&[files::UNLOCK], "12345678").is_ok());
            ask(&[files::NEW_KEYS, length], &format!("{PASSWORD}{CODE}")).unwrap();
        }
        _ => assert!(ask(&[files::UNLOCK], PASSWORD).is_err()),
    }
    assert_eq!(there("/data"), what != files::state::BAD);
    end(what);
}

/// Waits until somebody is ready, and ends this program.
fn stops(manager: &Handle, name: &str) {
    let who = if name == "files0" { None } else { Some(find(manager, name).unwrap()) };
    let all = find(manager, "files0").unwrap();
    let mut ask = pack(&[files::LOOK, files::BY_PATH, 1]);
    let ready: &[u8] = match name {
        "disk1" => b"/data/ready-disk",
        "talk0" => b"/data/ready-talk",
        "card0" => b"/data/ready-card",
        "net0" => b"/data/ready-net",
        _ => b"/data/ready",
    };
    ask.extend(ready);
    loop {
        send(&all[0], &ask, vec![]).unwrap();
        if unpack::<1>(&receive(&all[0]).unwrap().bytes).unwrap().0 == [0] {
            break;
        }
        sleep(5_000_000);
    }
    stop(&who.as_ref().unwrap_or(&all)[1]).unwrap();
    if name == "talk0" {
        let mut remove = pack(&[files::REMOVE, 0]);
        remove.extend(ready);
        send(&all[0], &remove, vec![]).unwrap();
        assert_eq!(unpack::<1>(&receive(&all[0]).unwrap().bytes).unwrap().0, [0]);
    }
}

/// Uses the sound card, and ends while the microphone is on. The next one has to get it.
fn hears(manager: &Handle) {
    let mut found = find(manager, "sound0").unwrap();
    let ask = |to: &Handle, numbers: [u64; 4], bytes: &[u8]| -> Result<Vec<u8>, i64> {
        let mut all = pack(&numbers);
        all.extend(bytes);
        send(to, &all, vec![])?;
        let mut m = receive(to)?;
        let ([code], _) = unpack::<1>(&m.bytes).unwrap();
        if code == 0 { Ok(m.bytes.split_off(8)) } else { Err(code as i64) }
    };
    let (speaker, microphone) = (sound::SPEAKER, sound::MICROPHONE);
    let listen = |to: &Handle, speed: u64| {
        ask(to, [sound::OPEN, microphone, speed, 1], b"").unwrap();
        assert_eq!(ask(to, [sound::OPEN, microphone, speed, 1], b""), Err(error::FULL), "it is in use");
        let mut heard = 0;
        while heard < speed {
            let got = ask(to, [sound::READ, microphone, 1000, 0], b"").unwrap();
            assert!(got.len() <= 1000);
            heard += got.len() as u64;
            if got.is_empty() {
                sleep(5_000_000);
            }
        }
    };
    let to = found.remove(0);
    let try_it = |numbers, bytes: &[u8]| ask(&to, numbers, bytes);
    let there = try_it([sound::INFO, 0, 0, 0], b"").unwrap();
    if there == pack(&[speaker]) {
        assert_eq!(try_it([sound::OPEN, microphone, 48_000, 1], b""), Err(error::EMPTY));
        try_it([sound::OPEN, speaker, 48_000, 1], b"").unwrap();
        return say!("this card has only a speaker");
    }
    assert_eq!(there, pack(&[speaker + microphone]));
    for (order, why) in [
        ([sound::READ, microphone, 100, 0], error::RIGHT),
        ([sound::WRITE, speaker, 0, 0], error::RIGHT),
        ([sound::OPEN, 3, 48_000, 1], error::VALUE),
        ([sound::OPEN, microphone, 12_345, 1], error::VALUE),
        ([sound::OPEN, microphone, 48_000, 0], error::VALUE),
        ([sound::OPEN, microphone, 48_000, 200], error::VALUE),
        ([sound::OPEN, microphone, 48_000, u64::MAX], error::VALUE),
        ([99, speaker, 0, 0], error::RIGHT),
    ] {
        assert_eq!(try_it(order, b""), Err(why), "{order:?}");
    }
    let number = |a: Result<Vec<u8>, i64>| unpack::<1>(&a.unwrap()).unwrap().0[0];
    for speed in [48_000, 16_000] {
        // An odd rest, and a last piece that is a short one.
        try_it([sound::OPEN, speaker, speed, 2], b"").unwrap();
        let all = vec![0u8; 50_004];
        assert_eq!(try_it([sound::WRITE, speaker, 0, 0], &all[1..]), Err(error::VALUE));
        let took = number(try_it([sound::WRITE, speaker, 0, 0], &all));
        assert!((1..=50_004).contains(&took));
        while number(try_it([sound::LEFT, speaker, 0, 0], b"")) > 0 {
            sleep(5_000_000);
        }
        listen(&to, speed);
        try_it([sound::CLOSE, speaker, 0, 0], b"").unwrap();
        try_it([sound::CLOSE, microphone, 0, 0], b"").unwrap();
    }
    listen(&to, 48_000);
    // Whoever is some seconds late still gets all of it.
    let waits = || number(try_it([sound::LEFT, microphone, 0, 0], b""));
    let late = 5 * 2 * 48_000;
    while waits() < late {
        sleep(20_000_000);
    }
    let mut got = 0;
    while got < late {
        got += try_it([sound::READ, microphone, late - got, 0], b"").unwrap().len() as u64;
    }
    assert!(waits() < late, "it is taken");
    assert_eq!(try_it([sound::WRITE, speaker, 0, 0], b"xx"), Err(error::RIGHT));
    // The driver ends while the microphone is on. The next one works.
    if let Some(driver) = found.pop() {
        stop(&driver).unwrap();
        assert!(try_it([sound::READ, microphone, 1000, 0], b"").is_err());
        listen(&find(manager, "sound0").unwrap()[0], 48_000);
    }
}

/// Has the rights of the window or of the service, and asks for more.
fn asks(manager: &Handle, sound: bool) {
    let to = find(manager, "files0").unwrap().remove(0);
    for what in [files::STATE, files::UNLOCK, files::NEW_KEYS] {
        send(&to, &pack(&[what, 0]), vec![]).unwrap();
        assert_eq!(unpack::<1>(&receive(&to).unwrap().bytes).unwrap().0, [13]);
    }
    for name in ["disk0", "update0"] {
        assert_eq!(find(manager, name).err(), Some(error::RIGHT), "{name}");
    }
    assert_eq!(find(manager, "sound0").err(), if sound { None } else { Some(error::RIGHT) });
    // Nobody but the house brings others.
    let [here, _there] = channel().unwrap();
    send(manager, b"files0 /=w keys", vec![here]).unwrap();
    assert_ne!(unpack::<1>(&receive(manager).unwrap().bytes).unwrap().0, [0]);
}

/// Has the rights of the planning model, and asks for more.
fn model(manager: &Handle) {
    let ask = |to: &Handle, numbers: &[u64], more: Vec<Handle>| {
        send(to, &pack(numbers), more).unwrap();
        unpack::<1>(&receive(to).unwrap().bytes).unwrap().0[0] as i64
    };
    let line = || {
        let [a, b] = channel().unwrap();
        (a, vec![b])
    };
    let disk = &find(manager, "disk1").unwrap()[0];
    assert_eq!(ask(disk, &[disk::INFO, 0, 0], vec![]), 0);
    assert_eq!(ask(disk, &[disk::READ, 0, 1], vec![]), 0);
    for what in [disk::WRITE, disk::KEEP, 9] {
        assert_eq!(ask(disk, &[what, 0, 1], vec![]), error::RIGHT);
    }
    let talk = &find(manager, "talk0").unwrap()[0];
    let (_here, there) = line();
    assert_eq!(ask(talk, &[talk::LISTEN, 11434], there), 0);
    for order in [[talk::LISTEN, 0], [talk::LISTEN, 11435], [talk::CALL, 11434], [talk::CALL, 1]] {
        assert_eq!(ask(talk, &order, line().1), error::RIGHT, "{order:?}");
    }
    for name in ["files0", "disk0", "net0", "screen0", "keys0", "sound0", "update0"] {
        assert_eq!(find(manager, name).err(), Some(error::RIGHT), "{name}");
    }
}

/// The real house, but "crashes" gets each program that it starts.
fn keep_house(m: Message) {
    let ([started], _) = unpack(&m.bytes[8..]).unwrap();
    let mut given = m.handles.into_iter();
    let (manager, files, watch) = (given.next().unwrap(), given.next().unwrap(), given.next());
    let whole = size(&files).unwrap();
    let system = files;
    let files = &system;
    // SAFETY: as in `first`.
    let files = unsafe { core::slice::from_raw_parts(map(files, whole, right::READ).unwrap(), whole) };
    let file = |name| archive::file(files, name).unwrap();
    let mut h = house::House::new(manager, file("init"), file("mascot"), system, started).unwrap();
    h.watch = watch;
    assert_eq!(h.run(), Ok(0));
}

/// Ends the window and then the service. Each has to come back alone. Then the program with the files:
/// after that, the service has to begin again, because what it had open is gone.
fn crashes(watch: &Handle, manager: &Handle) {
    let next = |name: &str| {
        let mut m = receive(watch).unwrap();
        assert_eq!(m.bytes, name.as_bytes());
        m.handles.remove(0)
    };
    let runs = |p: &Handle| wait(&mut [Wait { handle: p.0, want: 0, got: 0 }], 0).is_err();
    let (model, service, window) = (next("model"), next("service"), next("window"));
    // The house has a channel to this one, and has to ask the next one.
    stop(&find(manager, "update0").unwrap()[1]).unwrap();
    sleep(3 * SECOND);
    // As while the computer sleeps: all stand still, whatever they were doing, and then go on.
    for p in [&window, &service, &model] {
        hold(p, true).unwrap();
    }
    let before = [&window, &service, &model].map(|p| ran(p).unwrap());
    sleep(2 * SECOND);
    assert_eq!([&window, &service, &model].map(|p| ran(p).unwrap()), before, "they should stand still");
    for p in [&window, &service, &model] {
        hold(p, false).unwrap();
    }
    sleep(2 * SECOND);
    // The model has nothing to do.
    assert!(runs(&model) && [&window, &service].iter().zip(before).all(|(p, before)| runs(p) && ran(p).unwrap() > before), "they should go on");
    stop(&model).unwrap();
    let model = next("model");
    assert!(runs(&window) && runs(&service), "a mistake of the model ended the others");
    stop(&window).unwrap();
    let window = next("window");
    assert!(runs(&service), "a mistake of the window ended the service");
    stop(&service).unwrap();
    let mut service = next("service");
    assert!(runs(&window), "a mistake of the service ended the window");
    sleep(3 * SECOND);
    stop(&find(manager, "files0").unwrap()[1]).unwrap();
    let old = core::mem::replace(&mut service, next("service"));
    assert!(!runs(&old) && runs(&window), "after a mistake of the files, only the service begins again");
    // Nobody does anything now. The first picture is over soon.
    sleep(5 * SECOND);
    let (begin, before) = (now(), [&window, &service].map(|p| ran(p).unwrap()));
    sleep(10 * SECOND);
    let all = now() - begin;
    let after = [&window, &service].map(|p| ran(p).unwrap());
    for (name, n) in [("window", 0), ("service", 1)] {
        let part = (after[n] - before[n]) * 100 / all;
        say!("INSIDE: the {name} needs {part}% of the processor while nobody does anything");
        assert!(part < 50, "it should sleep");
    }
    assert!(runs(&window) && runs(&service) && runs(&model));
    say!("INSIDE: the window and the service came back: ok");
    // The house still wants to tell somebody.
    loop {
        let _ = receive(watch).map_err(|_| end(0));
    }
}

fn first(m: Message) {
    let mut things = m.handles.into_iter();
    let (files, machine) = (things.next().unwrap(), things.next().unwrap());
    let whole = size(&files).unwrap();
    let at = map(&files, whole, right::READ).unwrap();
    let archive = files;
    // SAFETY: the kernel put the files there, and nobody can change them.
    let files = unsafe { core::slice::from_raw_parts(at, whole) };
    let me = archive::file(files, "init").unwrap();
    let machine = Machine(machine);
    let date = machine.date().unwrap();
    say!("INSIDE: the date is {date}");
    let started = date * SECOND - now();
    let far = far(&machine);
    let mut manager = Manager::new(machine.0, Some([48 * MB as u64, started]), things.next().zip(form(&m.bytes)), me);
    manager.may_change(options(&m.bytes));
    let mut i = Inside { me, files, started, manager, far };
    let good = |e: &Ended| (e.why, e.code) == (why::DONE, 0);

    let disk = |test: &'static str| ["test-linux", "--ignored", "--exact", "--nocapture", test];
    let user = i.role("user", "", &["files0 keys /data=r"]);
    i.manager.run();
    let how = ended(&user).unwrap();
    assert_eq!(how.why, why::DONE);
    let state = how.code;
    say!("INSIDE: the disk is in state {state}");
    if state == files::state::BAD {
        return;
    }
    if i.far == "FAR=10.0.2.2:1" {
        let how = i.run(64 * MB, &[(&["test-linux", "--exact", "online::nobody_is_there"], ALL)]);
        say!("INSIDE: nobody is there: {}", if good(&how[0]) { "ok" } else { "FAILED" });
        return;
    }
    let mut failed = 0;
    if state != files::state::NONE {
        let first = if state == files::state::NEW { "disk::first" } else { "disk::again" };
        assert!(good(&i.run(64 * MB, &[(&disk(first), ALL)])[0]), "{first}");
        i.manager.open = true;
        for name in ["files0", "disk1"] {
            let stopper = i.role("stops", name, &["files0 /data=r", "disk1"]);
            let how = i.run(64 * MB, &[(&disk("disk::goes_on"), ALL)]);
            assert!(good(&how[0]) && good(&ended(&stopper).unwrap()), "{name}");
            say!("INSIDE: {name} ended, and all goes on");
        }
        i.manager.open = false;
    }
    for (name, _) in archive::files(files).filter(|f| f.0.starts_with("test-")) {
        say!("INSIDE: {name}");
        let how = i.run(256 * MB, &[(&[name, "--test-threads=4", "--skip", "nobody_is_there"], ALL)])[0];
        if !good(&how) {
            say!("INSIDE: {name} failed: {how:x?}");
            failed += 1;
        }
    }
    // The next ones need more than one program, or end in a special way.
    let one = |test: &'static str| ["test-linux", "--ignored", "--exact", test];
    let mut check = |what: &str, ok: bool| {
        say!("INSIDE: {what}: {}", if ok { "ok" } else { "FAILED" });
        failed += u32::from(!ok);
    };
    let how = i.run(64 * MB, &[(&one("walls::each_gets_its_own_answer"), "files0 /tmp=w; keys0")]);
    check("many threads ask the manager at the same time", good(&how[0]));
    let before = i.run(64 * MB, &[(&one("walls::first"), ALL)]);
    let how = i.run(64 * MB, &[(&one("walls::less"), "files0 /tmp/own=w /tmp/look=r"), (&one("walls::writes"), "files0 /tmp/both=w"), (&one("walls::reads"), "files0 /tmp/both=r")]);
    check("each program has only its folders", good(&before[0]) && how.iter().all(good));
    let how = i.run(64 * MB, &[(&one("walls::first"), "")]);
    check("a program without files", how[0].why == why::DONE && how[0].code == 101);
    let how = i.run(64 * MB, &[(&one("ends::abort"), ALL), (&one("ends::stack"), ALL), (&one("ends::address"), ALL), (&one("ends::code"), ALL), (&one("walls::first"), ALL)]);
    let kinds: Vec<_> = how.iter().map(|e| (e.why, e.code)).collect();
    check("each end is known, and the others go on", kinds == [(why::DONE, 134), (why::FAULT, 14), (why::FAULT, 14), (why::DONE, 42), (why::DONE, 0)]);
    let how = i.run(64 * MB, &[(&one("walls::full"), ALL)]);
    check("no more room for files", good(&how[0]));
    let both = "files0 /data=w; talk0 listen";
    i.manager.open = true;
    let stopper = i.role("stops", "talk0", &["files0 /data=w", "talk0"]);
    let how = i.run(64 * MB, &[(&one("calls::answers"), both), (&one("calls::asks"), both)]);
    check("the one who connects programs starts again", how.iter().all(good) && good(&ended(&stopper).unwrap()));
    i.manager.open = false;
    let how = i.run(64 * MB, &[(&one("online::may_not"), "files0 /data=w; talk0 listen")]);
    check("a program that may not go outside", good(&how[0]));
    i.manager.open = true;
    let stoppers = ["card0", "net0"].map(|name| i.role("stops", name, &["files0 /data=r", name]));
    let how = i.run(64 * MB, &[(&one("online::comes_back"), "files0 /data=w; net0")]);
    check("the way outside comes back", good(&how[0]) && stoppers.iter().all(|s| good(&ended(s).unwrap())));
    i.manager.open = false;
    let how = i.run(64 * MB, &[(&one("calls::may_not"), "files0 /tmp=w")]);
    check("a program that may not call", good(&how[0]));
    let how = i.run(64 * MB, &[(&one("calls::only_calls"), "files0 /tmp=w; talk0")]);
    check("a program that may only call", good(&how[0]));
    let (window, service) = (house::WINDOW.join("; "), house::SERVICE.join("; "));
    let how = i.run(64 * MB, &[(&one("walls::window"), &window), (&one("walls::service"), &service)]);
    check("the walls between the window and the service", how.iter().all(good));
    for may in [&house::WINDOW[..], &house::PASSWORD, &house::SERVICE] {
        let who = i.role("asks", if may.contains(&"sound0") { "sound" } else { "" }, may);
        i.manager.run();
        check("nobody else gets the keys", good(&ended(&who).unwrap()));
    }
    if state == files::state::NONE {
        let who = i.role("model", "", &["disk1 read", "talk0 listen=11434"]);
        i.manager.run();
        check("the model can only read its disk and answer", good(&ended(&who).unwrap()));
        // Another program with the whole disk is not refused.
        let whole = i.role("whole", "", &["disk1"]);
        i.manager.run();
        check("the same disk, for somebody who may do all", good(&ended(&whole).unwrap()));
    }
    for open in [false, true, false] {
        i.manager.open = open;
        let who = i.role("hears", "", &["sound0"]);
        i.manager.run();
        check("somebody hears and ends", good(&ended(&who).unwrap()));
    }
    // This one takes all files away, so it comes last.
    if state == files::state::NONE {
        i.manager.open = true;
        let stopper = i.role("stops", "files0", &["files0 /data=r"]);
        let how = i.run(64 * MB, &[(&["test-linux", "--ignored", "--exact", "files_restart"], ALL)]);
        check("the files start again", good(&how[0]) && good(&ended(&stopper).unwrap()));
    }
    if state == files::state::NONE && archive::file(files, "mascot").is_some() {
        let ([here, there], [side, begin], [tells, hears]) = (channel().unwrap(), channel().unwrap(), channel().unwrap());
        i.manager.serve(here, &house::HOUSE);
        let mut first = b"house\0\0\0".to_vec();
        first.extend(pack(&[started]));
        send(&side, &first, vec![log_copy().unwrap(), there, archive.copy(right::READ | right::COPY | right::GIVE).unwrap(), tells]).unwrap();
        let house = start("house", me, house::MEMORY, begin).unwrap();
        let [side, begin] = channel().unwrap();
        let [here, there] = channel().unwrap();
        i.manager.serve(here, &["files0 /tmp=r", "update0"]);
        i.manager.open = true; // so it can end the program with the files
        send(&side, b"crashes\0", vec![log_copy().unwrap(), hears, there]).unwrap();
        let crashes = start("crashes", me, 16 * MB, begin).unwrap();
        // The house goes on until somebody presses the button. Its test ends before that, if it fails.
        let how = i.manager.run_for(&house);
        check("the house ends when the user wants it", good(&how) && good(&ended(&crashes).unwrap()));
    }
    // Not for Linux, and damaged ones.
    let [_here, there] = channel().unwrap();
    let words = Start { words: &["damaged"], settings: &[], first: None, quiet: false, system: None };
    let p = linux::launch(me, me, words, started, 16 * MB, there).unwrap();
    check("a file that is no Linux program", (ended(&p).unwrap().why, ended(&p).unwrap().code) == (why::DONE, 127));
    if state == files::state::NEW && failed == 0 {
        i.run(64 * MB, &[(&disk("disk::endless"), ALL)]);
    }
    if failed == 0 {
        say!("INSIDE: all passed");
    } else {
        say!("INSIDE: FAILED");
    }
}
