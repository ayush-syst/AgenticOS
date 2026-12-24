#![windows_subsystem = "windows"] // no black console window
//! `mascot.exe`, the Windows app. The appliance has its own program, `os-shell`.
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod window;

fn main() {
    #[cfg(windows)]
    window::main();
}
