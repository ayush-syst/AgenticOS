//! Everything the agent keeps, encrypted for this Windows user.
mod audit;
mod protect;

pub use audit::{AuditLog, Entry};
pub use protect::{Label, set_label};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Named, encrypted files. Each save keeps the previous copy as a backup.
#[derive(Clone)]
pub struct Vault {
    dir: PathBuf,
    sealed: Arc<RwLock<bool>>,
}

impl Vault {
    /// Boxed-in code (low integrity) can neither read nor change this folder.
    pub fn open(dir: &Path) -> Result<Vault, String> {
        fs::create_dir_all(dir).map_err(|e| format!("I can't create {}: {e}", dir.display()))?;
        set_label(dir, Label::Private)?;
        Ok(Vault::at(dir))
    }

    /// For reading what the service saved. Makes and changes nothing.
    pub fn at(dir: &Path) -> Vault {
        Vault { dir: dir.into(), sealed: Arc::default() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Nothing can be saved after this, by any copy of this vault.
    pub fn seal(&self) {
        *self.sealed.write().unwrap_or_else(|e| e.into_inner()) = true;
    }

    fn file(&self, name: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{name}.{ext}"))
    }

    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> Result<(), String> {
        let sealed = self.sealed.read().unwrap_or_else(|e| e.into_inner());
        if *sealed {
            return Err(format!("I could not save {name}: all data is being deleted."));
        }
        let go = || -> Result<(), Box<dyn std::error::Error>> {
            let data = protect::encrypt(&serde_json::to_vec(value)?)?;
            let (new, now, old) = (self.file(name, "new"), self.file(name, "bin"), self.file(name, "bak"));
            let mut f = fs::File::create(&new)?;
            f.write_all(&data)?;
            f.sync_all()?;
            drop(f);
            if now.exists() {
                fs::rename(&now, &old)?;
            }
            fs::rename(&new, &now)?;
            Ok(())
        };
        go().map_err(|e| format!("I could not save {name}: {e}"))
    }

    /// `Ok(None)` means it was never saved. Falls back to the backup when a save was cut short.
    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        let read = |ext| -> Result<Option<T>, String> {
            match fs::read(self.file(name, ext)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
                Ok(raw) => serde_json::from_slice(&protect::decrypt(&raw)?).map(Some).map_err(|e| e.to_string()),
            }
        };
        match read("bin") {
            Ok(Some(v)) => Ok(Some(v)),
            Ok(None) => read("bak"),
            Err(e) => Err(format!("The saved {name} is damaged: {e}")),
        }
    }

    pub fn load_backup<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&protect::decrypt(&fs::read(self.file(name, "bak")).ok()?).ok()?).ok()
    }

    pub fn delete(&self, name: &str) {
        for ext in ["bin", "bak", "new"] {
            let _ = fs::remove_file(self.file(name, ext));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Preference,
    Person,
    Project,
    Address,
    Recurring,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: u64,
    pub kind: MemoryKind,
    pub text: String,
    /// Private notes are never sent anywhere without a yes.
    pub private: bool,
    pub when: chrono::DateTime<chrono::Local>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_encrypted_and_survives_a_cut_short_save() {
        let t = tempfile::tempdir().unwrap();
        let v = Vault::open(t.path()).unwrap();
        assert_eq!(v.load::<String>("x").unwrap(), None);
        v.save("x", &"zebra one").unwrap();
        v.save("x", &"zebra two").unwrap();
        assert_eq!(v.load::<String>("x").unwrap().unwrap(), "zebra two");
        let raw = fs::read(t.path().join("x.bin")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("zebra"));

        // Power cut between the two renames.
        fs::remove_file(t.path().join("x.bin")).unwrap();
        assert_eq!(v.load::<String>("x").unwrap().unwrap(), "zebra one");

        // Damage is reported, never read as "nothing saved".
        fs::write(t.path().join("x.bin"), b"junk").unwrap();
        assert!(v.load::<String>("x").is_err());
        assert_eq!(v.load_backup::<String>("x").unwrap(), "zebra one");
    }
}
