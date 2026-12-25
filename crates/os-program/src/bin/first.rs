//! The first program on our own kernel. It has everything that there is, and gives each other program
//! only what this one needs. All programs of now are in this one file, each with its own name. Only the
//! window and the agent's service are in a file of their own, `mascot`: the same as on Linux.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use os_core::abi::{SECOND, right, why};
use os_program::linux;
use os_program::machine::Machine;
use os_program::manager::{Manager, drive, form, name, options};
use os_program::{Answer, Handle, Message, channel, end, house, log_copy, log_to, map, now, pack, receive, say, send, size, start, unpack};

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    match name(&m.bytes.clone()) {
        "" => {
            let done = first(m);
            say!("it ends: {done:?}");
            // 0 turns the computer off, and `AGAIN` starts it again. All else is a mistake for the kernel.
            end(done.unwrap_or(1))
        }
        "linux" => linux::run(m),
        "house" => {
            let done = keep_house(m);
            say!("it ends: {done:?}");
            end(done.unwrap_or(1))
        }
        name => drive(name, &from, m),
    }
}

os_program::program!(begin);

/// The files that the kernel gave us.
fn all(files: &Handle) -> Answer<&'static [u8]> {
    let size = size(files)?;
    let at = map(files, size, right::READ)?;
    // SAFETY: the kernel put the files there. Nobody can change them, and they stay as long as we do.
    Ok(unsafe { core::slice::from_raw_parts(at, size) })
}

const WRONG: i64 = os_core::abi::error::VALUE;

/// So much memory for files, if they are not on a disk.
const FILES: u64 = 64 << 20;

fn first(m: Message) -> Answer<u64> {
    say!("the first program runs");
    let form = form(&m.bytes);
    let mut given = m.handles.into_iter();
    let (files, machine) = (given.next().ok_or(WRONG)?, Machine(given.next().ok_or(WRONG)?));
    let me = os_core::archive::file(all(&files)?, "init").ok_or(WRONG)?;
    // A computer without a clock begins in 1970.
    let started = machine.date().unwrap_or(0).saturating_mul(SECOND).saturating_sub(now());
    let mut manager = Manager::new(machine.0, Some([FILES, started]), given.next().zip(form), me);
    manager.may_change(options(&m.bytes));
    let ([here, there], [side, begin]) = (channel()?, channel()?);
    manager.serve(here, &["others", "screen0", "power0", "update0", "sound0", "sound1", "sound2", "sound3", "files0 /=w keys"]);
    let mut first = vec![0; 8];
    first[..5].copy_from_slice(b"house");
    first.extend(pack(&[started]));
    send(&side, &first, vec![log_copy()?, there, files])?;
    let house = start("house", me, house::MEMORY, begin)?;
    let how = manager.run_for(&house);
    Ok(if how.why == why::DONE { how.code } else { 1 })
}

fn keep_house(m: Message) -> Answer<u64> {
    let ([started], _) = unpack(m.bytes.get(8..).ok_or(WRONG)?).ok_or(WRONG)?;
    let mut given = m.handles.into_iter();
    let (manager, files) = (given.next().ok_or(WRONG)?, given.next().ok_or(WRONG)?);
    let system = files;
    let files = all(&system)?;
    let file = |name| os_core::archive::file(files, name).ok_or(WRONG);
    house::run(manager, file("init")?, file("mascot")?, system, started)
}
