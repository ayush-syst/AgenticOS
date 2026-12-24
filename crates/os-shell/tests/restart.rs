//! Only this one test may be in this file. `keep_running` waits for every child of its process, so
//! it would take away the children of other tests (DECISIONS.md, 26).
#![cfg(target_os = "linux")]
use os_shell::init::{Running, Service, keep_running};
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
    let (windows, services, models) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let mut running = Running::default();
    // The model has no good way to end. It starts again each time. The window waits for that.
    let window = || run(&windows, if models.get() < 3 { u32::MAX } else { 4 });
    let end = keep_running(&mut running, window, || run(&services, 1), || Some(run(&models, 1)));
    assert_eq!(end, 0);
    assert!(windows.get() > 4 && models.get() > 2, "{} {}", windows.get(), models.get());
    // It crashed once. Then it ended well, and that means that the user ended it.
    assert_eq!(services.get(), 2);
    assert_eq!(running.service, Service::Over);
    // A computer without a model is no fault.
    let window = Cell::new(0);
    assert_eq!(keep_running(&mut running, || run(&window, 1), || unreachable!(), || None), 0);
}
