use std::path::{Component, Path, PathBuf, Prefix};

/// The one true location of a path: links followed, `..` gone, odd spellings refused.
/// The last parts may not exist yet.
pub fn resolve(path: &Path) -> Result<PathBuf, String> {
    let bad = |why: &str| Err(format!("I can't use the path \"{}\": {why}.", path.display()));
    let mut parts = path.components();
    if cfg!(windows) {
        match parts.next() {
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) => {}
            Some(Component::Prefix(_)) => return bad("it is a network or device path"),
            _ => return bad("it has no drive letter"),
        }
    }
    if !path.is_absolute() {
        return bad("it is not a full path");
    }
    for c in parts {
        if let Component::Normal(n) = c {
            let n = n.to_string_lossy();
            let stem = n.split('.').next().unwrap_or("").trim().to_uppercase();
            let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
                || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
            if n.contains([':', '*', '?', '"', '<', '>', '|']) || n.ends_with(['.', ' ']) || device {
                return bad("Windows treats that name in a special way");
            }
        }
    }
    // Follow links in the part that exists, then add the rest.
    let mut have = path;
    let mut rest = vec![];
    let real = loop {
        match have.canonicalize() {
            Ok(p) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match (have.parent(), have.file_name()) {
                (Some(up), Some(name)) => {
                    // A link to a missing place exists itself, but its target does not.
                    if have.symlink_metadata().is_ok() {
                        return bad("it is a broken link");
                    }
                    rest.push(name);
                    have = up;
                }
                _ => return bad("the drive or folder does not exist"),
            },
            Err(e) => return bad(&e.to_string()),
        }
    };
    let text = real.to_string_lossy();
    let mut real = match text.strip_prefix(r"\\?\") {
        Some(t) if t.starts_with("UNC\\") => return bad("it is a network path"),
        Some(t) => PathBuf::from(t),
        None => real.clone(),
    };
    real.extend(rest.iter().rev());
    Ok(real)
}
