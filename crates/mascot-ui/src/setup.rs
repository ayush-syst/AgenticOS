//! Installs and removes the mascot for this Windows user only. Never needs an administrator.
//! The same program is the window, the service, the installer and the uninstaller.
use agent_core::client::Client;
use agent_core::protocol::Request;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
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

    /// The speech model and its library. `voice` looks for them next to the program.
    fn ears(&self) -> PathBuf {
        self.dir.join("ears")
    }

    fn link(&self) -> PathBuf {
        self.menu.join(format!("{}.lnk", self.name))
    }

    /// `from` is the setup program.
    fn install(&self, from: &Path, at_login: bool) -> Result<(), String> {
        let say = |what: &str| { let what = what.to_string(); move |e: &dyn std::fmt::Display| format!("I could not {what}: {e}") };
        fs::create_dir_all(self.ears()).map_err(|e| say("make my folder")(&e))?;
        let new = |file: &Path| file.with_added_extension("new");
        let files = unpack(from, &new(&self.exe()), &|name| new(&self.ears().join(name))).map_err(|e| say("copy myself")(&e))?;
        for file in files.iter().map(|name| self.ears().join(name)).chain([self.exe()]) {
            // An older mascot may need a moment to close.
            patiently(|| fs::rename(new(&file), &file)).map_err(|e| say("replace the old mascot. Quit it and try again")(&e))?;
        }

        shortcut(&self.link(), &self.exe()).map_err(|e| say("make the Start Menu entry")(&e))?;
        let exe = self.exe().display().to_string();
        let all = voice::FILES.iter().map(|f| self.ears().join(f)).chain([self.exe()]);
        let size = all.map(|f| fs::metadata(f).map_or(0, |m| m.len() / 1024)).sum::<u64>() as u32;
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
        let _ = fs::remove_file(self.exe().with_added_extension("new"));
        for file in voice::FILES.map(|f| self.ears().join(f)) {
            let _ = fs::remove_file(&file);
            let _ = fs::remove_file(file.with_added_extension("new"));
        }
        let _ = fs::remove_dir(self.ears()); // only when empty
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

const END_MARK: &[u8; 8] = b"MASCOT01";

/// The setup program is the mascot with the ears behind it. `scripts/build-installer.ps1` puts
/// them there: for each file 32 bytes with its name, 8 with its length, and its bytes. The last
/// 16 bytes are the length of all that and a mark. Gives the names of the ears it wrote.
fn unpack(setup: &Path, exe: &Path, ear: &dyn Fn(&str) -> PathBuf) -> std::io::Result<Vec<&'static str>> {
    let damaged = || std::io::Error::other("this setup file is damaged. Please download it again");
    let write = |from: &mut fs::File, n: u64, to: &Path| {
        let done = std::io::copy(&mut from.take(n), &mut fs::File::create(to)?)?;
        if done == n { Ok(()) } else { Err(damaged()) }
    };
    let mut f = fs::File::open(setup)?;
    let whole = f.metadata()?.len();
    let mut end = [0; 16];
    f.seek(SeekFrom::Start(whole.saturating_sub(16)))?;
    f.read_exact(&mut end)?;
    let mut left = match end.split_at(8) {
        (n, mark) if mark == END_MARK => u64::from_le_bytes(n.try_into().expect("8 bytes")),
        _ => 0, // a mascot without ears, as `cargo build` makes it
    };
    let program = if left == 0 { whole } else { whole.checked_sub(left + 16).ok_or_else(damaged)? };
    f.rewind()?;
    write(&mut f, program, exe)?;
    let mut names = vec![];
    while left > 0 {
        let mut head = [0; 40];
        f.read_exact(&mut head)?;
        let name = voice::FILES.into_iter().find(|n| head[..32].starts_with(n.as_bytes()) && head[n.len()..32].iter().all(|b| *b == 0)).ok_or_else(damaged)?;
        let n = u64::from_le_bytes(head[32..].try_into().expect("8 bytes"));
        left = left.checked_sub(40).and_then(|l| l.checked_sub(n)).ok_or_else(damaged)?;
        write(&mut f, n, &ear(name))?;
        names.push(name);
    }
    if names.is_empty() || names.len() == voice::FILES.len() { Ok(names) } else { Err(damaged()) }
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
    place.install(&std::env::current_exe().map_err(|e| e.to_string())?, at_login)?;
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

        // A setup program: the mascot, the ears behind it, and the end mark.
        let mut ears = vec![];
        for name in voice::FILES {
            let mut head = name.as_bytes().to_vec();
            head.resize(32, 0);
            ears.extend([&head[..], &(name.len() as u64 + 3).to_le_bytes(), b"ear", name.as_bytes()].concat());
        }
        let size = (ears.len() as u64).to_le_bytes();
        let whole = [b"the mascot", &ears[..], &size, END_MARK].concat();
        let setup = at("MascotSetup.exe");
        fs::write(&setup, &whole).unwrap();

        place.install(&setup, true).unwrap();
        assert!(place.exe().is_file() && place.link().is_file());
        assert_eq!(fs::read(place.exe()).unwrap(), b"the mascot", "without the ears behind it");
        for name in voice::FILES {
            assert_eq!(fs::read_to_string(place.ears().join(name)).unwrap(), format!("ear{name}"));
        }
        // A download that broke changes nothing.
        let broken = at("broken.exe");
        fs::write(&broken, [&whole[..40], &size, END_MARK].concat()).unwrap();
        assert!(place.install(&broken, true).unwrap_err().contains("damaged"));
        assert_eq!(fs::read(place.exe()).unwrap(), b"the mascot");
        let key = CURRENT_USER.open(&entry).unwrap();
        assert_eq!(key.get_string("UninstallString").unwrap(), format!("\"{}\" uninstall", place.exe().display()));
        assert_eq!(start().unwrap(), format!("\"{}\"", place.exe().display()));
        drop(key);

        place.install(&setup, false).unwrap(); // an update, and the user changed their mind about login
        assert!(start().is_err());

        fs::write(place.dir.join("my own file.txt"), "hi").unwrap();
        place.uninstall(false).unwrap();
        assert!(!place.exe().exists() && !place.ears().exists() && !place.link().exists() && CURRENT_USER.open(&entry).is_err());
        assert!(place.dir.join("my own file.txt").exists(), "a file I did not make must stay");
        assert!(place.data.join("memory.bin").exists(), "data stays unless the user says so");

        fs::write(place.data.join("not mine.txt"), "hi").unwrap();
        fs::write(place.data.join("window.lock"), "").unwrap();
        place.uninstall(true).unwrap();
        assert!(!place.data.join("memory.bin").exists() && !place.data.join("window.lock").exists());
        assert!(place.data.join("not mine.txt").exists());
    }

    /// `scripts/build-installer.ps1` runs this on the file that it made.
    #[test]
    #[ignore = "needs dist/MascotSetup.exe"]
    fn the_real_setup_file_holds_the_mascot_and_the_ears() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let t = tempfile::tempdir().unwrap();
        let names = unpack(&root.join("dist/MascotSetup.exe"), &t.path().join("mascot.exe"), &|n| t.path().join(n)).unwrap();
        assert_eq!(names, voice::FILES);
        let same = |a: PathBuf, b: &str| assert!(fs::read(a).unwrap() == fs::read(t.path().join(b)).unwrap(), "{b} differs");
        same(root.join("target/release/mascot.exe"), "mascot.exe");
        names.iter().for_each(|n| same(root.join("ears").join(n), n));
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
