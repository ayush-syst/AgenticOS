//! What only Windows can do, for the tools next to this file.
use std::ffi::OsStr;
use std::io::{PipeReader, PipeWriter};
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::EnumProcesses;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use worker_adapters::process::{Job, SPAWN};

/// UTF-16 with a 0 at the end.
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Opens a file the way a double-click does. `name` is what the user calls it.
pub fn start(name: &str, file: &OsStr, args: Option<&str>) -> Result<(), String> {
    let (file, args) = (wide(file), args.map(wide));
    let args = args.as_ref().map_or(null(), |a| a.as_ptr());
    // SAFETY: all strings end with 0 and live through the call.
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), file.as_ptr(), args, null(), SW_SHOWNORMAL) } as isize;
    if code > 32 { Ok(()) } else { Err(format!("Windows could not open {name} (code {code}).")) }
}

/// Name and Windows' own id of every app in the Start Menu.
pub fn installed() -> Vec<(String, String)> {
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

/// Moves a file or folder to the Recycle Bin.
pub fn recycle(path: &Path) -> Result<(), String> {
    let mut from = wide(path);
    from.push(0); // a list of names ends with two zeros
    // Windows warns by itself if something cannot go to the Recycle Bin.
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: from.as_ptr(), fFlags: flags as u16, ..Default::default() };
    // SAFETY: `from` lives through the call.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 || path.exists() {
        return Err(format!("Windows did not delete {} (code {code}). Another program may be using it.", path.display()));
    }
    Ok(())
}

/// Windows always has a disk.
pub fn in_memory_only(_: &Path) -> bool {
    false
}

pub fn online() -> bool {
    let mut flags = 0;
    // SAFETY: the call writes one number.
    unsafe { InternetGetConnectedState(&mut flags, 0) != 0 }
}

/// Battery, storage, memory, network and running programs, one per line.
pub fn info() -> Vec<String> {
    let gb = |b: u64| format!("{:.0} GB", b as f64 / 1e9);
    let mut out = vec![];
    // SAFETY: each call fills a struct or buffer of the size it is told.
    unsafe {
        let mut p = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut p) != 0 {
            let plugged = if p.ACLineStatus == 1 { "plugged in" } else { "on battery" };
            let level = if p.BatteryLifePercent > 100 { "no battery".into() } else { format!("{}%", p.BatteryLifePercent) };
            out.push(format!("Battery: {level}, {plugged}"));
        }
        let (mut free, mut all) = (0, 0);
        if GetDiskFreeSpaceExW(wide("C:\\").as_ptr(), &mut free, &mut all, std::ptr::null_mut()) != 0 {
            out.push(format!("Storage: {} free of {}", gb(free), gb(all)));
        }
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m) != 0 {
            out.push(format!("Memory: {}% in use of {}", m.dwMemoryLoad, gb(m.ullTotalPhys)));
        }
        out.push(format!("Network: {}", if online() { "connected" } else { "not connected" }));
        let mut ids = [0u32; 4096];
        let mut used = 0;
        if EnumProcesses(ids.as_mut_ptr(), size_of_val(&ids) as u32, &mut used) != 0 {
            out.push(format!("Running programs: {}", used as usize / size_of::<u32>()));
        }
    }
    out
}

/// Where Chrome is, or Edge, which works the same way. The best one comes first.
pub fn browsers() -> Vec<PathBuf> {
    let roots: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).collect();
    let exes = ["Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe"];
    exes.iter().flat_map(|exe| roots.iter().map(move |r| Path::new(r).join(exe))).collect()
}

/// Starts Chrome with a private pipe in each direction. Chrome ends when the last part is dropped.
pub fn start_chrome(exe: &Path, args: &[String]) -> Result<(PipeWriter, PipeReader, Box<dyn Send>), String> {
    let job = Job::new()?;
    let _one_at_a_time = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let pipes = || Ok((std::io::pipe()?, std::io::pipe()?));
    let ((chrome_reads, to), (from, chrome_writes)) = pipes().map_err(|e: std::io::Error| e.to_string())?;
    for h in [chrome_reads.as_raw_handle(), chrome_writes.as_raw_handle()] {
        // SAFETY: the handle is open.
        unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    }
    let handles = format!("{},{}", chrome_reads.as_raw_handle() as usize, chrome_writes.as_raw_handle() as usize);
    let mut cmd = Command::new(exe);
    cmd.arg("--remote-debugging-pipe").arg(format!("--remote-debugging-io-pipes={handles}")).args(args);
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("Chrome did not start: {e}"))?;
    job.add(&child)?;
    Ok((to, from, Box::new(job)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_lists_its_apps() {
        let all = std::thread::spawn(|| super::all_apps().unwrap()).join().unwrap();
        assert!(all.iter().any(|(name, id)| !name.is_empty() && !id.is_empty()), "{all:?}");
    }
}
