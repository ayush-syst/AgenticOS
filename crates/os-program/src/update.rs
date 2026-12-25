//! Finds a newer system on another disk, and puts it into the place that is not in use. Started from a
//! recovery disk, it repairs the system disk instead. The rules are in `os-update`. Only the house may
//! ask for anything here.
use crate::clients::{Disk, Line};
use crate::disk::{MOST, SECTOR};
use crate::manager::{Service, serve};
use crate::{Answer, Handle, pack, say, unpack};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::error;
use os_update::{Broken, Disk as _, Head, System, TOO_LARGE, damaged};

/// -> 1 if we started from a recovery disk.
pub const RECOVERY: u64 = 0;
/// -> the version of a newer system or 0, and then a text: why there is something, but we can't use it.
/// On a recovery disk without a text, the system disk can be repaired.
pub const NEWS: u64 = 1;
/// This system works. There is no answer.
pub const WORKS: u64 = 2;
/// Puts the newer system in, or repairs the system disk. -> a text if it did not work.
pub const INSTALL: u64 = 3;

const KEY: Option<[u8; 32]> = os_update::key(option_env!("MASCOT_KEY"));
const PIECE: usize = 8 * MOST * SECTOR;

struct Real(Disk<'static>, bool);

impl os_update::Disk for Real {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Broken> {
        for (n, piece) in to.chunks_mut(MOST * SECTOR).enumerate() {
            piece.copy_from_slice(&self.0.read(at + (n * MOST) as u64, piece.len() / SECTOR).map_err(|_| Broken)?);
        }
        Ok(())
    }

    fn write(&mut self, at: u64, data: &[u8]) -> Result<(), Broken> {
        for (n, piece) in data.chunks(MOST * SECTOR).enumerate() {
            self.0.write(at + (n * MOST) as u64, piece).map_err(|_| Broken)?;
        }
        Ok(())
    }

    fn keep(&mut self) -> Result<(), Broken> {
        self.0.keep().map_err(|_| Broken)
    }
}

struct Update {
    recovery: bool,
    /// The system that runs, and its disk. `None`: we don't know it for sure, so nothing is written.
    own: Option<(System, Real)>,
    others: Vec<Real>,
    /// What to put in: the number of the other disk, and what is there. On a recovery disk, the one to
    /// repair.
    found: Option<(usize, Option<Head>)>,
}

/// `place`: from which one the loader started us.
pub fn run(control: &Handle, [place, recovery]: [u64; 2], manager: Handle) -> Answer<()> {
    let manager: &'static Handle = Box::leak(Box::new(manager));
    let recovery = recovery == 1;
    let (mut own, mut others) = (vec![], vec![]);
    for n in 0..8 {
        let mut disk = match Line::new(manager, &crate::format!("disk{n}")).map(Disk) {
            Ok(d) => d,
            Err(error::EMPTY) => break,
            Err(_) => continue,
        };
        let Ok((_, read_only)) = disk.info() else { continue };
        let mut disk = Real(disk, read_only);
        match KEY.and_then(|key| System::on(&mut disk, place as usize, recovery, key)) {
            Some(system) => own.push((system, disk)),
            None => others.push(disk),
        }
    }
    let own = own.pop().filter(|_| own.is_empty());
    match &own {
        Some((system, _)) => say!("version: {}", system.version()),
        None => say!("update: this disk has no place for one"),
    }
    serve(control, &mut Update { recovery, own, others, found: None })
}

impl Update {
    fn news(&mut self) -> (u32, &'static str) {
        self.found = None;
        let Some((system, own)) = &mut self.own else {
            return (0, if self.recovery { "I am not sure which disk is the recovery disk. Please connect only one." } else { "" });
        };
        if self.recovery {
            let mut ours = vec![];
            for (n, disk) in self.others.iter_mut().enumerate() {
                let mut first = [0; SECTOR];
                if disk.read(0, &mut first).is_ok() && damaged(&first).is_some() {
                    ours.push(n);
                }
            }
            return match ours[..] {
                [] => (0, "I found no system disk of mine."),
                [n] if self.others[n].1 => (0, "The system disk can't be changed."),
                [n] => {
                    self.found = Some((n, None));
                    (0, "")
                }
                _ => (0, "I found two system disks. Please connect only the one that you want to repair."),
            };
        }
        if own.1 {
            return (0, "");
        }
        let mut large = false;
        let mut room = vec![0; PIECE];
        for (n, disk) in self.others.iter_mut().enumerate() {
            match system.newer(own, disk, &mut room) {
                Ok(Some(head)) if self.found.as_ref().and_then(|f| f.1.as_ref()).is_none_or(|f| f.version < head.version) => self.found = Some((n, Some(head))),
                Ok(_) => {}
                Err(why) => {
                    say!("update: refused, {why}");
                    large |= why == TOO_LARGE;
                }
            }
        }
        match &self.found {
            Some((_, Some(head))) => (head.version, ""),
            _ => (0, if large { TOO_LARGE } else { "" }),
        }
    }

    fn install(&mut self) -> Result<(), &'static str> {
        const GONE: &str = "it is not there any more";
        if self.found.is_none() {
            self.news(); // perhaps this program is a new one
        }
        let ((n, head), (system, own)) = (self.found.take().ok_or(GONE)?, self.own.as_mut().ok_or(GONE)?);
        let mut room = vec![0; PIECE];
        match head {
            Some(head) => system.install(own, &mut self.others[n], &head, &mut room),
            None => system.repair(own, &mut self.others[n], &mut room),
        }
    }
}

impl Service for Update {
    fn message(&mut self, _: &Handle, bytes: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        let (number, text) = match unpack::<1>(bytes)?.0[0] {
            RECOVERY => (self.recovery.into(), ""),
            NEWS => self.news(),
            WORKS => {
                if let Some((system, own)) = &mut self.own
                    && !own.1
                    && system.works(own).is_err()
                {
                    say!("update: a disk made a mistake");
                }
                return None;
            }
            INSTALL => (0, self.install().err().unwrap_or("")),
            _ => return None,
        };
        let mut answer = pack(&[number.into()]);
        answer.extend(text.as_bytes());
        Some(answer)
    }
}

/// Reads an answer.
pub fn answer(bytes: &[u8]) -> Option<(u64, String)> {
    unpack::<1>(bytes).map(|([n], text)| (n, String::from_utf8_lossy(text).into()))
}
