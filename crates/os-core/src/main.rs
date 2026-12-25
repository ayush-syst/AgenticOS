//! Our own kernel (SPEC.md, Phase 2). Our loader starts it like a program of the firmware (UEFI).
//! It takes over the computer and never gives it back.
#![cfg_attr(target_os = "uefi", no_main, no_std)]

#[cfg(target_os = "uefi")]
extern crate alloc;

#[cfg(target_os = "uefi")]
mod calls;
#[cfg(target_os = "uefi")]
mod cpu;
#[cfg(target_os = "uefi")]
mod kernel;
#[cfg(target_os = "uefi")]
mod memory;
#[cfg(target_os = "uefi")]
mod others;
#[cfg(target_os = "uefi")]
mod programs;
#[cfg(target_os = "uefi")]
mod start;
#[cfg(target_os = "uefi")]
mod system;
#[cfg(all(target_os = "uefi", feature = "tries"))]
mod tries;

#[cfg(not(target_os = "uefi"))]
fn main() {
    println!("This starts only from UEFI firmware. See scripts\\appliance.ps1.");
}
