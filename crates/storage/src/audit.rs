use crate::{Vault, protect};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

/// One line of the log. `hash` covers everything else, including the hash of the line before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub time: chrono::DateTime<chrono::Local>,
    /// 0 when it belongs to no task.
    pub task: u64,
    /// "asked", "plan", "used", "approved", "refused", "files", "paid", "result", "settings"
    pub kind: String,
    pub text: String,
    pub prev: String,
    pub hash: String,
}

impl Entry {
    fn fingerprint(&self) -> String {
        let all = serde_json::to_string(&(self.seq, self.time.to_rfc3339(), self.task, &self.kind, &self.text, &self.prev));
        Sha256::digest(all.expect("plain values")).iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Adds lines and never changes old ones.
pub struct AuditLog {
    vault: Vault,
    file: PathBuf,
    seq: u64,
    last: String,
}

impl AuditLog {
    pub fn open(vault: &Vault) -> Result<AuditLog, String> {
        let file = vault.dir().join("audit.log");
        let text = fs::read_to_string(&file).unwrap_or_default();
        // A line cut short by a power cut is skipped here and shows up in `read`.
        let last = text.lines().rev().find_map(|l| decode(l).ok());
        if !text.is_empty() && !text.ends_with('\n') {
            append(&file, "\n")?;
        }
        let (seq, last) = last.map_or((0, String::new()), |e| (e.seq, e.hash));
        Ok(AuditLog { vault: vault.clone(), file, seq, last })
    }

    pub fn add(&mut self, task: u64, kind: &str, text: &str) -> Result<(), String> {
        let mut e = Entry {
            seq: self.seq + 1,
            time: chrono::Local::now(),
            task,
            kind: kind.into(),
            text: text.into(),
            prev: self.last.clone(),
            hash: String::new(),
        };
        e.hash = e.fingerprint();
        let json = serde_json::to_vec(&e).map_err(|e| e.to_string())?;
        append(&self.file, &(BASE64_STANDARD.encode(protect::encrypt(&json)?) + "\n"))?;
        (self.seq, self.last) = (e.seq, e.hash);
        // Kept apart, so cutting lines off the end is noticed too.
        self.vault.save("audit-head", &(self.seq, &self.last))
    }

    /// All lines, and whether the chain is whole.
    // ponytail: reads the whole file each time. Split by month when that gets slow.
    pub fn read(&self) -> (Vec<Entry>, bool) {
        let text = fs::read_to_string(&self.file).unwrap_or_default();
        let mut ok = true;
        let mut out: Vec<Entry> = vec![];
        for line in text.lines() {
            let Ok(e) = decode(line) else {
                ok = false;
                continue;
            };
            let (seq, prev) = out.last().map_or((0, ""), |p| (p.seq, &p.hash));
            ok &= e.seq == seq + 1 && e.prev == prev && e.hash == e.fingerprint();
            out.push(e);
        }
        // The log may be one line ahead of the head after a power cut, never behind it.
        match self.vault.load::<(u64, String)>("audit-head") {
            Ok(Some((seq, hash))) => ok &= out.iter().any(|e| e.seq == seq && e.hash == hash),
            Ok(None) => ok &= out.is_empty(),
            Err(_) => ok = false,
        }
        (out, ok)
    }
}

fn append(file: &PathBuf, text: &str) -> Result<(), String> {
    let go = || {
        let mut f = fs::OpenOptions::new().create(true).append(true).open(file)?;
        f.write_all(text.as_bytes())?;
        f.sync_data()
    };
    go().map_err(|e: std::io::Error| format!("I can't write the log: {e}"))
}

fn decode(line: &str) -> Result<Entry, String> {
    let raw = BASE64_STANDARD.decode(line).map_err(|e| e.to_string())?;
    serde_json::from_slice(&protect::decrypt(&raw)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_tampering_shows() {
        let t = tempfile::tempdir().unwrap();
        let v = Vault::open(t.path()).unwrap();
        let mut log = AuditLog::open(&v).unwrap();
        for i in 0..4 {
            log.add(1, "used", &format!("step {i}")).unwrap();
        }
        let mut log = AuditLog::open(&v).unwrap();
        log.add(2, "used", "after a restart").unwrap();
        let (all, ok) = log.read();
        assert!(ok && all.len() == 5 && all[4].seq == 5);

        let file = t.path().join("audit.log");
        let good = fs::read_to_string(&file).unwrap();
        let lines: Vec<_> = good.lines().collect();
        let mut fake = decode(lines[2]).unwrap();
        fake.text = "nothing happened".into();
        let fake = BASE64_STANDARD.encode(protect::encrypt(&serde_json::to_vec(&fake).unwrap()).unwrap());
        for (what, bad) in [
            ("first line removed", lines[1..].to_vec()),
            ("middle line removed", [&lines[..2], &lines[3..]].concat()),
            ("end cut off", lines[..4].to_vec()),
            ("line changed", [&lines[..2], &[fake.as_str()], &lines[3..]].concat()),
            ("lines swapped", vec![lines[1], lines[0], lines[2], lines[3], lines[4]]),
            ("everything removed", vec![]),
        ] {
            fs::write(&file, bad.join("\n") + "\n").unwrap();
            assert!(!log.read().1, "{what}");
        }
        fs::write(&file, &good).unwrap();
        assert!(log.read().1);
    }
}
