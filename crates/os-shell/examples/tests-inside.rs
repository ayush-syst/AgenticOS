//! The first process of the test image. It runs the tests of the shared core inside the
//! appliance, on its own kernel, as the user "Mascot". The normal image does not hold this file.
//! `scripts/appliance.ps1 test` builds the image and reads the result from the serial line.

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("This runs only inside the appliance. See scripts\\appliance.ps1.");
}

#[cfg(target_os = "linux")]
fn main() {
    use os_shell::init;
    use std::process::exit;

    if std::process::id() != 1 {
        eprintln!("This runs only inside the appliance.");
        exit(1);
    }
    let failed = init::prepare().and_then(|()| inside::all());
    match failed {
        Ok(()) => println!("INSIDE: all passed"),
        Err(e) => println!("INSIDE: FAILED: {e}"),
    }
    init::off();
}

#[cfg(target_os = "linux")]
mod inside {
    use os_shell::init;
    use std::fs;
    use std::time::{Duration, Instant};

    /// The real program of the appliance, as in the normal image.
    const MASCOT: &str = "/mascot";

    pub fn all() -> Result<(), String> {
        let mut tests: Vec<_> = fs::read_dir("/").into_iter().flatten().flatten().map(|f| f.path()).collect();
        tests.retain(|p| p.to_string_lossy().starts_with("/test-"));
        tests.sort();
        let mut failed: Vec<String> = vec![];
        for t in &tests {
            println!("INSIDE: {}", t.display());
            let done = init::user(&t.to_string_lossy(), "--test-threads=4").env("MASCOTD", MASCOT).status();
            if !done.is_ok_and(|s| s.success()) {
                failed.push(t.display().to_string());
            }
        }
        if tests.is_empty() {
            failed.push("there are no tests in this image".into());
        }
        failed.extend(crashes().err());
        if failed.is_empty() { Ok(()) } else { Err(failed.join(", ")) }
    }

    /// Kills the window, then the service. Each must come back.
    fn crashes() -> Result<(), String> {
        println!("INSIDE: the window and the service come back after a crash");
        std::thread::spawn(|| init::keep_running(|| init::user(MASCOT, "shell")));
        let (window, service) = (another("shell", 0)?, another("serve", 0)?);
        for id in [window, service] {
            let user = fs::metadata(format!("/proc/{id}")).map_err(|e| e.to_string())?;
            if std::os::unix::fs::MetadataExt::uid(&user) == 0 {
                return Err("the window or the service runs as root".into());
            }
        }
        kill(window);
        let window = another("shell", window)?;
        std::thread::sleep(Duration::from_secs(2)); // it finds the service that still runs
        if another("serve", 0)? != service {
            return Err("a crash of the window ended the service".into());
        }
        kill(service);
        another("serve", service)?;
        if another("shell", 0)? != window {
            return Err("a crash of the service ended the window".into());
        }
        Ok(())
    }

    fn kill(id: u32) {
        // SAFETY: the call takes plain numbers.
        unsafe { libc::kill(id as i32, libc::SIGKILL) };
    }

    /// Waits for the process of our program with this argument that is not the `old` one.
    fn another(arg: &str, old: u32) -> Result<u32, String> {
        let start = Instant::now();
        let line = format!("{MASCOT}\0{arg}\0");
        while start.elapsed() < Duration::from_secs(20) {
            let ids = fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|p| p.file_name().to_string_lossy().parse::<u32>().ok());
            for id in ids.filter(|id| *id != old) {
                if fs::read_to_string(format!("/proc/{id}/cmdline")).is_ok_and(|l| l == line) {
                    return Ok(id);
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("\"{arg}\" did not start"))
    }
}
