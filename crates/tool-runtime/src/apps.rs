use crate::{WRONG_PERMIT, wide};
use policy_engine::{Action, Permit};
use std::path::Path;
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

/// Names that mean a website. It opens in the user's own Chrome, which the agent can't see or use.
const SITES: [(&str, &str); 3] = [
    ("gmail", "https://mail.google.com/"),
    ("gmail in chrome", "https://mail.google.com/"),
    ("claude in chrome", "https://claude.ai/"),
];

pub fn is_site(app: &str) -> bool {
    SITES.iter().any(|(n, _)| *n == app)
}

pub fn is_installed(app: &str) -> bool {
    is_site(app) || target(app).is_ok()
}

/// Opens an app by its name, or one of the websites above. No other address, path or script can
/// come in here.
pub fn open(permit: &Permit) -> Result<(), String> {
    let Action::OpenApp { app } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    if let Some((_, address)) = SITES.iter().find(|(n, _)| n == app) {
        if written_down(&format!("chrome {address}")) {
            return Ok(());
        }
        let chrome = crate::browser::find().ok_or("Google Chrome is not installed.")?;
        return start(app, chrome.as_os_str(), Some(address));
    }
    let target = target(app)?;
    if written_down(&format!("app {}", target.trim_start_matches(FOLDER))) { Ok(()) } else { start(app, target.as_ref(), None) }
}

fn start(app: &str, file: &std::ffi::OsStr, args: Option<&str>) -> Result<(), String> {
    let (file, args) = (wide(file), args.map(wide));
    let args = args.as_ref().map_or(null(), |a| a.as_ptr());
    // SAFETY: all strings end with 0 and live through the call.
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), file.as_ptr(), args, null(), SW_SHOWNORMAL) } as isize;
    if code > 32 { Ok(()) } else { Err(format!("Windows could not open {app} (code {code}).")) }
}

/// For tests: with MASCOT_APPS set to a file, that file lists the installed apps, and what would
/// be opened is only written down next to it.
fn written_down(what: &str) -> bool {
    let Some(list) = std::env::var_os("MASCOT_APPS") else { return false };
    let mut name = list;
    name.push(".opened");
    let file = std::fs::OpenOptions::new().create(true).append(true).open(name);
    file.and_then(|mut f| std::io::Write::write_all(&mut f, format!("{what}\n").as_bytes())).is_ok()
}

fn target(app: &str) -> Result<String, String> {
    if app.is_empty() || !app.chars().all(|c| c.is_alphanumeric() || " +-_&".contains(c)) {
        return Err(format!("\"{app}\" is not the name of an app."));
    }
    if let Some((_, exe)) = NAMES.iter().find(|(n, _)| *n == app) {
        return Ok(exe.to_string());
    }
    let id = pick(app, installed()).ok_or(format!("I can't find an app called \"{app}\"."))?;
    Ok(format!("{FOLDER}{id}"))
}

/// The exact name wins, then the shortest name that starts with it.
fn pick(app: &str, mut all: Vec<(String, String)>) -> Option<String> {
    all.sort_by_key(|(name, _)| (name.to_lowercase() != app, name.len()));
    all.into_iter().find(|(name, _)| name.to_lowercase() == app || name.to_lowercase().starts_with(&format!("{app} "))).map(|(_, id)| id)
}

/// Where Windows lists every app of the Start Menu, also those from the Microsoft Store.
const FOLDER: &str = "shell:AppsFolder\\";

/// Name and Windows' own id of every app in the Start Menu.
fn installed() -> Vec<(String, String)> {
    if let Some(list) = std::env::var_os("MASCOT_APPS") {
        let text = std::fs::read_to_string(list).unwrap_or_default();
        return text.lines().filter_map(|l| l.split_once('\t')).map(|(n, id)| (n.into(), id.into())).collect();
    }
    // Its own thread, because the shell wants a thread set up its way.
    std::thread::spawn(|| all_apps().unwrap_or_default()).join().unwrap_or_default()
}

fn all_apps() -> windows::core::Result<Vec<(String, String)>> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING};
    // SAFETY: plain COM calls on objects this function owns. Each name is freed once.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let folder: IShellItem = SHCreateItemFromParsingName(windows::core::w!("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let text = |i: &IShellItem, kind: SIGDN| {
            let p = i.GetDisplayName(kind)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0.cast()));
            windows::core::Result::Ok(s)
        };
        let mut all = vec![];
        loop {
            let mut one = [None];
            let mut n = 0;
            items.Next(&mut one, Some(&mut n))?;
            let Some(i) = one[0].take().filter(|_| n == 1) else { return Ok(all) };
            all.push((text(&i, SIGDN_NORMALDISPLAY)?, text(&i, SIGDN_PARENTRELATIVEPARSING)?));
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
        assert_eq!(target("calculator").unwrap(), "calc.exe");
        for bad in ["", "..\\evil.exe", "http://x", "cmd /c del", "a.bat", "no such app 123"] {
            assert!(target(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_exact_name_wins_and_nothing_is_guessed() {
        let all = || [("Claude Notes", "n"), ("Claude", "c"), ("Clock", "k")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
        assert_eq!(pick("claude", all()).as_deref(), Some("c"));
        assert_eq!(pick("claude", all()[..1].to_vec()).as_deref(), Some("n"));
        assert_eq!(pick("cl", all()), None);
    }

    #[test]
    fn windows_lists_its_apps() {
        let all = all_apps_here();
        assert!(all.iter().any(|(name, id)| !name.is_empty() && !id.is_empty()), "{all:?}");
    }

    fn all_apps_here() -> Vec<(String, String)> {
        std::thread::spawn(|| all_apps().unwrap()).join().unwrap()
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
