//! Installs and removes the mascot for this Windows user only. Never needs an administrator.
//! The same program is the window, the service, the installer and the uninstaller.
use agent_core::client::Client;
use agent_core::protocol::Request;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};
use windows_registry::CURRENT_USER;

const NAME: &str = "Mascot";
const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const START: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where one installation lives.
struct Place {
    dir: PathBuf,
    /// The Start Menu folder.
    menu: PathBuf,
    /// The agent's own data.
    data: PathBuf,
    /// The name in the registry and the Start Menu.
    name: &'static str,
}

impl Place {
    fn normal() -> Result<Place, String> {
        let var = |n| std::env::var_os(n).map(PathBuf::from).ok_or(format!("Windows did not tell me the folder {n}."));
        Ok(Place {
            dir: var("LOCALAPPDATA")?.join("Programs").join(NAME),
            menu: var("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs"),
            data: agent_core::data_folder(),
            name: NAME,
        })
    }

    fn exe(&self) -> PathBuf {
        self.dir.join("mascot.exe")
    }

    fn link(&self) -> PathBuf {
        self.menu.join(format!("{}.lnk", self.name))
    }

    fn install(&self, at_login: bool) -> Result<(), String> {
        let say = |what: &str| { let what = what.to_string(); move |e: &dyn std::fmt::Display| format!("I could not {what}: {e}") };
        let from = std::env::current_exe().map_err(|e| e.to_string())?;
        fs::create_dir_all(&self.dir).map_err(|e| say("make my folder")(&e))?;
        let new = self.dir.join("mascot.new");
        fs::copy(&from, &new).map_err(|e| say("copy myself")(&e))?;
        // An older mascot may need a moment to close.
        patiently(|| fs::rename(&new, self.exe())).map_err(|e| say("replace the old mascot. Quit it and try again")(&e))?;

        shortcut(&self.link(), &self.exe()).map_err(|e| say("make the Start Menu entry")(&e))?;
        let exe = self.exe().display().to_string();
        let size = fs::metadata(self.exe()).map_or(0, |m| m.len() / 1024) as u32;
        let write = || -> windows_registry::Result<()> {
            let key = CURRENT_USER.create(format!("{APPS}\\{}", self.name))?;
            for (name, value) in [
                ("DisplayName", self.name.to_string()),
                ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
                ("DisplayIcon", exe.clone()),
                ("InstallLocation", self.dir.display().to_string()),
                ("UninstallString", format!("\"{exe}\" uninstall")),
                ("QuietUninstallString", format!("\"{exe}\" uninstall --quiet")),
            ] {
                key.set_string(name, &value)?;
            }
            key.set_u32("NoModify", 1)?;
            key.set_u32("NoRepair", 1)?;
            key.set_u32("EstimatedSize", size)?;
            let start = CURRENT_USER.create(START)?;
            if at_login {
                start.set_string(self.name, format!("\"{exe}\""))?;
            } else {
                let _ = start.remove_value(self.name);
            }
            Ok(())
        };
        write().map_err(|e| say("tell Windows about me")(&e))
    }

    /// Removes the program. The user's own files always stay, the agent's data only goes if asked.
    fn uninstall(&self, delete_data: bool) -> Result<(), String> {
        let mut erased = Ok(());
        if delete_data {
            erased = agent_core::erase(&self.data);
            for lock in ["service.lock", "window.lock"] {
                let _ = fs::remove_file(self.data.join(lock));
            }
            let _ = fs::remove_dir(&self.data); // only when empty
        }
        let _ = fs::remove_file(self.link());
        if let Ok(start) = CURRENT_USER.create(START) {
            let _ = start.remove_value(self.name);
        }
        let _ = CURRENT_USER.remove_tree(format!("{APPS}\\{}", self.name));
        let _ = fs::remove_file(self.dir.join("mascot.new"));
        if patiently_for(Duration::from_secs(1), || fs::remove_file(self.exe())).is_ok() {
            let _ = fs::remove_dir(&self.dir); // only when empty
            return erased;
        }
        // This very program is still running, so a small helper deletes it when we are gone.
        let line = r#"/d /s /c "(for /l %i in (1,1,30) do @if exist "%MASCOT_EXE%" (del /q "%MASCOT_EXE%" 2>nul & ping -n 2 127.0.0.1 >nul)) & rmdir "%MASCOT_DIR%"""#;
        Command::new("cmd.exe")
            .raw_arg(line)
            .env("MASCOT_EXE", self.exe())
            .env("MASCOT_DIR", &self.dir)
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("I could not remove {}: {e}", self.exe().display()))?;
        erased
    }
}

fn patiently(go: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    patiently_for(Duration::from_secs(10), go)
}

fn patiently_for(limit: Duration, mut go: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let start = Instant::now();
    loop {
        match go() {
            Err(_) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(100)),
            end => return end,
        }
    }
}

fn shortcut(link: &Path, exe: &Path) -> windows::core::Result<()> {
    // SAFETY: plain COM calls on this thread with strings that live through them.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let s: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        s.SetPath(&HSTRING::from(exe))?;
        s.SetDescription(&HSTRING::from("Your helper on this computer"))?;
        s.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
    }
}

/// Ends a running mascot. Its window closes by itself when the service ends on purpose.
fn stop_running() {
    let home = agent_core::data_folder();
    if home.exists() && Client::connect(&home).and_then(|mut c| c.call(&Request::Shutdown)).is_ok() {
        let _ = patiently(|| fs::File::create(home.join("window.lock"))?.try_lock().map_err(Into::into));
    }
}

fn ask(text: &str) -> bool {
    let d = MessageDialog::new().set_title(NAME).set_description(text).set_buttons(MessageButtons::YesNo);
    d.show() == MessageDialogResult::Yes
}

/// `quiet` answers: no start at login, keep the data.
pub fn install(quiet: bool) -> Result<(), String> {
    let hello = "Install the Mascot on this computer?\n\nIt goes only into your own Windows account and needs no administrator. You can remove it any time in Windows Settings > Apps.";
    if !quiet && !ask(hello) {
        return Ok(());
    }
    let at_login = !quiet && ask("Should the Mascot start by itself when you turn on the computer?");
    let place = Place::normal()?;
    stop_running();
    place.install(at_login)?;
    Command::new(place.exe()).current_dir(&place.dir).spawn().map(drop).map_err(|e| format!("The Mascot is installed, but it did not start: {e}"))
}

pub fn uninstall(quiet: bool, delete_data: bool) -> Result<(), String> {
    if !quiet && !ask("Remove the Mascot from this computer?\n\nYour own files stay.") {
        return Ok(());
    }
    let more = "Also delete what the Mascot remembers: memory, receipts, log and rules?\n\nYes = delete it for ever.\nNo = keep it, in case you install the Mascot again.";
    let delete_data = delete_data || (!quiet && ask(more));
    stop_running();
    Place::normal()?.uninstall(delete_data)
}

pub fn complain(text: &str) {
    MessageDialog::new().set_title(NAME).set_description(text).set_level(MessageLevel::Error).show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_updates_and_removes_without_touching_other_things() {
        let t = tempfile::tempdir().unwrap();
        let at = |p: &str| t.path().join(p);
        let place = Place { dir: at("Programs/Mascot"), menu: at("menu"), data: at("data"), name: "MascotSelfTest" };
        fs::create_dir_all(&place.menu).unwrap();
        storage::Vault::open(&place.data).unwrap().save("memory", &["tea"]).unwrap();
        let entry = format!("{APPS}\\{}", place.name);
        let start = || CURRENT_USER.open(START).and_then(|k| k.get_string(place.name));

        place.install(true).unwrap();
        assert!(place.exe().is_file() && place.link().is_file());
        let key = CURRENT_USER.open(&entry).unwrap();
        assert_eq!(key.get_string("UninstallString").unwrap(), format!("\"{}\" uninstall", place.exe().display()));
        assert_eq!(start().unwrap(), format!("\"{}\"", place.exe().display()));
        drop(key);

        place.install(false).unwrap(); // an update, and the user changed their mind about login
        assert!(start().is_err());

        fs::write(place.dir.join("my own file.txt"), "hi").unwrap();
        place.uninstall(false).unwrap();
        assert!(!place.exe().exists() && !place.link().exists() && CURRENT_USER.open(&entry).is_err());
        assert!(place.dir.join("my own file.txt").exists(), "a file I did not make must stay");
        assert!(place.data.join("memory.bin").exists(), "data stays unless the user says so");

        fs::write(place.data.join("not mine.txt"), "hi").unwrap();
        fs::write(place.data.join("window.lock"), "").unwrap();
        place.uninstall(true).unwrap();
        assert!(!place.data.join("memory.bin").exists() && !place.data.join("window.lock").exists());
        assert!(place.data.join("not mine.txt").exists());
    }

    #[test]
    fn a_program_that_still_runs_is_removed_after_it_ends() {
        let t = tempfile::tempdir().unwrap();
        let at = |p: &str| t.path().join(p);
        let place = Place { dir: at("a (b) & c/Mascot"), menu: at("menu"), data: at("data"), name: "MascotSelfTest2" };
        fs::create_dir_all(&place.dir).unwrap();
        fs::copy(Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe"), place.exe()).unwrap();
        let mut running = Command::new(place.exe()).args(["-n", "4", "127.0.0.1"]).creation_flags(CREATE_NO_WINDOW).stdout(std::process::Stdio::null()).spawn().unwrap();
        place.uninstall(false).unwrap();
        assert!(place.exe().exists(), "it still runs");
        running.wait().unwrap();
        patiently(|| if place.dir.exists() { Err(std::io::ErrorKind::Other.into()) } else { Ok(()) }).expect("the folder must go");
    }
}
