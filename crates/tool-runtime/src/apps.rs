use crate::{WRONG_PERMIT, wide};
use policy_engine::{Action, Permit};
use std::path::{Path, PathBuf};
use std::ptr::null;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// What people call an app, and what Windows calls it.
const NAMES: [(&str, &str); 14] = [
    ("calculator", "calc.exe"),
    ("notepad", "notepad.exe"),
    ("paint", "mspaint.exe"),
    ("file explorer", "explorer.exe"),
    ("explorer", "explorer.exe"),
    ("settings", "ms-settings:"),
    ("camera", "microsoft.windows.camera:"),
    ("store", "ms-windows-store:"),
    ("edge", "msedge.exe"),
    ("chrome", "chrome.exe"),
    ("word", "winword.exe"),
    ("excel", "excel.exe"),
    ("powerpoint", "powerpnt.exe"),
    ("task manager", "taskmgr.exe"),
];

/// Opens an app by its name. It never passes arguments, paths or scripts.
pub fn open(permit: &Permit) -> Result<(), String> {
    let Action::OpenApp { app } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    let target = target(app)?;
    let file = wide(&target);
    let verb = wide("open");
    // SAFETY: both strings end with 0 and live through the call.
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) } as isize;
    if code > 32 { Ok(()) } else { Err(format!("Windows could not open {app} (code {code}).")) }
}

fn target(app: &str) -> Result<PathBuf, String> {
    if app.is_empty() || !app.chars().all(|c| c.is_alphanumeric() || " +-_&".contains(c)) {
        return Err(format!("\"{app}\" is not the name of an app."));
    }
    if let Some((_, exe)) = NAMES.iter().find(|(n, _)| *n == app) {
        return Ok(exe.into());
    }
    let menu = "Microsoft/Windows/Start Menu/Programs";
    let roots = ["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|r| Path::new(&r).join(menu));
    let mut links = vec![];
    roots.for_each(|r| find_links(&r, &mut links));
    let name = |p: &PathBuf| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    // The exact name wins, then the shortest name that starts with it.
    links.sort_by_key(|p| (name(p) != app, name(p).len()));
    links.into_iter().find(|p| name(p) == app || name(p).starts_with(&format!("{app} "))).ok_or(format!("I can't find an app called \"{app}\"."))
}

fn find_links(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            find_links(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            out.push(p);
        }
    }
}

/// Opens a link from the task board after the user clicked it: a folder, a document or a new
/// mail. It never starts a program or a script.
pub fn open_link(address: &str) -> Result<(), String> {
    let path = Path::new(address);
    let document = path.extension().is_some_and(|e| ["html", "txt", "md"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    if !(address.starts_with("mailto:") || path.is_dir() || (document && path.is_file())) {
        return Err(format!("I can't open {address}."));
    }
    let is_text = path.extension().is_some_and(|e| !e.eq_ignore_ascii_case("html")) && path.is_file();
    // With a backslash at the end, Windows can't take "game.bat" for the folder "game".
    let address = &if path.is_dir() { format!("{}\\", address.trim_end_matches('\\')) } else { address.to_string() };
    let quoted = wide(format!("\"{address}\""));
    let (file, args) = if is_text { (wide("notepad.exe"), quoted.as_ptr()) } else { (wide(address), null()) };
    // SAFETY: all strings end with 0 and live through the call.
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), file.as_ptr(), args, null(), SW_SHOWNORMAL) } as isize;
    if code > 32 { Ok(()) } else { Err(format!("Windows could not open {address} (code {code}).")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_only() {
        assert_eq!(target("calculator").unwrap(), Path::new("calc.exe"));
        for bad in ["", "..\\evil.exe", "http://x", "cmd /c del", "a.bat", "no such app 123"] {
            assert!(target(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn links_never_start_a_program() {
        let t = tempfile::tempdir().unwrap();
        for bad in ["a.exe", "a.bat", "a.lnk", "a.js", "a.url", "a.htm.exe"] {
            let f = t.path().join(bad);
            std::fs::write(&f, "x").unwrap();
            assert!(open_link(f.to_str().unwrap()).is_err(), "{bad}");
        }
        for bad in ["https://example.com", "file:///C:/Windows/System32/calc.exe", "ms-settings:", "", "missing.html"] {
            assert!(open_link(bad).is_err(), "{bad}");
        }
    }
}
