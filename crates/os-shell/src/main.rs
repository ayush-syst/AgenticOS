//! `/init` of the appliance. The kernel starts it. It starts itself again as the window
//! ("shell"), and the window starts it as the agent's service ("serve"). With a data disk, the
//! password screen comes first.

#[cfg(target_os = "linux")]
fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some("serve") => agent_core::server::serve(),
        Some("shell") => os_shell::shell::run(),
        Some("choose-password") => os_shell::shell::password(true, false),
        Some("ask-password") => os_shell::shell::password(false, false),
        Some("sleep") => os_shell::shell::password(false, true),
        Some("get-address") => os_shell::net::get_address(std::env::args().nth(2)),
        Some("check-log") => os_shell::init::check_log(),
        _ if std::process::id() == 1 => os_shell::init::run(),
        _ => Err("This starts only as the first program of the appliance.".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("This is the appliance's own program. Start it with scripts\\appliance.ps1.");
}
