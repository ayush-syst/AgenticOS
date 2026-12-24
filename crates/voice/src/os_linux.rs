//! The appliance has no sound yet.
use crate::{Heard, Live};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

pub const READY: bool = false;

pub fn listen(_: &AtomicBool, _: &Mutex<Live>, _: impl Fn() + Sync) -> Result<Heard, String> {
    Err("I can't hear yet on this system. Please type.".into())
}

pub fn speak(_: &str, _: &AtomicBool) -> Result<(), String> {
    Err("I can't speak yet on this system.".into())
}
