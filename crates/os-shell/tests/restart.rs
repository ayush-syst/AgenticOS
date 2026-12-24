//! Only this one test may be in this file. `keep_running` waits for every child of its process, so
//! it would take away the children of other tests (DECISIONS.md, 26).
#![cfg(target_os = "linux")]
use os_shell::init::{Running, keep_running};
use std::cell::Cell;
use std::process::{Command, Stdio};

#[test]
fn what_crashes_starts_again_until_it_ends_well() {
    // It runs this test's own file: with a wrong option, that is a crash. Or only to list the tests.
    let run = |tries: &Cell<u32>, crashes: u32| {
        tries.set(tries.get() + 1);
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.arg(if tries.get() <= crashes { "--no-such-option" } else { "--list" }).stdout(Stdio::null()).stderr(Stdio::null());
        c
    };
    let (windows, services) = (Cell::new(0), Cell::new(0));
    let mut running = Running::default();
    let end = keep_running(&mut running, || run(&windows, 4), || run(&services, 1));
    assert_eq!((end, windows.get()), (0, 5));
    // It crashed once. Then it ended well, and that means that the user ended it.
    assert_eq!(services.get(), 2);
    assert!(running == Running::Over);
}
