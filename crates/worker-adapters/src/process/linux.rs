//! The appliance holds no other program, and it has no box for foreign code yet. So nothing is
//! ever started here.
use super::End;
use std::ffi::OsString;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const NO: &str = "This system can't run other programs yet.";

pub fn run(_: Command, _: &str, _: &AtomicBool, _: Duration, _: impl FnMut(&str)) -> Result<(End, String), String> {
    Err(NO.into())
}

pub fn run_low(_: &[OsString]) -> i32 {
    eprintln!("{NO}");
    3
}
