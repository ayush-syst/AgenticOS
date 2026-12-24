//! Runs programs so that they can be stopped, with everything they started.
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    CreateWellKnownSid, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel, WinLowLabelSid,
};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, GetCurrentProcess, OpenProcessToken};

/// Held while starting a program, so one child never inherits handles meant for another.
pub static SPAWN: Mutex<()> = Mutex::new(());

const MAX_OUTPUT: usize = 2_000_000;

/// A Windows job: closing it ends every program inside, even if we crash.
pub struct Job(HANDLE);

// SAFETY: a job handle may be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> Result<Job, String> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is the struct this call expects, and its size is passed along.
        unsafe {
            let job = Job(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
            let size = size_of_val(&info) as u32;
            if job.0.is_null() || SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) == 0 {
                return Err("Windows did not let me set up a stoppable program".into());
            }
            Ok(job)
        }
    }

    pub fn add(&self, child: &Child) -> Result<(), String> {
        // SAFETY: both handles are open.
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } == 0 {
            return Err("Windows did not let me control the program".into());
        }
        Ok(())
    }

    pub fn kill(&self) {
        // SAFETY: the handle is open.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: we own the handle and close it once.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    Exit(i32),
    Stopped,
    TimedOut,
}

/// Runs to the end, a stop or the time limit. `each` sees every line as it comes.
pub fn run(mut cmd: Command, stdin: &str, stop: &AtomicBool, limit: Duration, mut each: impl FnMut(&str)) -> Result<(End, String), String> {
    let job = Job::new()?;
    let mut child = {
        let _one_at_a_time = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().map_err(|e| format!("{} did not start: {e}", cmd.get_program().display()))?
    };
    if let Err(e) = job.add(&child) {
        let _ = child.kill();
        return Err(e);
    }
    let mut input = child.stdin.take().expect("piped");
    let text = stdin.to_string();
    std::thread::spawn(move || input.write_all(text.as_bytes()));

    let (tx, rx) = mpsc::channel();
    for pipe in [Box::new(child.stdout.take().expect("piped")) as Box<dyn Read + Send>, Box::new(child.stderr.take().expect("piped"))] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(pipe);
            let mut line = vec![];
            while matches!(r.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                if tx.send(String::from_utf8_lossy(&line).trim_end().to_string()).is_err() {
                    break;
                }
                line.clear();
            }
        });
    }
    drop(tx);

    let start = Instant::now();
    let mut output = String::new();
    let mut take = |line: String| {
        each(&line);
        if output.len() < MAX_OUTPUT {
            output += &line;
            output.push('\n');
        }
    };
    let end = loop {
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(line) => take(line),
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(5)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::SeqCst) {
            break End::Stopped;
        }
        if start.elapsed() > limit {
            break End::TimedOut;
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break End::Exit(status.code().unwrap_or(-1));
        }
    };
    job.kill(); // also ends helpers it left behind, which closes the pipes
    let _ = child.wait();
    while let Ok(line) = rx.recv_timeout(Duration::from_secs(2)) {
        take(line);
    }
    Ok((end, output))
}

/// The body of `mascotd run-low <program> <args>`: gives up this process's own rights, then
/// runs the program. Windows never lets a process take such rights back, and children inherit it.
pub fn run_low(args: &[OsString]) -> i32 {
    let Some((program, args)) = args.split_first() else { return 2 };
    if let Err(e) = lower_own_rights() {
        eprintln!("{e}"); // never run the code without the box
        return 3;
    }
    match Command::new(program).args(args).creation_flags(CREATE_NO_WINDOW).status() {
        Ok(s) => s.code().unwrap_or(-1),
        Err(e) => {
            eprintln!("{} did not start: {e}", program.display());
            4
        }
    }
}

fn lower_own_rights() -> Result<(), String> {
    let mut sid = [0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
    let mut len = size_of_val(&sid) as u32;
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `sid` is large enough and lives through the calls. `token` is closed once.
    let ok = unsafe {
        let ok = CreateWellKnownSid(WinLowLabelSid, std::ptr::null_mut(), sid.as_mut_ptr().cast(), &mut len) != 0
            && OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, &mut token) != 0;
        let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid.as_mut_ptr().cast(), Attributes: 0x20 } }; // SE_GROUP_INTEGRITY
        let ok = ok && SetTokenInformation(token, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32 + len) != 0;
        if !token.is_null() {
            CloseHandle(token);
        }
        ok
    };
    if ok { Ok(()) } else { Err("Windows did not let me box in this program, so I did not run it.".into()) }
}

/// Takes out what a child should not see. `secrets` also drops everything that looks like a key.
pub fn clean_env(cmd: &mut Command, secrets: bool) {
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_uppercase();
        let ours = n.starts_with("MASCOT") || n == "CLAUDECODE" || n.starts_with("CLAUDE_CODE_");
        let secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"].iter().any(|w| n.contains(w));
        if ours || (secrets && secret) {
            cmd.env_remove(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(args: &[&str]) -> Command {
        let mut c = Command::new("cmd");
        c.arg("/c").args(args);
        c
    }

    #[test]
    fn runs_stops_and_times_out() {
        let go = AtomicBool::new(false);
        let (end, out) = run(cmd(&["echo hi& exit 3"]), "", &go, Duration::from_secs(20), |_| {}).unwrap();
        assert_eq!((end, out.trim()), (End::Exit(3), "hi"));
        let t0 = Instant::now();
        let (end, _) = run(cmd(&["ping -n 30 127.0.0.1"]), "", &go, Duration::from_millis(300), |_| {}).unwrap();
        assert_eq!(end, End::TimedOut);
        let (end, _) = run(cmd(&["ping -n 30 127.0.0.1"]), "", &AtomicBool::new(true), Duration::from_secs(20), |_| {}).unwrap();
        assert_eq!(end, End::Stopped);
        assert!(t0.elapsed() < Duration::from_secs(3));
        assert!(run(Command::new("no-such-program"), "", &go, Duration::from_secs(1), |_| {}).is_err());
    }
}
