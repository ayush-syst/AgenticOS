//! The program that keeps the files. Everybody who asks sees only the folders on its list.
//!
//! A request is some numbers and then bytes. The first number says what. The answer begins with 0, or
//! with the number of a Linux error.
//!
//! With a disk of ours, `/data` and `/home` are on it. They are there after the right password.
use crate::clients::Disk;
use crate::disk::SECTOR;
use crate::manager::{Service, serve};
use crate::store::{self, Blocks, Store};
use crate::tree::{BAD_NUMBER, BROKEN, CLOSED, Kind, READ_ONLY, Tree, View, WRONG, view};
use crate::{Answer, Handle, format, now, pack, say, send, unpack};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use disk_keys::{Keys, Kind as Mark, OURS};
use os_core::abi::{NEVER, SECOND, error, right};
use os_core::pages::PAGE;

macro_rules! numbers {
    ($($(#[$what:meta])* $name:ident = $n:expr,)*) => { $($(#[$what])* pub const $name: u64 = $n;)* };
}
numbers! {
    /// (flags, rights), path -> number, kind
    OPEN = 0,
    /// (number)
    CLOSE = 1,
    /// (number, place, count) -> bytes
    READ = 2,
    /// (number, place or `AT_END`), bytes -> new place
    WRITE = 3,
    /// (number or `BY_PATH`, follow), path -> see `Facts`
    LOOK = 4,
    /// (number, size)
    CUT = 5,
    /// (number, or `BY_PATH` for all)
    KEEP = 6,
    /// (number, bytes in the answer), the name before -> for each: thing, kind, length of the name, name
    LIST = 7,
    /// (rights), path
    FOLDER = 8,
    /// (1 for a folder), path
    REMOVE = 9,
    /// (keep what is there, length of the first), both paths
    RENAME = 10,
    /// (length of the first), both paths
    LINK = 11,
    /// (length of the first), what it leads to, and its path
    SOFT_LINK = 12,
    /// path -> what it leads to
    READ_LINK = 13,
    /// (number or `BY_PATH`, rights), path
    RIGHTS = 14,
    /// (number or `BY_PATH`, time or `NOW`, follow), path
    TIME = 15,
    /// -> bytes for all, free bytes, 1 if it is a disk
    SPACE = 16,
    /// (path of a folder or a file, need to change) -> nothing
    MAY = 17,
    /// -> see `state`
    STATE = 18,
    /// password or code -> 1 if it was the code, and the key for the agent's own files
    UNLOCK = 19,
    /// (length of the first), a new password and a new code -> the key for the agent's own files
    NEW_KEYS = 20,
    /// (number, 0: nobody's, 1: ours and of others who only read, 2: ours alone)
    LOCK = 21,
}

/// What the disk is like. Whoever has "keys" among its rights can ask, and change it.
pub mod state {
    pub const NONE: u64 = 0;
    pub const NEW: u64 = 1;
    pub const LOCKED: u64 = 2;
    pub const OPEN: u64 = 3;
    /// It is ours, but it is damaged or can't be changed.
    pub const BAD: u64 = 4;
}

pub const AT_END: u64 = u64::MAX;
pub const BY_PATH: u64 = u64::MAX;
pub const NOW: u64 = u64::MAX;

pub mod how {
    pub const WRITE: u64 = 1;
    /// Make it if it is not there.
    pub const NEW: u64 = 2;
    /// It must not be there.
    pub const ONLY_NEW: u64 = 4;
    pub const EMPTY: u64 = 8;
    /// Not the thing that a link leads to.
    pub const NO_LINK: u64 = 16;
    pub const READ: u64 = 32;
}

pub const FILE: u64 = 0;
pub const FOLDER_KIND: u64 = 1;
pub const LINK_KIND: u64 = 2;

/// The numbers in the answer to `LOOK`.
pub struct Facts {
    pub node: u64,
    pub kind: u64,
    pub mode: u64,
    pub names: u64,
    pub size: u64,
    pub time: u64,
}

impl Facts {
    /// A file of our system. Everybody who sees it can read it.
    pub fn of_system(size: usize) -> Facts {
        Facts { node: 1, kind: FILE, mode: 0o444, names: 1, size: size as u64, time: 0 }
    }

    pub fn read(bytes: &[u8]) -> Option<Facts> {
        unpack(bytes).map(|([node, kind, mode, names, size, time], _)| Facts { node, kind, mode, names, size, time })
    }
}

/// So many bytes at once.
pub const MOST: usize = 60 << 10;
/// So many open files for one program.
const MOST_OPEN: usize = 1024;

struct Open {
    node: u64,
    read: bool,
    write: bool,
    list: bool,
    /// Its rights and its time can be changed.
    change: bool,
    /// See `LOCK`.
    lock: u64,
}

struct Client {
    channel: u32,
    may: View,
    keys: bool,
    open: Vec<Option<Open>>,
}

struct Files {
    tree: Tree,
    /// The time when the computer started.
    start: u64,
    /// The numbers of open files begin here. After a restart it is another one, so nobody gets another
    /// file with an old number.
    base: u64,
    clients: Vec<Client>,
    disk: Real,
    state: u64,
    first: [u8; SECTOR],
    /// The key of the open disk goes there, so the next one of us gets it after a mistake.
    control: Handle,
    /// When something has to be saved in any case.
    save: u64,
    /// Somebody has typed the code, or the password again while the disk was open. So the password may be
    /// changed, once. To open the disk with the password is not enough: that was perhaps long ago.
    known: Option<Keys>,
}

/// The disk itself, and its number of blocks. `None`: there is none.
#[derive(Clone)]
struct Real(Rc<RefCell<Option<Disk<'static>>>>, u64);

const SECTORS: u64 = (PAGE / SECTOR) as u64;

impl Real {
    fn with<T>(&self, what: impl FnOnce(&mut Disk<'static>) -> Answer<T>) -> Result<T, u64> {
        what(self.0.borrow_mut().as_mut().ok_or(BROKEN)?).map_err(|_| BROKEN)
    }
}

impl Blocks for Real {
    fn count(&self) -> u64 {
        self.1
    }

    fn read(&mut self, first: u64, count: usize) -> store::Answer<Vec<u8>> {
        self.with(|d| d.read(first * SECTORS, count * SECTORS as usize))
    }

    fn write(&mut self, first: u64, data: &[u8]) -> store::Answer<()> {
        self.with(|d| d.write(first * SECTORS, data))
    }

    fn keep(&mut self) -> store::Answer<()> {
        self.with(Disk::keep)
    }
}

/// The first disk with our mark. Of all others only the first sector is read. If there is none, but one
/// that we can't read, that is perhaps ours. So it is not `NONE`: else new files would only be in memory.
fn find_disk(manager: &'static Handle) -> (Real, u64, [u8; SECTOR]) {
    let mut none = state::NONE;
    for n in 0..8 {
        let mut d = match Disk::new(manager, &format!("disk{n}")) {
            Ok(d) => d,
            Err(error::EMPTY) => break, // there are no more
            Err(_) => {
                none = state::BAD;
                continue;
            }
        };
        let (Ok(first), Ok((sectors, read_only))) = (d.read(0, 1), d.info()) else {
            none = state::BAD;
            continue;
        };
        let Ok(first) = <[u8; SECTOR]>::try_from(first) else { continue };
        let state = match disk_keys::kind(&first, OURS) {
            Some(_) if read_only => state::BAD,
            Some(Mark::New) => state::NEW,
            Some(Mark::Locked) => state::LOCKED,
            None => continue,
        };
        return (Real(Rc::new(RefCell::new(Some(d))), sectors / SECTORS), state, first);
    }
    (Real(Rc::default(), 0), none, [0; SECTOR])
}

const FOLDERS: [(&str, u64); 3] = [("/data", 0o700), ("/home", 0o755), ("/home/Mascot", 0o755)];
/// So long a change can wait before it is saved. Nobody waits for it: whoever has to be sure says `KEEP`.
const LATER: u64 = SECOND;

/// `most`: so much memory for files. `start`: when the computer started, since 1970. `key`: the disk was
/// open before, with this one. `manager`: who gives us the disks.
pub fn run(control: &Handle, [most, start]: [u64; 2], key: &[u8], manager: Handle) -> Answer<()> {
    let mut tree = Tree::new(most as usize);
    let all = view("/=w");
    let begin = now() + start;
    let (disk, state, first) = find_disk(Box::leak(Box::new(manager)));
    let memory = if state == state::NONE { &FOLDERS[..] } else { &[] };
    for (folder, rights) in [("/tmp", 0o1777), ("/run", 0o755), ("/dev", 0o755), ("/sys", 0o755)].iter().chain(memory) {
        let _ = tree.make_folder(&all, folder.as_bytes(), *rights, begin);
    }
    tree.closed = state != state::NONE;
    let mut f = Files { tree, start, base: now() / 1000 * MOST_OPEN as u64, clients: vec![], disk, state, first, control: control.copy(right::ALL)?, save: NEVER, known: None };
    if let Ok(key) = key.try_into()
        && f.open(key).is_err()
    {
        f.state = state::BAD;
    }
    say!("the disk {}", ["is not there", "is new", "is locked", "is open", "can't be used"][f.state as usize]);
    serve(control, &mut f)
}

fn both(count: u64, bytes: &[u8]) -> Result<(&[u8], &[u8]), u64> {
    bytes.split_at_checked(count as usize).ok_or(WRONG)
}

/// The key for the blocks, and the one for the agent's own files.
fn parts(keys: &Keys) -> (&[u8; 32], &[u8]) {
    (keys.disk().first_chunk().expect("it is longer"), keys.storage())
}

fn random(to: &mut [u8]) -> Result<(), String> {
    crate::random(to).map_err(|_| "there are no random numbers".into())
}

impl Files {
    /// Shows what is on the disk.
    fn open(&mut self, key: &[u8; 32]) -> Result<(), u64> {
        let (store, records) = Store::open(Box::new(self.disk.clone()), key)?;
        self.tree.use_old(store, &records)?;
        self.is_open(key);
        Ok(())
    }

    fn is_open(&mut self, key: &[u8; 32]) {
        self.state = state::OPEN;
        // If this fails, somebody has to type the password again after a mistake of ours.
        let _ = send(&self.control, key, vec![]);
    }

    fn unlock(&mut self, typed: &[u8]) -> Result<Vec<u8>, u64> {
        if ![state::LOCKED, state::OPEN].contains(&self.state) {
            return Err(WRONG);
        }
        let typed = core::str::from_utf8(typed).map_err(|_| CLOSED)?;
        let (keys, by_code) = Keys::open(&self.first, typed).map_err(|_| BROKEN)?.ok_or(CLOSED)?;
        let (key, storage) = parts(&keys);
        let again = self.state == state::OPEN;
        if !again {
            self.open(key).inspect_err(|_| self.state = state::BAD)?;
        }
        let answer = [&pack(&[by_code.into()]), storage].concat();
        self.known = (again || by_code).then_some(keys);
        Ok(answer)
    }

    /// The new password and code count from now on. A new disk is set up first.
    fn new_keys(&mut self, password: &[u8], code: &[u8]) -> Result<Vec<u8>, u64> {
        let (Ok(password), Ok(code)) = (core::str::from_utf8(password), core::str::from_utf8(code)) else { return Err(WRONG) };
        let keys = match self.state {
            state::NEW => Keys::new(random).map_err(|_| BROKEN)?,
            // See `known`.
            state::OPEN => self.known.take().ok_or(CLOSED)?,
            _ => return Err(WRONG),
        };
        let sector = keys.seal(OURS, password, code, random).map_err(|_| WRONG)?;
        let (key, storage) = parts(&keys);
        if self.state == state::NEW {
            let store = Store::format(Box::new(self.disk.clone()), key)?;
            self.tree.use_new(store, &FOLDERS, self.start + now()).inspect_err(|_| self.state = state::BAD)?;
        }
        // The keys come last. After a power cut before that, the disk is still new.
        if let Err(e) = self.disk.with(|d| d.write(0, &sector).and_then(|()| d.keep())) {
            // Without the keys on it, nobody could open a new disk again. So nothing goes there.
            if self.state == state::NEW {
                self.tree.stop_saving();
                self.state = state::BAD;
            }
            return Err(e);
        }
        self.first = sector;
        if self.state == state::NEW {
            self.is_open(key);
        }
        Ok(storage.to_vec())
    }

    fn ask(&mut self, who: &Handle, bytes: &[u8]) -> Result<Vec<u8>, u64> {
        fn some<const N: usize>(bytes: &[u8]) -> Result<([u64; N], &[u8]), u64> {
            unpack(bytes).ok_or(WRONG)
        }
        let time = self.start + now();
        let Files { tree, clients, base, .. } = self;
        let base = *base;
        let c = clients.iter_mut().find(|c| c.channel == who.0).ok_or(CLOSED)?;
        let may = &c.may;
        let opened = |n: u64| c.open.get(n.wrapping_sub(base) as usize).and_then(Option::as_ref).ok_or(BAD_NUMBER);
        let writes = |n: u64| opened(n).and_then(|o| if o.write { Ok(o.node) } else { Err(WRONG) });
        let changes = |n: u64| opened(n).and_then(|o| if o.change { Ok(o.node) } else { Err(READ_ONLY) });
        let ([what], rest) = some(bytes)?;
        if [STATE, UNLOCK, NEW_KEYS].contains(&what) {
            if !c.keys {
                return Err(CLOSED);
            }
            return match what {
                STATE => Ok(pack(&[self.state])),
                UNLOCK => self.unlock(rest),
                _ => {
                    let ([count], texts) = some(rest)?;
                    let (password, code) = both(count, texts)?;
                    self.new_keys(password, code)
                }
            };
        }
        if what == LOCK {
            let ([n, kind], _) = some(rest)?;
            let node = opened(n)?.node;
            let place = n.wrapping_sub(base) as usize;
            let others = clients.iter().flat_map(|c| c.open.iter().enumerate().map(move |(at, o)| ((c.channel, at), o)));
            let mut others = others.filter(|(who_, _)| *who_ != (who.0, place)).filter_map(|(_, o)| o.as_ref()).filter(|o| o.node == node);
            if others.any(|o| o.lock * kind > 1) {
                return Err(11);
            }
            if let Some(o) = clients.iter_mut().find(|c| c.channel == who.0).and_then(|c| c.open[place].as_mut()) {
                o.lock = kind;
            }
            return Ok(vec![]);
        }
        match what {
            OPEN => {
                let ([flags, mode], path) = some(rest)?;
                let has = |f| flags & f != 0;
                let number = c.open.iter().position(Option::is_none).unwrap_or(c.open.len());
                if number >= MOST_OPEN {
                    return Err(24);
                }
                let new = (flags & (how::NEW | how::ONLY_NEW) != 0).then_some((mode, has(how::ONLY_NEW)));
                let write = has(how::WRITE) || has(how::EMPTY);
                // A link is something that is there already.
                let (node, list) = tree.open(may, path, !has(how::NO_LINK) && !has(how::ONLY_NEW), write, new, time)?;
                if has(how::EMPTY)
                    && let Err(e) = tree.cut(node, 0, time)
                {
                    tree.close(node);
                    return Err(e);
                }
                let folder = matches!(tree.node(node)?.kind, Kind::Folder(_));
                let change = tree.may_change(may, path, !has(how::NO_LINK)).is_ok();
                let one = Some(Open { node, change, read: has(how::READ), write: has(how::WRITE), list, lock: 0 });
                if number == c.open.len() { c.open.push(one) } else { c.open[number] = one }
                Ok(pack(&[base + number as u64, if folder { FOLDER_KIND } else { FILE }]))
            }
            CLOSE => {
                let ([n], _) = some(rest)?;
                let old = c.open.get_mut(n.wrapping_sub(base) as usize).and_then(Option::take).ok_or(BAD_NUMBER)?;
                tree.close(old.node);
                // Not all programs say `KEEP`. A file that is ready should stay.
                if old.write { tree.save_for(old.node).map(|()| vec![]) } else { Ok(vec![]) }
            }
            READ => {
                let ([n, at, count], _) = some(rest)?;
                let o = opened(n)?;
                if !o.read {
                    return Err(BAD_NUMBER);
                }
                tree.read(o.node, at, (count as usize).min(MOST))
            }
            WRITE => {
                let ([n, at], bytes) = some(rest)?;
                let node = writes(n).map_err(|_| BAD_NUMBER)?;
                tree.write(node, (at != AT_END).then_some(at), bytes, time).map(|end| pack(&[end]))
            }
            LOOK => {
                let ([n, follow], path) = some(rest)?;
                let node = if n == BY_PATH { tree.look(may, path, follow != 0)? } else { opened(n)?.node };
                let one = tree.node(node)?;
                let (kind, size) = match &one.kind {
                    Kind::File { size, .. } => (FILE, *size),
                    Kind::Folder(_) => (FOLDER_KIND, 4096),
                    Kind::Link(to) => (LINK_KIND, to.len() as u64),
                };
                Ok(pack(&[node, kind, one.mode, one.names, size, one.time]))
            }
            CUT => {
                let ([n, size], _) = some(rest)?;
                tree.cut(writes(n)?, size, time).map(|()| vec![])
            }
            KEEP => {
                let ([n], _) = some(rest)?;
                if n == BY_PATH { tree.save() } else { tree.save_for(opened(n)?.node) }.map(|()| vec![])
            }
            LIST => {
                let ([n, most], after) = some(rest)?;
                let o = opened(n)?;
                if !o.list {
                    return Err(CLOSED);
                }
                let mut out = vec![];
                for (name, node) in tree.list(o.node, (!after.is_empty()).then_some(after))? {
                    let kind = match tree.node(node)?.kind {
                        Kind::File { .. } => FILE,
                        Kind::Folder(_) => FOLDER_KIND,
                        Kind::Link(_) => LINK_KIND,
                    };
                    if out.len() + 24 + name.len() > (most as usize).min(MOST) {
                        break;
                    }
                    out.extend(pack(&[node, kind, name.len() as u64]));
                    out.extend(name);
                }
                Ok(out)
            }
            FOLDER => {
                let ([mode], path) = some(rest)?;
                tree.make_folder(may, path, mode, time).map(|()| vec![])
            }
            REMOVE => {
                let ([folder], path) = some(rest)?;
                tree.remove(may, path, folder != 0, time).map(|()| vec![])
            }
            RENAME => {
                let ([keep, count], paths) = some(rest)?;
                let (from, to) = both(count, paths)?;
                tree.rename(may, from, to, keep != 0, time)?;
                let node = tree.look(may, to, false)?;
                tree.save_for(node).map(|()| vec![])
            }
            LINK | SOFT_LINK => {
                let ([count], paths) = some(rest)?;
                let (from, to) = both(count, paths)?;
                if what == LINK { tree.link(may, from, to, time) } else { tree.make_link(may, to, from, time) }.map(|()| vec![])
            }
            READ_LINK => tree.read_link(may, rest),
            RIGHTS => {
                let ([n, mode], path) = some(rest)?;
                let node = if n == BY_PATH { tree.may_change(may, path, true)? } else { changes(n)? };
                tree.set_mode(node, mode).map(|()| vec![])
            }
            TIME => {
                let ([n, new, follow], path) = some(rest)?;
                let node = if n == BY_PATH { tree.may_change(may, path, follow != 0)? } else { changes(n)? };
                tree.set_time(node, if new == NOW { time } else { new }).map(|()| vec![])
            }
            SPACE => {
                let (all, free) = tree.space();
                Ok(pack(&[all, free, (self.state == state::OPEN).into()]))
            }
            MAY => {
                let ([change], path) = some(rest)?;
                if change != 0 { tree.may_change(may, path, true) } else { tree.look(may, path, true) }.map(|_| vec![])
            }
            _ => Err(WRONG),
        }
    }
}

impl Service for Files {
    fn comes(&mut self, who: &Handle, may: &str) {
        let keys = may.split_whitespace().any(|w| w == "keys");
        self.clients.push(Client { channel: who.0, may: view(may), keys, open: vec![] });
    }

    fn gone(&mut self, who: &Handle) {
        if let Some(at) = self.clients.iter().position(|c| c.channel == who.0) {
            let c = self.clients.swap_remove(at);
            c.open.into_iter().flatten().for_each(|o| self.tree.close(o.node));
        }
    }

    fn until(&self) -> u64 {
        self.save
    }

    fn late(&mut self) {
        self.save = NEVER;
        if self.tree.save().is_err() {
            say!("the disk can't save any more");
        }
    }

    fn message(&mut self, who: &Handle, bytes: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        let answer = self.ask(who, bytes);
        self.save = if !self.tree.unsaved() { NEVER } else { self.save.min(now() + LATER) };
        Some(match answer {
            Ok(mut answer) => {
                answer.splice(0..0, [0; 8]);
                answer
            }
            Err(e) => pack(&[e]),
        })
    }
}
