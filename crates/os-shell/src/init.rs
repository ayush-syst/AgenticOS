//! The first process. It gets the machine ready, keeps the window running and turns off.
//! It is the only part that runs as root. The window and the service run as the user "Mascot".
use crate::disk::{self, Disk};
use crate::keys_on_disk::{Keys, Kind, recovery_code};
use crate::{net, update};
use std::ffi::CStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The number of the user "Mascot".
const USER: u32 = 1000;
const DATA: &str = "/data";
const FOLDER: &str = "/home/Mascot";
pub const RUN: &str = "/run/mascot";
/// From now on nothing new may start.
pub static ENDING: AtomicBool = AtomicBool::new(false);
/// The window ends with this number when the user wants the computer to sleep.
pub const SLEEP: i32 = 3;
/// And with this one when the user wants the newer system.
pub const INSTALL: i32 = 4;

/// Never returns: a computer whose first process ends just stops.
pub fn run() -> ! {
    if let Err(e) = prepare() {
        println!("I can't start: {e}");
        off();
    }
    println!("first process: ready");
    let mut disk = disk::find();
    if let Some(d) = &mut disk
        && !open(d, false)
    {
        off(); // the power button on the password screen
    }
    std::thread::spawn(update::watch);
    // The service goes on while the window is closed for the sleep, so no task is lost.
    let end = loop {
        let end = keep_running(|| user("/init", "shell"));
        if end != SLEEP {
            break end;
        }
        let Some(d) = &mut disk else {
            sleep(); // there is no password to ask for
            continue;
        };
        if !open(d, true) {
            break 0;
        }
    };
    end_all();
    // Root never reads what the user's programs wrote. So the check runs as the user, too.
    if let Err(e) = user("/init", "check-log").status() {
        println!("audit log: {e}");
    }
    if disk.is_some() {
        disk::close();
    }
    if end == INSTALL {
        match update::install() {
            Ok(()) => println!("update: it is in"),
            Err(e) => println!("update: {e}"),
        }
        println!("starting again");
        stop(libc::RB_AUTOBOOT);
    }
    off()
}

/// Shows the password screen until the disk is open. False: the user wants to turn it off.
/// The screen runs as the user. Only the first process touches the disk and its keys.
/// `asleep`: the disk is open already. The screen hides the board, and then the computer sleeps.
fn open(disk: &mut Disk, asleep: bool) -> bool {
    println!("disk: {:?}", disk.kind);
    let page = match disk.kind {
        _ if asleep => "sleep",
        Kind::New => "choose-password",
        Kind::Locked => "ask-password",
    };
    loop {
        match ask(disk, page, asleep) {
            Ok(Some(open)) => return open,
            Ok(None) => println!("window: it ended, starting it again"),
            Err(e) => println!("window: {e}"),
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The screen sends "open" or "change" with a password or a recovery code. The answer is "open",
/// "wrong", "choose" or what the trouble is. After "choose", and at once on a new disk, the next
/// line is a new password, and the answer is "code" with the new recovery code. Both count only
/// after the next line, which says that the user wrote the code down. When the disk is open, the
/// screen sends one more line, to say that it saw it. `None`: the screen crashed.
/// The line "sleep" can come at any time. It is too short for a password. The answer is "awake".
fn ask(disk: &mut Disk, page: &str, asleep: bool) -> io::Result<Option<bool>> {
    let (mut ours, theirs) = UnixStream::pair()?;
    // The command keeps its end open, so it must be gone before the reading starts.
    let mut screen = user("/init", page).stdin(OwnedFd::from(theirs)).spawn()?;
    let mut lines = BufReader::new(ours.try_clone()?);
    // Known keys wait for a new password.
    let mut keys = if disk.kind == Kind::New { Some(Keys::new().map_err(io::Error::other)?) } else { None };
    let mut fresh: Option<(Zeroizing<String>, Zeroizing<String>)> = None;
    let (mut opened, mut seen) = (false, false);
    loop {
        let mut line = Zeroizing::new(String::with_capacity(1024));
        if !lines.read_line(&mut line).is_ok_and(|n| n > 0) {
            break;
        }
        if opened {
            seen = true;
            continue;
        }
        if *line == "sleep\n" {
            sleep();
            let _ = ours.write_all(b"awake\n");
            continue;
        }
        let mut answer = || -> Result<Zeroizing<String>, String> {
            let line = line.trim_end_matches('\n');
            if let Some(keys) = &keys {
                let Some((password, code)) = &fresh else {
                    let code = recovery_code()?;
                    let answer = Zeroizing::new(format!("code {}", *code));
                    fresh = Some((Zeroizing::new(line.into()), code));
                    return Ok(answer);
                };
                if asleep {
                    disk.seal(keys, password, code)?;
                } else {
                    use_disk(&disk.open(keys, Some((password, code)))?)?;
                }
                opened = true;
                return Ok(Zeroizing::new("open".into()));
            }
            let (what, typed) = line.split_once(' ').unwrap_or_default();
            let Some((found, by_code)) = disk.keys(typed)? else { return Ok(Zeroizing::new("wrong".into())) };
            if by_code || what == "change" {
                keys = Some(found);
                return Ok(Zeroizing::new("choose".into()));
            }
            if !asleep {
                use_disk(&disk.open(&found, None)?)?;
            }
            opened = true;
            Ok(Zeroizing::new("open".into()))
        };
        let answer = answer().unwrap_or_else(|e| e.replace('\n', " ").into());
        println!("disk: {}", if answer.starts_with("code ") { "code" } else { &answer }); // never the code itself
        let _ = ours.write_all(format!("{}\n", *answer).as_bytes());
    }
    let good = screen.wait()?.success();
    if opened && good && !seen {
        // Turned off while the disk was being opened.
        if !asleep {
            disk::close();
        }
        return Ok(Some(false));
    }
    Ok(if opened { Some(true) } else { good.then_some(false) })
}

/// Returns when a key, the power button or the lid wakes the computer. This is the light kind of
/// sleep: the memory and the screen keep what they hold. The deep kind needs a driver for each
/// screen, and new laptops do not have it.
fn sleep() {
    // The mouse does not wake it. A closed laptop in a bag would never sleep.
    for d in fs::read_dir("/sys/bus/serio/devices").into_iter().flatten().flatten().map(|d| d.path()) {
        if fs::read_to_string(d.join("description")).is_ok_and(|t| t.contains("KBD")) {
            let _ = fs::write(d.join("power/wakeup"), "enabled");
        }
    }
    println!("sleeping");
    // SAFETY: the call takes a plain number.
    unsafe { libc::tcdrain(1) };
    std::thread::sleep(Duration::from_millis(200)); // the last picture is on its way to the screen
    match fs::write("/sys/power/state", "freeze") {
        Ok(()) => println!("awake"),
        Err(e) => println!("awake: {e}"),
    }
    net::WOKE.store(true, Ordering::SeqCst);
}

/// From now on the agent's data and the user's files are on the open disk.
fn use_disk(key: &[u8]) -> Result<(), String> {
    let go = || {
        for (name, at) in [("data", DATA), ("home", FOLDER)] {
            own_folder(&format!("/disk/{name}"))?;
            disk::show(name, at)?;
        }
        // `storage` looks for its key here. This folder is in memory.
        let file = format!("{RUN}/mascot.key");
        let mut to = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file).map_err(|e| e.to_string())?;
        to.write_all(key).and_then(|()| chown(&file, Some(USER), Some(USER))).map_err(|e| e.to_string())
    };
    go().inspect_err(|_| disk::close())
}

/// Only the user "Mascot" can look into it.
fn own_folder(dir: &str) -> Result<(), String> {
    let go = || {
        fs::create_dir_all(dir)?;
        chown(dir, Some(USER), Some(USER))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    };
    go().map_err(|e| format!("{dir}: {e}"))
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
    // The kernel lets everybody write here. A link in here could lead root to another file.
    fs::set_permissions("/run", fs::Permissions::from_mode(0o755)).map_err(|e| format!("/run: {e}"))?;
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
    // The window and the service talk over 127.0.0.1. The kernel gives "lo" that address.
    net::switch_on("lo").map_err(|e| format!("loopback: {e}"))?;
    for dir in [DATA, FOLDER, RUN] {
        own_folder(dir)?;
    }
    std::thread::spawn(net::keep);
    // Devices can come later, so this never ends.
    std::thread::spawn(|| {
        loop {
            give_devices();
            std::thread::sleep(Duration::from_millis(100));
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

/// Starts the program again whenever it crashes. Gives 0, `SLEEP` or `INSTALL` when it ends on
/// purpose.
pub fn keep_running(program: impl Fn() -> Command) -> i32 {
    loop {
        match program().spawn() {
            Err(e) => println!("window: {e}"),
            Ok(child) => {
                let end = loop {
                    match reap(0) {
                        Some((id, end)) if id == child.id() => break end,
                        Some(_) => {} // a process that lost its parent
                        None => break None,
                    }
                };
                if let Some(end @ (0 | SLEEP | INSTALL)) = end {
                    return end;
                }
                println!("window: it ended, starting it again");
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The next process that ended, and its number at the end. `None` there: it was killed.
fn reap(flags: i32) -> Option<(u32, Option<i32>)> {
    let mut status = 0;
    // SAFETY: the call writes one number.
    let id = unsafe { libc::waitpid(-1, &mut status, flags) };
    (id > 0).then_some((id as u32, libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status))))
}

/// The service ends by itself. What is left after two seconds is stopped.
fn end_all() {
    ENDING.store(true, Ordering::SeqCst);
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
    stop(libc::RB_POWER_OFF)
}

fn stop(how: i32) -> ! {
    // SAFETY: all calls take plain numbers.
    unsafe {
        libc::tcdrain(1); // the serial line is slow
        libc::sync();
        libc::reboot(how);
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

/// The window's user may use the screen, the keyboard and the mouse, and no other device.
fn give_devices() {
    let inputs = fs::read_dir("/dev/input").into_iter().flatten().flatten().map(|f| f.path());
    let sound = fs::read_dir("/dev/snd").into_iter().flatten().flatten().map(|f| f.path());
    // Only microphones ("pcmC0D0c"), because nothing plays sound yet.
    let sound = sound.filter(|p| p.to_string_lossy().ends_with('c'));
    for d in inputs.filter(|p| p.to_string_lossy().contains("/event")).chain(sound).chain(["/dev/fb0".into()]) {
        let _ = chown(d, Some(USER), Some(USER));
    }
}

pub fn check(result: i32) -> io::Result<()> {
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
