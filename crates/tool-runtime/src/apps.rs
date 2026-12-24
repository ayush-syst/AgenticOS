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
    let roots = ["ProgramData", "APPDATA"].iter().filter_map(|v| std::env::var_os(v)).map(|r| Path::new(&r).join(menu));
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
}
