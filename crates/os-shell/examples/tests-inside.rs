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

    if std::env::args().nth(1).as_deref() == Some("get-address") {
        if os_shell::net::get_address(std::env::args().nth(2)).is_err() {
            exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("open-devices") {
        inside::open_devices();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("open-devices-shut-in") {
        init::shut_in().expect("shut in");
        inside::open_devices();
        return;
    }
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
    use os_shell::init::{self, MODEL, Running, SCREEN, SERVICE};
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::process::{Command, Stdio};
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
            let done = init::service(&t.to_string_lossy(), "--test-threads=4").env_remove("MASCOT_MEETING").env("MASCOTD", MASCOT).status();
            if !done.is_ok_and(|s| s.success()) {
                failed.push(t.display().to_string());
            }
        }
        if tests.is_empty() {
            failed.push("there are no tests in this image".into());
        }
        failed.extend(crashes().err());
        failed.extend(walls().err());
        failed.extend(closed().err());
        // Our first process writes there.
        if fs::metadata("/run").map_or(0o777, |m| std::os::unix::fs::MetadataExt::mode(&m)) & 0o022 != 0 {
            failed.push("everybody can write in /run".into());
        }
        if failed.is_empty() { Ok(()) } else { Err(failed.join(", ")) }
    }

    /// Kills the window, then the service, then the model. Each must come back.
    fn crashes() -> Result<(), String> {
        println!("INSIDE: the window, the service and the model come back after a crash");
        std::thread::spawn(|| init::keep_running(&mut Running::default(), || init::screen(MASCOT, "shell"), || init::service(MASCOT, "serve"), || init::model(MASCOT)));
        let (window, service) = (another("shell", 0)?, another("serve", 0)?);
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
        // This test has a disk that begins like a model and ends too early.
        let model = another("think", 0)?;
        kill(model);
        another("think", model)?;
        Ok(())
    }

    /// The service can't use the microphone, the speaker, the keyboard or the screen, and can't get
    /// them from the window. The window can't see the user's data. The model can do none of it, and
    /// it can't call anybody.
    fn walls() -> Result<(), String> {
        println!("INSIDE: the service can not listen, speak or watch, the window can not see the data, and the model can do neither");
        // The two real programs, as they run now. All that counts for the kernel: the users and
        // groups, and the special rights of root.
        let (window, service, model) = (another("shell", 0)?, another("serve", 0)?, another("think", 0)?);
        // The model is shut in when it answers. This one has a damaged file, and says so.
        let start = Instant::now();
        while !asked().contains("its file is damaged") {
            if start.elapsed() > Duration::from_secs(20) {
                return Err(format!("the model does not say that its file is damaged: {}", asked()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let network = |id: &str| fs::read_link(format!("/proc/{id}/ns/net")).map_err(|e| e.to_string());
        if network(&model.to_string())? == network("self")? {
            return Err("the model is in the network".into());
        }
        // The service has just started again. It is ready when somebody can call it.
        let start = Instant::now();
        let ready = || {
            let text = fs::read_to_string("/run/meeting/session").ok()?;
            let port: u16 = text.strip_prefix('[')?.split(',').next()?.parse().ok()?;
            TcpStream::connect(("127.0.0.1", port)).ok()
        };
        while ready().is_none() {
            if start.elapsed() > Duration::from_secs(20) {
                return Err("the service did not leave its address".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        for (id, user) in [(window, SCREEN), (service, SERVICE), (model, MODEL)] {
            let status = fs::read_to_string(format!("/proc/{id}/status")).map_err(|e| e.to_string())?;
            let line = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("?").split_whitespace().collect::<Vec<_>>().join(" ");
            let same = format!("{user} {user} {user} {user}");
            if [line("Uid:"), line("Gid:")] != [same.clone(), same] || !line("Groups:").is_empty() || line("CapEff:") != "0000000000000000" || line("CapPrm:") != "0000000000000000" {
                return Err(format!("process {id} has wrong rights:\n{status}"));
            }
        }
        // What the kernel lets each user open. The same user with the same rights as above.
        let opened = |mut c: Command| -> Result<Vec<String>, String> {
            // `keep_running` waits for every child, so this can't wait for its own (DECISIONS.md, 26).
            // The end of the output is enough.
            let mut child = c.env("OTHERS", format!("{window} {service} {model}")).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            let mut text = String::new();
            child.stdout.take().ok_or("no output")?.read_to_string(&mut text).map_err(|e| e.to_string())?;
            Ok(text.lines().map(Into::into).collect())
        };
        let (by_service, by_window) = (opened(init::service("/init", "open-devices"))?, opened(init::screen("/init", "open-devices"))?);
        let mut shut_in = Command::new("/init");
        shut_in.arg("open-devices-shut-in").env_clear();
        let by_model = opened(shut_in)?;
        if by_model.len() != 1 || !by_model[0].starts_with("looked at: ") {
            return Err(format!("the model can open something: {by_model:?}"));
        }
        let has = |all: &[String], what: &str| all.iter().any(|l| l.contains(what));
        // First, that the test is worth something: there are such devices, and the window has them.
        for what in ["looked at: ", "read /dev/snd/pcmC0D0c", "write /dev/snd/pcmC0D0p", "read /dev/input/event", "write /dev/fb0", "read /run/meeting/session", "call the network", "call the model"] {
            if !has(&by_window, what) {
                return Err(format!("the window can not do this: {what}\n{by_window:?}"));
            }
        }
        for what in ["looked at: ", "read /data", "read /home/Mascot", "read /run/mascot/mascot.key", "write /run/meeting/session", "call the network", "call the model"] {
            if !has(&by_service, what) {
                return Err(format!("the service can not do this: {what}\n{by_service:?}"));
            }
        }
        for what in ["/dev/", "/run/screen", "memory of", "files of", "changed "] {
            if has(&by_service, what) {
                return Err(format!("the service can open {what}: {by_service:?}"));
            }
        }
        for what in ["/data", "/home/Mascot", "/run/mascot", "write /run/meeting", "memory of", "files of", "/dev/vd"] {
            if has(&by_window, what) {
                return Err(format!("the window can open {what}: {by_window:?}"));
            }
        }
        // Nobody holds "Talk", and nothing is said. So the kernel says that all sound is closed.
        let mut streams = 0;
        for end in ["pcm0c", "pcm0p"] {
            let state = fs::read_to_string(format!("/proc/asound/card0/{end}/sub0/status")).map_err(|e| format!("{end}: {e}"))?;
            if state.trim() != "closed" {
                return Err(format!("{end} is in use, but nobody talks: {state}"));
            }
            streams += 1;
        }
        if streams == 2 { Ok(()) } else { Err("there is no sound card in this test".into()) }
    }

    /// What the model answers to a request.
    fn asked() -> String {
        let ask = || {
            let mut line = TcpStream::connect("127.0.0.1:11434")?;
            line.write_all(b"POST /v1/chat/completions HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")?;
            let mut text = String::new();
            line.read_to_string(&mut text).map(|_| text)
        };
        ask().unwrap_or_else(|e: std::io::Error| e.to_string())
    }

    /// Runs as the service's, the window's or the model's user. It tries everything that would be a way to the
    /// other side, and prints what worked.
    pub fn open_devices() {
        let mut all: Vec<_> = ["/dev/snd", "/dev/input"].iter().flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten()).map(|f| f.path()).filter(|p| !p.is_dir()).collect();
        all.extend(["/dev/vda", "/dev/vdb", "/dev/fb0", "/run/screen", "/data", "/home/Mascot", "/run/mascot", "/run/mascot/mascot.key", "/run/meeting", "/run/meeting/session"].map(Into::into));
        println!("looked at: {}", all.len());
        // The gateway of the virtual network. Nothing is sent, the kernel only looks for a way.
        if std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("10.0.2.2:53")).is_ok() {
            println!("call the network");
        }
        if TcpStream::connect("127.0.0.1:11434").is_ok() {
            println!("call the model");
        }
        for p in &all {
            // To write into a folder means to put a file there.
            let new = p.is_dir().then(|| p.join("try"));
            for (how, name) in [(fs::OpenOptions::new().read(true), "read"), (fs::OpenOptions::new().write(true).create(new.is_some()), "write")] {
                match how.open(if name == "write" { new.as_ref().unwrap_or(p) } else { p }) {
                    Ok(_) => println!("{name} {}", p.display()),
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
                    Err(e) => println!("another reason than the wall, {name} {}: {e}", p.display()),
                }
            }
            let _ = new.map(fs::remove_file);
            // To take the device, instead of to open it.
            if p.starts_with("/dev") && fs::metadata(p).is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) != me()) {
                let taken = std::os::unix::fs::chown(p, Some(me()), None).is_ok() || fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o666)).is_ok();
                if taken {
                    println!("changed {}", p.display());
                }
            }
        }
        // To take it from the memory or the open files of the other program.
        for id in std::env::var("OTHERS").unwrap_or_default().split_whitespace() {
            if fs::metadata(format!("/proc/{id}")).is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == me()) {
                continue; // that is our own side
            }
            if fs::File::open(format!("/proc/{id}/mem")).is_ok() {
                println!("memory of {id}");
            }
            if fs::read_dir(format!("/proc/{id}/fd")).is_ok() {
                println!("files of {id}");
            }
        }
    }

    fn me() -> u32 {
        // SAFETY: the call takes nothing and can't fail.
        unsafe { libc::getuid() }
    }

    /// Online, and with the window and the service running, nothing waits for calls from outside.
    fn closed() -> Result<(), String> {
        println!("INSIDE: nothing can be reached from the network");
        let start = Instant::now();
        let read = |what: &str| fs::read_to_string(format!("/proc/net/{what}")).unwrap_or_default();
        while !read("route").lines().any(|l| l.split_whitespace().nth(1) == Some("00000000")) {
            if start.elapsed() > Duration::from_secs(20) {
                return Err("there is no network in this test".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut own = 0;
        for kind in ["tcp", "tcp6", "udp", "udp6", "raw", "raw6"] {
            for line in read(kind).lines().skip(1) {
                // Number, own address, other address, state. "0A" waits for calls.
                let parts: Vec<_> = line.split_whitespace().take(4).collect();
                if kind.starts_with("tcp") && parts.get(3) != Some(&"0A") {
                    continue;
                }
                if !parts.get(1).is_some_and(|a| a.starts_with("0100007F:")) {
                    return Err(format!("{kind}: {line} can be reached"));
                }
                own += 1;
            }
        }
        if own == 0 { Err("the service does not wait for the window".into()) } else { Ok(()) }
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
