use crate::{WRONG_PERMIT, wide};
use policy_engine::{Action, Permit, resolve};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
};

const MAX_READ: u64 = 1_000_000;

/// The place must still be the one that was approved. A link may have been swapped in since.
fn same_place(path: &Path) -> Result<(), String> {
    if resolve(path)? == path { Ok(()) } else { Err(format!("{} moved while I was working, so I stopped.", path.display())) }
}

pub fn read(permit: &Permit) -> Result<String, String> {
    let Action::ReadFile { path } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    same_place(path)?;
    let go = || {
        let mut raw = vec![];
        fs::File::open(path)?.take(MAX_READ + 1).read_to_end(&mut raw)?;
        Ok(raw)
    };
    let raw = go().map_err(|e: std::io::Error| format!("I can't read {}: {e}", path.display()))?;
    if raw.len() as u64 > MAX_READ {
        return Err(format!("{} is too big for me to read (over 1 MB).", path.display()));
    }
    if raw.contains(&0) {
        return Err(format!("{} is not a text file, so I can't read it yet.", path.display()));
    }
    Ok(String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}').to_string())
}

/// Folder names end with a backslash.
pub fn list(permit: &Permit) -> Result<Vec<String>, String> {
    let Action::ListFolder { path } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    let dir = fs::read_dir(path).map_err(|e| format!("I can't look inside {}: {e}", path.display()))?;
    let name = |e: fs::DirEntry| e.file_name().to_string_lossy().to_string() + if e.path().is_dir() { "\\" } else { "" };
    let mut names: Vec<_> = dir.flatten().map(name).collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

pub fn write(permit: &Permit, text: &str) -> Result<(), String> {
    let Action::WriteFile { path, replace } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    same_place(path)?;
    let go = || {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        let mut how = fs::OpenOptions::new();
        // Without the user's yes, a file that appeared in the meantime is not touched.
        if *replace { how.write(true).create(true).truncate(true) } else { how.write(true).create_new(true) };
        let mut f = how.open(path)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    };
    go().map_err(|e: std::io::Error| format!("I can't save {}: {e}", path.display()))
}

/// Moves a file or folder to the Recycle Bin.
pub fn recycle(permit: &Permit) -> Result<(), String> {
    let Action::DeleteFile { path } = permit.action() else { return Err(WRONG_PERMIT.into()) };
    same_place(path)?;
    if !path.exists() {
        return Err(format!("{} does not exist.", path.display()));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use policy_engine::{Approval, Policy, Verdict};

    #[test]
    fn write_never_replaces_without_a_yes() {
        let t = tempfile::tempdir().unwrap();
        let root = resolve(t.path()).unwrap();
        let mut p = Policy::default();
        p.folders.insert(root.clone());
        let write_it = || p.check(Action::WriteFile { path: root.join("sub/a.txt"), replace: false });
        let Verdict::Allow(early) = write_it() else { panic!() };
        let Verdict::Allow(second) = write_it() else { panic!() };
        write(&early, "one").unwrap();
        assert!(write(&second, "two").is_err(), "the file appeared after the check");
        let Verdict::Ask(q) = write_it() else { panic!() };
        write(&q.approve(Approval::from_user()), "three").unwrap();

        let Verdict::Allow(r) = p.check(Action::ReadFile { path: root.join("sub/a.txt") }) else { panic!() };
        assert_eq!(read(&r).unwrap(), "three");
        assert!(write(&r, "x").is_err() && recycle(&r).is_err(), "a read permit only reads");
        let Verdict::Allow(l) = p.check(Action::ListFolder { path: root.clone() }) else { panic!() };
        assert_eq!(list(&l).unwrap(), ["sub\\"]);
    }
}
