//! The first process. It gets the machine ready, keeps the window and the service running and turns
//! off. It is the only part that runs as root. The window, the service and the planning model are
//! three different users, so the kernel keeps them apart (DECISIONS.md, 27 and 31).
use crate::disk::{self, Disk};
use crate::disk::random;
use disk_keys::{Keys, Kind, recovery_code};
use crate::{net, update};
use std::ffi::CStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The user "Mascot": the service. It has the data and the user's files, and no device.
pub const SERVICE: u32 = 1000;
/// The user for the window and the password screen. It has the screen, the keyboard, the mouse, the
/// microphone and the speaker, and none of the data.
pub const SCREEN: u32 = 1001;
/// The user for the planning model. It has nothing.
pub const MODEL: u32 = 1002;
const DATA: &str = "/data";
const FOLDER: &str = "/home/Mascot";
/// Each user's own folder in memory.
const SERVICE_RUN: &str = "/run/mascot";
const SCREEN_RUN: &str = "/run/screen";
/// Here the service leaves its address for the window, which can only read.
const MEETING: &str = "/run/meeting";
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
    // It needs some seconds to get ready, and those begin before the password.
    let mut running = Running { model: model("/init").and_then(|c| start("model", c)), ..Running::default() };
    if let Some(d) = &mut disk
        && !open(d, false)
    {
        off(); // the power button on the password screen
    }
    std::thread::spawn(|| update::watch(SCREEN_RUN));
    // The service goes on while the window is closed for the sleep, so no task is lost.
    let end = loop {
        let end = keep_running(&mut running, || screen("/init", "shell"), || service("/init", "serve"), || model("/init"));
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
    end_all(&running);
    // Root never reads what the user's programs wrote. So the check runs as the user, too.
    if let Err(e) = service("/init", "check-log").status() {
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
/// The screen runs as the window's user. Only the first process touches the disk and its keys.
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
    let mut screen = screen("/init", page).stdin(OwnedFd::from(theirs)).spawn()?;
    let mut lines = BufReader::new(ours.try_clone()?);
    // Known keys wait for a new password.
    let mut keys = if disk.kind == Kind::New { Some(Keys::new(random).map_err(io::Error::other)?) } else { None };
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
                    let code = recovery_code(random)?;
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
            own_folder(&format!("/disk/{name}"), SERVICE)?;
            disk::show(name, at)?;
        }
        // `storage` looks for its key here. This folder is in memory.
        let file = format!("{SERVICE_RUN}/mascot.key");
        let mut to = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file).map_err(|e| e.to_string())?;
        to.write_all(key).and_then(|()| chown(&file, Some(SERVICE), Some(SERVICE))).map_err(|e| e.to_string())
    };
    go().inspect_err(|_| disk::close())
}

/// Only this user can look into it.
fn own_folder(dir: &str, user: u32) -> Result<(), String> {
    let go = || {
        fs::create_dir_all(dir)?;
        chown(dir, Some(user), Some(user))?;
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
    for (dir, user) in [(DATA, SERVICE), (FOLDER, SERVICE), (SERVICE_RUN, SERVICE), (SCREEN_RUN, SCREEN), (MEETING, SERVICE)] {
        own_folder(dir, user)?;
    }
    let shared = chown(MEETING, None, Some(SCREEN)).and_then(|()| fs::set_permissions(MEETING, fs::Permissions::from_mode(0o750)));
    shared.map_err(|e| format!("{MEETING}: {e}"))?;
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

/// Our program as this user, who gets no other group. The kernel then gives it no right of root.
fn as_user(user: u32, program: &str, arg: &str, folder: &str, run: &str) -> Command {
    let mut c = Command::new(program);
    c.arg(arg).uid(user).gid(user).current_dir(folder).env_clear().envs([
        ("HOME", folder),
        ("XDG_RUNTIME_DIR", run),
        (agent_core::session::MEETING, MEETING),
        ("TZ", "IST-5:30"), // India, until there is a place to choose it
    ]);
    c
}

/// Our program, or a test, as the user "Mascot".
pub fn service(program: &str, arg: &str) -> Command {
    let mut c = as_user(SERVICE, program, arg, FOLDER, SERVICE_RUN);
    c.envs([("MASCOT_HOME", DATA), ("MASCOT_FOLDER", FOLDER)]);
    c
}

/// Our program as the window's user.
pub fn screen(program: &str, arg: &str) -> Command {
    as_user(SCREEN, program, arg, SCREEN_RUN, SCREEN_RUN)
}

/// The planning model, if this computer has one. It starts as root, and `think` changes that.
pub fn model(program: &str) -> Option<Command> {
    disk::model()?;
    let mut c = Command::new(program);
    // What it says about a crash can hold words of the user, so it does not go to the serial line.
    c.arg("think").env_clear().stderr(Stdio::null());
    Some(c)
}

/// The process of the planning model. It opens the model's disk and takes calls from programs in
/// this computer. Then it gives everything else away, and only after that it reads the disk. `disk`: our own
/// kernel says which one.
pub fn think(disk: Option<PathBuf>) -> Result<(), String> {
    let disk = fs::File::open(disk.or_else(disk::model).ok_or("there is no planning model")?).map_err(|e| e.to_string())?;
    let calls = TcpListener::bind("127.0.0.1:11434").map_err(|e| e.to_string())?; // where Ollama is on Windows
    shut_in()?;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).clamp(1, 4));
    let load = |team: &mut thinker::team::Team| {
        let mut disk = disk;
        let damaged = |e| format!("its file is damaged ({e}).");
        // This needs no memory, so it comes first.
        if disk.seek(SeekFrom::End(0)).is_ok_and(|size| size < thinker::SIZE) {
            return Err(damaged("it ends too early".into()));
        }
        disk.rewind().map_err(|e| damaged(e.to_string()))?;
        let memory = fs::read_to_string("/proc/meminfo").map_err(|e| e.to_string())?;
        let free = memory.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap_or(0);
        if free << 10 < thinker::SIZE + (512 << 20) {
            return Err("this computer has too little free memory for it. It needs 3 GB in all.".into());
        }
        thinker::load(BufReader::with_capacity(1 << 20, disk), team).map_err(damaged)
    };
    thinker::serve::serve(calls, threads, load, &agent_core::planner::opening());
    Ok(())
}

/// From now on this process is the user `MODEL`, without a right of root. It keeps what it has
/// open. It is alone in a network without any connection, so it can't call anybody.
pub fn shut_in() -> Result<(), String> {
    // SAFETY: the calls take plain numbers, and an empty list.
    let steps: [&dyn Fn() -> i32; 4] = unsafe {
        [&|| libc::unshare(libc::CLONE_NEWNET), &|| libc::setgroups(0, std::ptr::null()), &|| libc::setgid(MODEL), &|| libc::setuid(MODEL)]
    };
    steps.iter().try_for_each(|step| check(step())).map_err(|e| format!("I can't lock the model in: {e}"))
}

/// What runs besides the window.
#[derive(Default)]
pub struct Running {
    pub service: Service,
    /// The number of its process.
    model: Option<u32>,
}

/// How it is with the service. It goes on while there is no window.
#[derive(Default, PartialEq, Debug)]
pub enum Service {
    #[default]
    No,
    /// With the number of its process.
    Yes(u32),
    /// The user ended it, so it does not start again.
    Over,
}

fn start(name: &str, mut c: Command) -> Option<u32> {
    c.spawn().map(|c| c.id()).inspect_err(|e| println!("{name}: {e}")).ok()
}

/// Starts the window, the service and the model, and starts each one again whenever it crashes. Gives 0,
/// `SLEEP` or `INSTALL` when the window ends on purpose.
/// It waits for every child of this process, because the first process gets all that lost their
/// parent. So nothing else in the same process can wait for its own child, and the test of this
/// function has a process of its own: `tests/restart.rs`.
pub fn keep_running(running: &mut Running, window: impl Fn() -> Command, service: impl Fn() -> Command, model: impl Fn() -> Option<Command>) -> i32 {
    let mut shown = None;
    loop {
        if running.model.is_none() {
            running.model = model().and_then(|c| start("model", c));
        }
        if running.service == Service::No {
            // What it says about a crash can hold words of the user, so it does not go to the serial line.
            let mut c = service();
            c.stderr(Stdio::null());
            running.service = start("service", c).map_or(Service::No, Service::Yes);
        }
        if shown.is_none() {
            shown = start("window", window());
        }
        match reap(0) {
            Some((id, end)) if shown == Some(id) => {
                if let Some(end @ (0 | SLEEP | INSTALL)) = end {
                    return end;
                }
                println!("window: it ended, starting it again");
                shown = None;
            }
            Some((id, _)) if running.model == Some(id) => {
                println!("model: it ended, starting it again");
                running.model = None;
            }
            Some((id, end)) if running.service == Service::Yes(id) => {
                if end == Some(0) {
                    running.service = Service::Over;
                    continue; // the window sees it, and ends too
                }
                println!("service: it ended, starting it again");
                running.service = Service::No;
            }
            Some(_) => continue, // a process that lost its parent
            None => {}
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
fn end_all(running: &Running) {
    ENDING.store(true, Ordering::SeqCst);
    if let Some(model) = running.model {
        // SAFETY: the call takes plain numbers. The model holds nothing that could be lost.
        unsafe { libc::kill(model as i32, libc::SIGKILL) };
    }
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

/// Only the window's user may use the screen, the keyboard, the mouse, the microphone and the
/// speaker. All other devices stay with root. The service gets none.
fn give_devices() {
    let inputs = fs::read_dir("/dev/input").into_iter().flatten().flatten().map(|f| f.path());
    let sound = fs::read_dir("/dev/snd").into_iter().flatten().flatten().map(|f| f.path());
    // Microphones ("pcmC0D0c") and speakers ("pcmC0D0p").
    let sound = sound.filter(|p| p.to_string_lossy().contains("/pcm"));
    for d in inputs.filter(|p| p.to_string_lossy().contains("/event")).chain(sound).chain(["/dev/fb0".into()]) {
        let _ = chown(d, Some(SCREEN), Some(SCREEN));
    }
}

pub fn check(result: i32) -> io::Result<()> {
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}
