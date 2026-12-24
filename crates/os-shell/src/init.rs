//! The first process. It gets the machine ready, keeps the window running and turns off.
//! It is the only part that runs as root. The window and the service run as the user "Mascot".
use std::ffi::CStr;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

/// The number of the user "Mascot".
const USER: u32 = 1000;
const DATA: &str = "/data";
const FOLDER: &str = "/home/Mascot";
const RUN: &str = "/run/mascot";

/// Never returns: a computer whose first process ends just stops.
pub fn run() -> ! {
    if let Err(e) = prepare() {
        println!("I can't start: {e}");
        off();
    }
    println!("first process: ready");
    keep_running(|| user("/init", "shell"));
    end_all();
    // Root never reads what the user's programs wrote. So the check runs as the user, too.
    if let Err(e) = user("/init", "check-log").status() {
        println!("audit log: {e}");
    }
    off()
}

/// The last thing before the power goes off: is the log whole?
pub fn check_log() -> Result<(), String> {
    match storage::AuditLog::open(&storage::Vault::at(&agent_core::data_folder()))?.read() {
        (lines, true) => println!("audit log: complete, {} lines", lines.len()),
        (lines, false) => println!("audit log: DAMAGED, {} good lines", lines.len()),
    }
    Ok(())
}

/// Folders, drivers, the screen and the way to talk inside this computer.
pub fn prepare() -> Result<(), String> {
    for (kind, at) in [(c"proc", c"/proc"), (c"sysfs", c"/sys"), (c"devtmpfs", c"/dev"), (c"tmpfs", c"/run"), (c"tmpfs", c"/tmp")] {
        fs::create_dir_all(at.to_str().unwrap_or_default()).map_err(|e| e.to_string())?;
        mount(kind, at).map_err(|e| format!("{at:?}: {e}"))?;
    }
    // No keys that reach the kernel past our window.
    fs::write("/proc/sys/kernel/sysrq", "0").map_err(|e| format!("sysrq: {e}"))?;
    const KDSKBMODE: u32 = 0x4B45;
    const K_OFF: i32 = 4;
    console(KDSKBMODE, K_OFF);
    let mut drivers: Vec<PathBuf> = fs::read_dir("/modules").into_iter().flatten().flatten().map(|f| f.path()).collect();
    drivers.sort(); // their names start with a number
    for d in drivers {
        // One missing driver is no reason to stop. The others may be enough.
        if let Err(e) = load(&d) {
            println!("driver {}: {e}", d.display());
        }
    }
    // The console switched the screen on when the driver came. Now it stays away from it. Earlier
    // would be too early: the screen would stay dark.
    const KDSETMODE: u32 = 0x4B3A;
    const KD_GRAPHICS: i32 = 1;
    console(KDSETMODE, KD_GRAPHICS);
    loopback_up().map_err(|e| format!("loopback: {e}"))?;
    for dir in [DATA, FOLDER, RUN] {
        fs::create_dir_all(dir).and_then(|()| chown(dir, Some(USER), Some(USER))).map_err(|e| format!("{dir}: {e}"))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{dir}: {e}"))?;
    }
    // Devices can come later, so this never ends.
    std::thread::spawn(|| {
        loop {
            give_devices();
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    Ok(())
}

/// Our program, or a test, as the user "Mascot".
pub fn user(program: &str, arg: &str) -> Command {
    let mut c = Command::new(program);
    c.arg(arg).uid(USER).gid(USER).current_dir(FOLDER).env_clear().envs([
        ("MASCOT_HOME", DATA),
        ("MASCOT_FOLDER", FOLDER),
        ("HOME", FOLDER),
        ("XDG_RUNTIME_DIR", RUN),
        ("TZ", "IST-5:30"), // India, until there is a place to choose it
    ]);
    c
}

/// Starts the program again whenever it ends, until it ends without an error.
pub fn keep_running(program: impl Fn() -> Command) {
    loop {
        match program().spawn() {
            Err(e) => println!("window: {e}"),
            Ok(child) => {
                let good = loop {
                    match reap(0) {
                        Some((id, good)) if id == child.id() => break good,
                        Some(_) => {} // a process that lost its parent
                        None => break false,
                    }
                };
                if good {
                    return;
                }
                println!("window: it ended, starting it again");
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The next process that ended, and whether it ended well.
fn reap(flags: i32) -> Option<(u32, bool)> {
    let mut status = 0;
    // SAFETY: the call writes one number.
    let id = unsafe { libc::waitpid(-1, &mut status, flags) };
    (id > 0).then_some((id as u32, libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0))
}

/// The service ends by itself. What is left after two seconds is stopped.
fn end_all() {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if reap(libc::WNOHANG).is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: signal 0 only asks if there is another process.
        if unsafe { libc::kill(-1, 0) } != 0 {
            return;
        }
    }
    // SAFETY: -1 is every process but the first one, which is us.
    unsafe { libc::kill(-1, libc::SIGKILL) };
    while reap(0).is_some() {}
}

pub fn off() -> ! {
    println!("turning off");
    // SAFETY: all calls take plain numbers.
    unsafe {
        libc::tcdrain(1); // the serial line is slow
        libc::sync();
        libc::reboot(libc::RB_POWER_OFF);
    }
    loop {
        std::thread::park();
    }
}

fn mount(kind: &CStr, at: &CStr) -> io::Result<()> {
    let device = kind == c"devtmpfs";
    let flags = libc::MS_NOSUID | libc::MS_NOEXEC | if device { 0 } else { libc::MS_NODEV };
    let mode = if at == c"/tmp" { c"mode=1777" } else { c"" };
    // SAFETY: every text ends with 0 and lives until the call is over.
    check(unsafe { libc::mount(kind.as_ptr(), at.as_ptr(), kind.as_ptr(), flags, mode.as_ptr().cast()) })
}

/// Asks the kernel's text console, which would otherwise share the screen and the keyboard.
fn console(request: u32, value: i32) {
    let Ok(tty) = fs::OpenOptions::new().read(true).write(true).open("/dev/tty0") else { return };
    // SAFETY: the call takes a plain number.
    unsafe { libc::ioctl(tty.as_raw_fd(), request as _, value) };
}

fn load(driver: &PathBuf) -> io::Result<()> {
    let code = fs::read(driver)?;
    // SAFETY: the kernel copies the code while the call runs.
    let done = unsafe { libc::syscall(libc::SYS_init_module, code.as_ptr(), code.len(), c"".as_ptr()) };
    check(done as i32)
}

/// The window and the service talk over 127.0.0.1. The kernel gives "lo" that address.
fn loopback_up() -> io::Result<()> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
    // SAFETY: zero is a good value for every part of the struct.
    let mut r: libc::ifreq = unsafe { std::mem::zeroed() };
    r.ifr_name[0] = b'l' as _;
    r.ifr_name[1] = b'o' as _;
    r.ifr_ifru.ifru_flags = libc::IFF_UP as _;
    // SAFETY: the call reads the struct that belongs to it.
    check(unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCSIFFLAGS as _, &r) })
}

/// The window's user may use the screen, the keyboard and the mouse, and no other device.
fn give_devices() {
    let inputs = fs::read_dir("/dev/input").into_iter().flatten().flatten().map(|f| f.path());
    for d in inputs.filter(|p| p.to_string_lossy().contains("/event")).chain(["/dev/fb0".into()]) {
        let _ = chown(d, Some(USER), Some(USER));
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_crashes_starts_again_until_it_ends_well() {
        // It runs this test's own file: first with a wrong option, then only to list the tests.
        let tries = std::cell::Cell::new(0);
        keep_running(|| {
            tries.set(tries.get() + 1);
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.arg(if tries.get() == 1 { "--no-such-option" } else { "--list" }).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            c
        });
        assert_eq!(tries.get(), 2);
    }
}
