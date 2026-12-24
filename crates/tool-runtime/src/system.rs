use crate::{WRONG_PERMIT, wide};
use policy_engine::{Action, Permit};
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::EnumProcesses;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Battery, storage, memory, network and running programs, one per line.
pub fn info(permit: &Permit) -> Result<Vec<String>, String> {
    if *permit.action() != Action::SystemInfo {
        return Err(WRONG_PERMIT.into());
    }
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
        let mut flags = 0;
        out.push(format!("Network: {}", if InternetGetConnectedState(&mut flags, 0) != 0 { "connected" } else { "not connected" }));
        let mut ids = [0u32; 4096];
        let mut used = 0;
        if EnumProcesses(ids.as_mut_ptr(), size_of_val(&ids) as u32, &mut used) != 0 {
            out.push(format!("Running programs: {}", used as usize / size_of::<u32>()));
        }
    }
    Ok(out)
}
