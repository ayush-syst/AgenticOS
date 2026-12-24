//! The first program on our own kernel. It has everything that there is, and later gives each other
//! program only what this one needs.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
use os_program::{Handle, log_to, receive, say, sleep};

fn first(from_kernel: Handle) {
    let Ok(mut m) = receive(&from_kernel) else { return };
    log_to(m.handles.remove(0));
    say!("the first program runs");
    loop {
        sleep(u64::MAX / 2);
    }
}

os_program::program!(first);
