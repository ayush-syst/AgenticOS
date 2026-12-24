//! The first program of a test image. It runs programs for Linux on our own kernel: all signed files
//! that begin with "test-". The normal image does not hold this one.
//!
//! With a data disk, it also does what a user does at the first start and at the next ones.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{Ended, SECOND, right, why};
use os_core::archive;
use os_program::linux::{self, Start};
use os_program::machine::Machine;
use os_program::manager::{Manager, drive, find, name};
use os_program::{Handle, Message, channel, end, ended, files, format, log_copy, log_to, map, now, pack, receive, say, send, size, sleep, start, stop, unpack};

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    match name(&m.bytes.clone()) {
        "" => first(m),
        "linux" => linux::run(m),
        "stops" => stops(&m.handles[0], core::str::from_utf8(&m.bytes[8..]).unwrap()),
        "user" => user(&m.handles[0]),
        name => drive(name, &from, m),
    }
}

os_program::program!(begin);

const MB: usize = 1 << 20;
const SETTINGS: [&str; 5] = ["HOME=/home/Mascot", "TMPDIR=/data", "XDG_RUNTIME_DIR=/run", "RUST_BACKTRACE=0", "NOBODY=\u{e4}"];
const ALL: &str = "files0 /tmp=w /run=w /data=w /home/Mascot=w";

struct Inside<'a> {
    me: &'a [u8],
    files: &'a [u8],
    started: u64,
    manager: Manager<'a>,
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
                self.manager.serve(here, &[may]);
                linux::launch(self.me, file, &Start { words, settings: &SETTINGS }, self.started, limit, there).unwrap()
            })
            .collect();
        self.manager.run();
        programs.iter().map(|p| ended(p).unwrap()).collect()
    }
}

const PASSWORD: &str = "three red buses";
const CODE: &str = "7K2MQ-7K2MQ-7K2MQ-7K2MQ-7K2MQ";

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
    ask.extend(b"/data/ready");
    ask.extend(if name == "files0" { "" } else { "-disk" }.bytes());
    loop {
        send(&all[0], &ask, vec![]).unwrap();
        if unpack::<1>(&receive(&all[0]).unwrap().bytes).unwrap().0 == [0] {
            break;
        }
        sleep(5_000_000);
    }
    stop(&who.as_ref().unwrap_or(&all)[1]).unwrap();
}

fn first(m: Message) {
    let mut things = m.handles.into_iter();
    let (files, machine) = (things.next().unwrap(), things.next().unwrap());
    let whole = size(&files).unwrap();
    let at = map(&files, whole, right::READ).unwrap();
    // SAFETY: the kernel put the files there, and nobody can change them.
    let files = unsafe { core::slice::from_raw_parts(at, whole) };
    let me = archive::file(files, "init").unwrap();
    let machine = Machine(machine);
    let date = machine.date().unwrap();
    say!("INSIDE: the date is {date}");
    let started = date * SECOND - now();
    let manager = Manager::new(machine.0, Some([48 * MB as u64, started]), None, me);
    let mut i = Inside { me, files, started, manager };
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
        let how = i.run(256 * MB, &[(&[name, "--test-threads=4"], ALL)])[0];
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
    // This one takes all files away, so it comes last.
    if state == files::state::NONE {
        i.manager.open = true;
        let stopper = i.role("stops", "files0", &["files0 /data=r"]);
        let how = i.run(64 * MB, &[(&["test-linux", "--ignored", "--exact", "files_restart"], ALL)]);
        check("the files start again", good(&how[0]) && good(&ended(&stopper).unwrap()));
    }
    // Not for Linux, and damaged ones.
    let [_here, there] = channel().unwrap();
    let words = Start { words: &["damaged"], settings: &[] };
    let p = linux::launch(me, me, &words, started, 16 * MB, there).unwrap();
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
