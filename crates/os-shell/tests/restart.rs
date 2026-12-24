//! Only this one test may be in this file. `keep_running` waits for every child of its process, so
//! it would take away the children of other tests (DECISIONS.md, 26).
#![cfg(target_os = "linux")]
use std::cell::Cell;
use std::process::{Command, Stdio};

#[test]
fn a_program_that_crashes_starts_again_until_it_ends_well() {
    // It runs this test's own file: first with a wrong option, then only to list the tests.
    let tries = Cell::new(0);
    os_shell::init::keep_running(|| {
        tries.set(tries.get() + 1);
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.arg(if tries.get() == 1 { "--no-such-option" } else { "--list" }).stdout(Stdio::null()).stderr(Stdio::null());
        c
    });
    assert_eq!(tries.get(), 2);
}
