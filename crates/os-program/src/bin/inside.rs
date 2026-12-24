//! The first program of a test image. It runs programs for Linux on our own kernel: all signed files
//! that begin with "test-". The normal image does not hold this one.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{Ended, SECOND, right, why};
use os_core::archive;
use os_program::linux::{self, Start};
use os_program::machine::Machine;
use os_program::manager::{Manager, drive, find, name};
use os_program::{Handle, Message, channel, ended, files, log_copy, log_to, map, now, pack, receive, say, send, size, sleep, start, stop, unpack};

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    match name(&m.bytes.clone()) {
        "" => first(m),
        "linux" => linux::run(m),
        "stops the files" => stops_the_files(&m.handles[0]),
        name => drive(name, &from, m),
    }
}

os_program::program!(begin);

const MB: usize = 1 << 20;
const SETTINGS: [&str; 5] = ["HOME=/home/Mascot", "TMPDIR=/tmp", "XDG_RUNTIME_DIR=/run", "RUST_BACKTRACE=0", "NOBODY=\u{e4}"];
const ALL: &str = "files0 /tmp=w /run=w /data=w /home/Mascot=w";

struct Inside<'a> {
    me: &'a [u8],
    files: &'a [u8],
    started: u64,
    manager: Manager<'a>,
}

impl Inside<'_> {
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

/// Waits until somebody is ready, and ends the program that keeps the files.
fn stops_the_files(manager: &Handle) {
    let all = find(manager, "files0").unwrap();
    let mut ask = pack(&[files::LOOK, files::BY_PATH, 1]);
    ask.extend(b"/data/ready");
    loop {
        send(&all[0], &ask, vec![]).unwrap();
        if unpack::<1>(&receive(&all[0]).unwrap().bytes).unwrap().0 == [0] {
            break;
        }
        sleep(5_000_000);
    }
    stop(&all[1]).unwrap();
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

    let mut failed = 0;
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
    i.manager.open = true;
    let ([here, there], [side, begin]) = (channel().unwrap(), channel().unwrap());
    i.manager.serve(here, &["files0 /data=r"]);
    send(&side, b"stops the files", vec![log_copy().unwrap(), there]).unwrap();
    let stopper = start("stopper", me, 16 * MB, begin).unwrap();
    let how = i.run(64 * MB, &[(&["test-linux", "--ignored", "--exact", "files_restart"], ALL)]);
    check("the files start again", good(&how[0]) && good(&ended(&stopper).unwrap()));
    // Not for Linux, and damaged ones.
    let [_here, there] = channel().unwrap();
    let words = Start { words: &["damaged"], settings: &[] };
    let p = linux::launch(me, me, &words, started, 16 * MB, there).unwrap();
    check("a file that is no Linux program", (ended(&p).unwrap().why, ended(&p).unwrap().code) == (why::DONE, 127));
    if failed == 0 {
        say!("INSIDE: all passed");
    } else {
        say!("INSIDE: FAILED");
    }
}
