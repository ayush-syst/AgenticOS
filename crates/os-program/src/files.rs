//! The program that keeps the files. Everybody who asks sees only the folders on its list.
//!
//! A request is some numbers and then bytes. The first number says what. The answer begins with 0, or
//! with the number of a Linux error.
use crate::manager::{Service, serve};
use crate::tree::{BAD_NUMBER, CLOSED, Kind, READ_ONLY, Tree, View, WRONG, view};
use crate::{Answer, Handle, now, pack, unpack};
use alloc::vec;
use alloc::vec::Vec;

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
    /// (number)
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
    /// -> bytes for all, free bytes
    SPACE = 16,
    /// (path of a folder or a file, need to change) -> nothing
    MAY = 17,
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
}

struct Client {
    channel: u32,
    may: View,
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
}

/// `most`: so much memory for files. `start`: when the computer started, since 1970.
pub fn run(control: &Handle, [most, start]: [u64; 2]) -> Answer<()> {
    let mut tree = Tree::new(most as usize);
    let all = view("/=w");
    let begin = now() + start;
    for (folder, rights) in [("/tmp", 0o1777), ("/run", 0o755), ("/data", 0o700), ("/home", 0o755), ("/home/Mascot", 0o755)] {
        let _ = tree.make_folder(&all, folder.as_bytes(), rights, begin);
    }
    serve(control, &mut Files { tree, start, base: now() / 1000 * MOST_OPEN as u64, clients: vec![] })
}

fn both(count: u64, bytes: &[u8]) -> Result<(&[u8], &[u8]), u64> {
    bytes.split_at_checked(count as usize).ok_or(WRONG)
}

impl Files {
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
                let one = Some(Open { node, change, read: has(how::READ), write: has(how::WRITE), list });
                if number == c.open.len() { c.open.push(one) } else { c.open[number] = one }
                Ok(pack(&[base + number as u64, if folder { FOLDER_KIND } else { FILE }]))
            }
            CLOSE => {
                let ([n], _) = some(rest)?;
                let old = c.open.get_mut(n.wrapping_sub(base) as usize).and_then(Option::take).ok_or(BAD_NUMBER)?;
                tree.close(old.node);
                Ok(vec![])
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
                opened(n).map(|_| vec![]) // the memory is all that there is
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
                tree.rename(may, from, to, keep != 0, time).map(|()| vec![])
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
                Ok(pack(&[all, free]))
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
        self.clients.push(Client { channel: who.0, may: view(may), open: vec![] });
    }

    fn gone(&mut self, who: &Handle) {
        if let Some(at) = self.clients.iter().position(|c| c.channel == who.0) {
            let c = self.clients.swap_remove(at);
            c.open.into_iter().flatten().for_each(|o| self.tree.close(o.node));
        }
    }

    fn message(&mut self, who: &Handle, bytes: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        Some(match self.ask(who, bytes) {
            Ok(mut answer) => {
                answer.splice(0..0, [0; 8]);
                answer
            }
            Err(e) => pack(&[e]),
        })
    }
}
