//! Files, folders and links. Some are only in memory, and some also on a disk. Who asks has a `View`:
//! the folders that it may use. The numbers of the errors are those of Linux.
//!
//! All about the files on the disk is also in memory, but not what they hold: a page that was saved is
//! read again when somebody needs it.
use crate::store::{POINTER, Pointer, Store};
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use os_core::pages::PAGE;

macro_rules! numbers {
    ($($name:ident = $n:expr),*) => { $(pub const $name: u64 = $n;)* };
}
numbers!(NOT_ALLOWED = 1, NOT_FOUND = 2, BROKEN = 5, BAD_NUMBER = 9, CLOSED = 13, EXISTS = 17, ANOTHER_DISK = 18, NOT_A_FOLDER = 20, A_FOLDER = 21, WRONG = 22, TOO_LARGE = 27, NO_SPACE = 28, READ_ONLY = 30, TOO_LONG = 36, NOT_EMPTY = 39, LOOP = 40);

pub type Answer<T> = Result<T, u64>;

/// The folders that a program may use, and if it may change something there.
pub type View = Vec<(Vec<u8>, bool)>;

/// From "/data=w /usr=r".
pub fn view(text: &str) -> View {
    text.split_whitespace().filter_map(|one| one.split_once('=')).map(|(path, how)| (path.trim_end_matches('/').into(), how == "w")).collect()
}

pub enum Page {
    Here(Box<[u8; PAGE]>),
    /// On the disk.
    There(Pointer),
}

pub enum Kind {
    File { size: u64, pages: BTreeMap<u64, Page> },
    Folder(BTreeMap<Vec<u8>, u64>),
    Link(Vec<u8>),
}

pub struct Node {
    pub kind: Kind,
    pub mode: u64,
    /// So many names it has.
    pub names: u64,
    /// So many use it. A file without a name stays until this is zero.
    pub open: u64,
    /// When it was changed, in billionths of a second since 1970.
    pub time: u64,
}

pub struct Tree {
    nodes: BTreeMap<u64, Node>,
    /// The last number of a thing that is only in memory.
    last: u64,
    /// So much memory may all of it use.
    most: usize,
    /// So many pages are in memory, and so many bytes all else needs.
    pages: usize,
    facts: usize,
    disk: Option<Disk>,
    /// Nothing new in the root. Else somebody could make "/data" in memory while the disk is locked.
    pub closed: bool,
}

/// What we know about the things on the disk, and what changed since the last save.
struct Disk {
    store: Store,
    /// The last number of a thing on the disk.
    last: u64,
    touched: bool,
    nodes: BTreeSet<u64>,
    names: BTreeSet<(u64, Vec<u8>)>,
    /// From this page on, nothing is left of what was saved.
    cuts: BTreeMap<u64, u64>,
    pages: BTreeSet<(u64, u64)>,
    /// So many pieces the list on the disk had when it was new.
    list: usize,
}

const ROOT: u64 = 1;
/// Things that are only in memory have numbers from here on, and the root.
const MEMORY: u64 = 1 << 62;

fn on_disk(node: u64) -> bool {
    node > ROOT && node < MEMORY
}

/// What we count for a name. It is never less than its record on the disk needs.
fn cost(name: &[u8]) -> usize {
    name.len() + 32
}

/// What we count for a page on the disk.
const THERE: usize = 80;
/// The kinds of records on the disk.
const NODE: u64 = 1;
const NAME: u64 = 2;
const PAGE_AT: u64 = 3;
const CUT: u64 = 4;
const GONE: u64 = 5;
/// What we count for each thing beside its bytes.
const ONE: usize = 256;
const MOST_FILE: u64 = 1 << 40;
/// Paths, and what links lead to, are not longer.
const LONGEST: usize = 4095;

fn within(outer: &[u8], inner: &[u8]) -> bool {
    inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

/// If somebody may know that this is there: it is in their folders, or on the way to one.
fn seen(who: &View, path: &[u8]) -> bool {
    who.iter().any(|(own, _)| within(own, path) || within(path, own))
}

/// Where a path leads.
struct Place {
    folder: u64,
    /// The last name. Empty for the root.
    name: Vec<u8>,
    /// Without links and "..".
    path: Vec<u8>,
    node: Option<u64>,
}

impl Tree {
    pub fn new(most: usize) -> Tree {
        let root = Node { kind: Kind::Folder(BTreeMap::new()), mode: 0o755, names: 1, open: 0, time: 0 };
        Tree { nodes: BTreeMap::from([(ROOT, root)]), last: MEMORY, most, pages: 0, facts: 0, disk: None, closed: false }
    }

    /// So many bytes there are for all, and so many are free.
    pub fn space(&self) -> (u64, u64) {
        match &self.disk {
            Some(d) => (d.store.blocks() * PAGE as u64, d.store.free().saturating_sub(d.pages.len() as u64 + self.reserve()) * PAGE as u64),
            None => (self.most as u64, (self.most - self.used()) as u64),
        }
    }

    fn used(&self) -> usize {
        self.pages * PAGE + self.facts
    }

    fn take(&mut self, size: usize) -> Answer<()> {
        if self.used().checked_add(size).is_none_or(|n| n > self.most) {
            return Err(NO_SPACE);
        }
        self.facts += size;
        Ok(())
    }

    /// So many blocks must stay free: for the list while it grows, and for a new one of all things.
    fn reserve(&self) -> u64 {
        (3 * self.facts / PAGE) as u64 + 64
    }

    /// Before a change of this thing that needs so many new pages in memory.
    fn room(&mut self, node: u64, pages: usize) -> Answer<()> {
        if on_disk(node) {
            self.may_change_disk()?;
            // Pages that are saved need no memory. And what is not needed any more is free after two saves.
            let new = self.disk.as_ref().map_or(0, |d| d.pages.len());
            if (new + pages) * PAGE > self.most / 4 || self.used() + pages * PAGE > self.most {
                self.save()?;
            }
            let full = |t: &Tree| t.disk.as_ref().is_none_or(|d| d.store.free() < d.pages.len() as u64 + pages as u64 + t.reserve());
            for _ in 0..2 {
                if full(self) {
                    self.touch();
                    self.save()?;
                }
            }
            if full(self) {
                return Err(NO_SPACE);
            }
        }
        if self.used() + pages * PAGE > self.most { Err(NO_SPACE) } else { Ok(()) }
    }

    fn may_change_disk(&self) -> Answer<()> {
        if self.disk.as_ref().is_some_and(|d| d.store.broken) { Err(READ_ONLY) } else { Ok(()) }
    }

    fn touch(&mut self) {
        if let Some(d) = &mut self.disk {
            d.touched = true;
        }
    }

    /// This has changed, and has to be saved.
    fn changed(&mut self, node: u64) {
        if on_disk(node)
            && let Some(d) = &mut self.disk
        {
            d.touched = true;
            d.nodes.insert(node);
        }
    }

    /// This name leads to something else now.
    fn renamed(&mut self, at: &Place, node: u64) {
        if on_disk(node)
            && let Some(d) = &mut self.disk
        {
            d.touched = true;
            d.names.insert((at.folder, at.name.clone()));
        }
    }

    pub fn node(&self, n: u64) -> Answer<&Node> {
        self.nodes.get(&n).ok_or(BAD_NUMBER)
    }

    fn node_mut(&mut self, n: u64) -> Answer<&mut Node> {
        self.nodes.get_mut(&n).ok_or(BAD_NUMBER)
    }

    fn inside(&self, folder: u64) -> Answer<&BTreeMap<Vec<u8>, u64>> {
        match &self.node(folder)?.kind {
            Kind::Folder(all) => Ok(all),
            _ => Err(NOT_A_FOLDER),
        }
    }

    /// Goes along a path. `follow`: also if the last part is a link. Whoever leaves what they may see
    /// gets the same error, whatever is there.
    fn walk(&self, who: &View, path: &[u8], follow: bool) -> Answer<Place> {
        if path.is_empty() {
            return Err(NOT_FOUND);
        }
        if path.len() > LONGEST {
            return Err(TOO_LONG);
        }
        // The way so far: names and folders.
        let mut way: Vec<(Vec<u8>, u64)> = vec![];
        let mut rest: Vec<Vec<u8>> = path.split(|c| *c == b'/').rev().map(Into::into).collect();
        let (mut links, mut must_be_folder) = (0, false);
        let place = |way: &[(Vec<u8>, u64)], name: &[u8], node| {
            let mut path = vec![];
            for part in way.iter().map(|w| &w.0[..]).chain([name]).filter(|n| !n.is_empty()) {
                path.push(b'/');
                path.extend(part);
            }
            Place { folder: way.last().map_or(ROOT, |w| w.1), name: name.into(), path, node }
        };
        while let Some(name) = rest.pop() {
            let last = rest.iter().all(|n| n.is_empty());
            match &name[..] {
                b"" => continue,
                b"." => {
                    must_be_folder |= last;
                    continue;
                }
                b".." => {
                    way.pop();
                    must_be_folder |= last;
                    continue;
                }
                _ => {}
            }
            if name.len() > 255 {
                return Err(TOO_LONG);
            }
            if !seen(who, &place(&way, &name, None).path) {
                return Err(CLOSED);
            }
            must_be_folder |= last && !rest.is_empty();
            let folder = way.last().map_or(ROOT, |w| w.1);
            let Some(node) = self.inside(folder)?.get(&name).copied() else {
                return if last { Ok(place(&way, &name, None)) } else { Err(NOT_FOUND) };
            };
            match &self.node(node)?.kind {
                Kind::Link(to) if !last || follow || must_be_folder => {
                    links += 1;
                    if links > 40 {
                        return Err(LOOP);
                    }
                    if to.starts_with(b"/") {
                        way.clear();
                    }
                    rest.extend(to.split(|c| *c == b'/').rev().map(<[u8]>::to_vec));
                }
                Kind::Folder(_) => way.push((name, node)),
                _ if last && !must_be_folder => return Ok(place(&way, &name, Some(node))),
                _ => return Err(NOT_A_FOLDER),
            }
        }
        // It is a folder, and the last one of the way.
        let node = way.last().map_or(ROOT, |w| w.1);
        let name = way.pop().map(|w| w.0).unwrap_or_default();
        Ok(place(&way, &name, Some(node)))
    }

    /// The same, for somebody who may not use everything. It may also look at the folders on the way
    /// to its own, but not at what else is there.
    fn find(&self, who: &View, path: &[u8], follow: bool, change: bool) -> Answer<Place> {
        let p = self.walk(who, path, follow)?;
        // The most exact folder counts.
        match who.iter().filter(|(own, _)| within(own, &p.path)).max_by_key(|(own, _)| own.len()) {
            Some((_, true)) => Ok(p),
            Some(_) if !change => Ok(p),
            Some(_) => Err(READ_ONLY),
            None if !change && who.iter().any(|(own, _)| within(&p.path, own)) => Ok(p),
            None => Err(CLOSED),
        }
    }

    /// If somebody may see what is in this folder.
    fn may_list(&self, who: &View, path: &[u8]) -> bool {
        who.iter().any(|(own, _)| within(own, path))
    }

    fn add(&mut self, at: &Place, kind: Kind, mode: u64, time: u64, disk: bool) -> Answer<u64> {
        if self.node(at.folder)?.names == 0 {
            return Err(NOT_FOUND); // the folder itself is gone
        }
        if at.folder == ROOT && self.closed && !disk {
            return Err(READ_ONLY);
        }
        let more = if let Kind::Link(to) = &kind { to.len() } else { 0 };
        self.room(at.folder, 0)?;
        self.take(ONE + cost(&at.name) + more)?;
        let last = match &mut self.disk {
            Some(d) if disk => &mut d.last,
            _ => &mut self.last,
        };
        *last += 1;
        let new = *last;
        self.nodes.insert(new, Node { kind, mode: mode & 0o7777, names: 1, open: 0, time });
        self.name(at, new, time)?;
        Ok(new)
    }

    fn name(&mut self, at: &Place, node: u64, time: u64) -> Answer<()> {
        let folder = self.node_mut(at.folder)?;
        folder.time = time;
        if let Kind::Folder(all) = &mut folder.kind {
            all.insert(at.name.clone(), node);
        }
        self.changed(at.folder);
        self.changed(node);
        self.renamed(at, node);
        Ok(())
    }

    /// Takes one name away, and the thing itself if nobody needs it any more.
    fn forget(&mut self, at: &Place, time: u64) -> Answer<()> {
        let folder = self.node_mut(at.folder)?;
        folder.time = time;
        if let Kind::Folder(all) = &mut folder.kind {
            all.remove(&at.name);
        }
        let node = at.node.ok_or(NOT_FOUND)?;
        self.node_mut(node)?.names -= 1;
        self.changed(at.folder);
        self.changed(node);
        self.renamed(at, node);
        self.sweep(node);
        Ok(())
    }

    fn sweep(&mut self, node: u64) {
        if let Some(n) = self.nodes.get(&node)
            && n.names == 0
            && n.open == 0
        {
            self.facts -= ONE + if let Kind::Link(to) = &n.kind { to.len() } else { 0 };
            if let Some(Node { kind: Kind::File { pages, .. }, .. }) = self.nodes.remove(&node) {
                pages.into_iter().for_each(|(number, page)| self.drop_page(node, number, page));
            }
            self.changed(node);
        }
    }

    fn drop_page(&mut self, node: u64, number: u64, page: Page) {
        match page {
            Page::Here(_) => {
                self.pages -= 1;
                if let Some(d) = &mut self.disk {
                    d.pages.remove(&(node, number));
                }
            }
            Page::There(p) => {
                self.facts -= THERE;
                if let Some(d) = &mut self.disk {
                    d.touched = true;
                    d.store.release(p.block);
                }
            }
        }
    }

    /// Opens a file or a folder. It stays until `close`. `write`: to change it.
    #[allow(clippy::too_many_arguments)] // it is the "open" of Linux
    pub fn open(&mut self, who: &View, path: &[u8], follow: bool, write: bool, new: Option<(u64, bool)>, time: u64) -> Answer<(u64, bool)> {
        // Whoever only may read can still open a file that is there with "make it if it is not".
        let mut p = self.find(who, path, follow, write)?;
        let mut list = true;
        let node = match (p.node, new) {
            (Some(_), Some((_, true))) => return Err(EXISTS),
            (Some(node), _) => {
                match &self.node(node)?.kind {
                    Kind::Folder(_) if write || new.is_some() => return Err(A_FOLDER),
                    Kind::Folder(_) => list = self.may_list(who, &p.path),
                    Kind::Link(_) => return Err(LOOP),
                    Kind::File { .. } => {}
                }
                node
            }
            (None, Some((mode, _))) => {
                if path.ends_with(b"/") {
                    return Err(A_FOLDER);
                }
                p = self.find(who, path, follow, true)?;
                self.add(&p, Kind::File { size: 0, pages: BTreeMap::new() }, mode, time, on_disk(p.folder))?
            }
            (None, None) => return Err(NOT_FOUND),
        };
        self.node_mut(node)?.open += 1;
        Ok((node, list))
    }

    pub fn close(&mut self, node: u64) {
        if let Some(n) = self.nodes.get_mut(&node) {
            n.open -= 1;
            self.sweep(node);
        }
    }

    pub fn look(&self, who: &View, path: &[u8], follow: bool) -> Answer<u64> {
        self.find(who, path, follow, false)?.node.ok_or(NOT_FOUND)
    }

    pub fn read(&mut self, node: u64, at: u64, count: usize) -> Answer<Vec<u8>> {
        let Tree { nodes, disk, .. } = self;
        let (size, pages) = match &nodes.get(&node).ok_or(BAD_NUMBER)?.kind {
            Kind::File { size, pages } => (*size, pages),
            Kind::Folder(_) => return Err(A_FOLDER),
            Kind::Link(_) => return Err(WRONG),
        };
        let end = at.saturating_add(count as u64).min(size);
        let mut out = vec![0; end.saturating_sub(at) as usize];
        if out.is_empty() {
            return Ok(out);
        }
        // All from the disk at once.
        let there: Vec<Pointer> = pages.range(at / PAGE as u64..=(end - 1) / PAGE as u64).filter_map(|(_, p)| if let Page::There(p) = p { Some(*p) } else { None }).collect();
        let saved = match disk {
            _ if there.is_empty() => vec![],
            Some(d) => d.store.get(&there)?,
            None => return Err(BROKEN),
        };
        let mut saved = saved.as_chunks::<PAGE>().0.iter().map(|p| &p[..]);
        let mut done = 0;
        while done < out.len() {
            let (page, from) = ((at + done as u64) / PAGE as u64, (at + done as u64) as usize % PAGE);
            let part = (PAGE - from).min(out.len() - done);
            let bytes = match pages.get(&page) {
                Some(Page::Here(p)) => Some(&p[..]),
                Some(Page::There(_)) => saved.next(),
                None => None,
            };
            if let Some(p) = bytes {
                out[done..done + part].copy_from_slice(&p[from..from + part]);
            }
            done += part;
        }
        Ok(out)
    }

    /// Writes all, or nothing. `None` as the place: at the end. Gives the new end of what it wrote.
    pub fn write(&mut self, node: u64, at: Option<u64>, bytes: &[u8], time: u64) -> Answer<u64> {
        let Kind::File { size, .. } = &self.node(node)?.kind else { return Err(WRONG) };
        let at = at.unwrap_or(*size);
        let end = at.checked_add(bytes.len() as u64).filter(|end| *end <= MOST_FILE).ok_or(TOO_LARGE)?;
        if bytes.is_empty() {
            return Ok(at);
        }
        let all = at / PAGE as u64..=(end - 1) / PAGE as u64;
        self.room(node, all.clone().count())?;
        // A page that is only changed in a part has to be here first.
        for (page, whole) in [(*all.start(), at.is_multiple_of(PAGE as u64)), (*all.end(), end.is_multiple_of(PAGE as u64))] {
            if !whole {
                self.fetch(node, page)?;
            }
        }
        for page in all.clone() {
            let Kind::File { pages, .. } = &mut self.node_mut(node)?.kind else { return Err(WRONG) };
            if !matches!(pages.get(&page), Some(Page::Here(_))) {
                let old = pages.insert(page, Page::Here(Box::new([0; PAGE])));
                self.pages += 1;
                if let Some(old) = old {
                    self.drop_page(node, page, old);
                }
            }
            if on_disk(node)
                && let Some(d) = &mut self.disk
            {
                d.pages.insert((node, page));
            }
        }
        self.changed(node);
        let n = self.node_mut(node)?;
        n.time = time;
        let Kind::File { size, pages } = &mut n.kind else { return Err(WRONG) };
        *size = end.max(*size);
        let mut done = 0;
        while done < bytes.len() {
            let (page, from) = ((at + done as u64) / PAGE as u64, (at + done as u64) as usize % PAGE);
            let part = (PAGE - from).min(bytes.len() - done);
            if let Some(Page::Here(p)) = pages.get_mut(&page) {
                p[from..from + part].copy_from_slice(&bytes[done..done + part]);
            }
            done += part;
        }
        Ok(end)
    }

    /// Brings a page from the disk into memory, if it is there.
    fn fetch(&mut self, node: u64, page: u64) -> Answer<()> {
        let Tree { nodes, disk, .. } = self;
        let Kind::File { pages, .. } = &nodes.get(&node).ok_or(BAD_NUMBER)?.kind else { return Err(WRONG) };
        let (Some(Page::There(p)), Some(d)) = (pages.get(&page), disk) else { return Ok(()) };
        let bytes: Box<[u8; PAGE]> = d.store.get(&[*p])?.into_boxed_slice().try_into().map_err(|_| BROKEN)?;
        d.pages.insert((node, page));
        let Kind::File { pages, .. } = &mut self.node_mut(node)?.kind else { return Err(WRONG) };
        let old = pages.insert(page, Page::Here(bytes));
        self.pages += 1;
        if let Some(old) = old {
            self.drop_page(node, page, old);
        }
        Ok(())
    }

    /// Makes a file longer with zeros, or shorter.
    pub fn cut(&mut self, node: u64, to: u64, time: u64) -> Answer<()> {
        if to > MOST_FILE {
            return Err(TOO_LARGE);
        }
        let Kind::File { size, .. } = &self.node(node)?.kind else { return Err(WRONG) };
        let shorter = to < *size;
        if on_disk(node) {
            self.may_change_disk()?;
        }
        if shorter && !to.is_multiple_of(PAGE as u64) {
            // This page needs a new place on the disk. If the disk is full, there is still the reserve,
            // and all changes before this one are saved now.
            match self.room(node, 1) {
                Err(e) if e != NO_SPACE => return Err(e),
                _ => {}
            }
            self.fetch(node, to / PAGE as u64)?;
        }
        let n = self.node_mut(node)?;
        n.time = time;
        let Kind::File { size, pages } = &mut n.kind else { return Err(WRONG) };
        *size = to;
        if shorter {
            let first = to.div_ceil(PAGE as u64);
            let gone = pages.split_off(&first);
            if let Some(Page::Here(p)) = pages.get_mut(&(to / PAGE as u64)) {
                p[to as usize % PAGE..].fill(0);
            }
            gone.into_iter().for_each(|(number, page)| self.drop_page(node, number, page));
            if on_disk(node)
                && let Some(d) = &mut self.disk
            {
                d.cuts.entry(node).and_modify(|n| *n = first.min(*n)).or_insert(first);
            }
        }
        self.changed(node);
        Ok(())
    }

    pub fn make_folder(&mut self, who: &View, path: &[u8], mode: u64, time: u64) -> Answer<()> {
        self.new_thing(who, path, Kind::Folder(BTreeMap::new()), mode, time)
    }

    pub fn make_link(&mut self, who: &View, path: &[u8], to: &[u8], time: u64) -> Answer<()> {
        if to.is_empty() {
            return Err(NOT_FOUND);
        }
        if to.len() > LONGEST {
            return Err(TOO_LONG);
        }
        self.new_thing(who, path, Kind::Link(to.into()), 0o777, time)
    }

    fn new_thing(&mut self, who: &View, path: &[u8], kind: Kind, mode: u64, time: u64) -> Answer<()> {
        // That it is there already counts more than that it can't be changed.
        if self.find(who, path, false, false)?.node.is_some() {
            return Err(EXISTS);
        }
        let p = self.find(who, path, false, true)?;
        self.add(&p, kind, mode, time, on_disk(p.folder)).map(|_| ())
    }

    pub fn read_link(&self, who: &View, path: &[u8]) -> Answer<Vec<u8>> {
        match &self.node(self.look(who, path, false)?)?.kind {
            Kind::Link(to) => Ok(to.clone()),
            _ => Err(WRONG),
        }
    }

    pub fn remove(&mut self, who: &View, path: &[u8], folder: bool, time: u64) -> Answer<()> {
        let p = self.find(who, path, false, true)?;
        match (&self.node(p.node.ok_or(NOT_FOUND)?)?.kind, folder) {
            (Kind::Folder(all), true) if !all.is_empty() => return Err(NOT_EMPTY),
            (Kind::Folder(_), false) => return Err(A_FOLDER),
            (Kind::File { .. } | Kind::Link(_), true) => return Err(NOT_A_FOLDER),
            _ => {}
        }
        self.may_go(who, &p)?;
        self.facts -= cost(&p.name);
        self.forget(&p, time)
    }

    /// Nobody can move or remove a folder that was given to it, also not with the folder around it:
    /// in another place, it would have other rights.
    fn may_go(&self, who: &View, p: &Place) -> Answer<()> {
        if p.name.is_empty() || (p.folder == ROOT && p.node.is_some_and(on_disk)) || who.iter().any(|(own, _)| within(&p.path, own)) { Err(CLOSED) } else { Ok(()) }
    }

    /// Another name for the same file.
    pub fn link(&mut self, who: &View, from: &[u8], to: &[u8], time: u64) -> Answer<()> {
        // With "change": else somebody could give itself a name for a file that it may only read.
        let node = self.find(who, from, false, true)?.node.ok_or(NOT_FOUND)?;
        if let Kind::Folder(_) = self.node(node)?.kind {
            return Err(NOT_ALLOWED);
        }
        let p = self.find(who, to, false, true)?;
        if p.node.is_some() {
            return Err(EXISTS);
        }
        if on_disk(node) != on_disk(p.folder) {
            return Err(ANOTHER_DISK);
        }
        self.room(node, 0)?;
        self.take(cost(&p.name))?;
        self.node_mut(node)?.names += 1;
        self.name(&p, node, time)
    }

    /// `keep`: not if there is something with the new name.
    pub fn rename(&mut self, who: &View, from: &[u8], to: &[u8], keep: bool, time: u64) -> Answer<()> {
        let old = self.find(who, from, false, true)?;
        let node = old.node.ok_or(NOT_FOUND)?;
        let new = self.find(who, to, false, true)?;
        self.may_go(who, &old)?;
        if on_disk(node) != on_disk(new.folder) {
            return Err(ANOTHER_DISK);
        }
        if on_disk(node) {
            self.may_change_disk()?;
        }
        let folder = matches!(self.node(node)?.kind, Kind::Folder(_));
        if folder && new.path.strip_prefix(&old.path[..]).is_some_and(|rest| rest.starts_with(b"/")) {
            return Err(WRONG); // into itself
        }
        if self.node(new.folder)?.names == 0 {
            return Err(NOT_FOUND);
        }
        if let Some(there) = new.node {
            if keep {
                return Err(EXISTS);
            }
            if there == node {
                return Ok(());
            }
            self.may_go(who, &new)?;
            match (&self.node(there)?.kind, folder) {
                (Kind::Folder(all), true) if !all.is_empty() => return Err(NOT_EMPTY),
                (Kind::Folder(_), false) => return Err(A_FOLDER),
                (Kind::File { .. } | Kind::Link(_), true) => return Err(NOT_A_FOLDER),
                _ => {}
            }
            self.forget(&new, time)?;
        } else {
            self.take(cost(&new.name))?;
        }
        self.facts -= cost(&old.name);
        self.node_mut(node)?.names += 1;
        self.name(&new, node, time)?;
        self.forget(&old, time)
    }

    pub fn set_mode(&mut self, node: u64, mode: u64) -> Answer<()> {
        if on_disk(node) {
            self.may_change_disk()?;
        }
        self.node_mut(node)?.mode = mode & 0o7777;
        self.changed(node);
        Ok(())
    }

    pub fn set_time(&mut self, node: u64, time: u64) -> Answer<()> {
        if on_disk(node) {
            self.may_change_disk()?;
        }
        self.node_mut(node)?.time = time;
        self.changed(node);
        Ok(())
    }

    /// If somebody may change what this path leads to.
    pub fn may_change(&self, who: &View, path: &[u8], follow: bool) -> Answer<u64> {
        self.find(who, path, follow, true)?.node.ok_or(NOT_FOUND)
    }

    /// The names in a folder, in order, after this one.
    pub fn list(&self, folder: u64, after: Option<&[u8]>) -> Answer<impl Iterator<Item = (&Vec<u8>, u64)>> {
        use core::ops::Bound::{Excluded, Unbounded};
        let from = after.map_or(Unbounded, Excluded);
        Ok(self.inside(folder)?.range::<[u8], _>((from, Unbounded)).map(|(name, n)| (name, *n)))
    }

    /// If something has to be saved.
    pub fn unsaved(&self) -> bool {
        self.disk.as_ref().is_some_and(|d| d.touched && !d.store.broken)
    }

    /// From now on, all that is on the disk stays, also after a power cut. After an error nothing is
    /// written any more: the disk stays as it was at the last save.
    pub fn save(&mut self) -> Answer<()> {
        let Some(mut d) = self.disk.take() else { return Ok(()) };
        let done = if d.store.broken {
            Err(BROKEN)
        } else if d.touched {
            self.write_changes(&mut d).inspect_err(|_| d.store.broken = true)
        } else {
            Ok(())
        };
        self.disk = Some(d);
        done
    }

    /// The same if this is a thing on the disk. All others are safe as they are.
    pub fn save_for(&mut self, node: u64) -> Answer<()> {
        if on_disk(node) { self.save() } else { Ok(()) }
    }

    /// Nothing is written to the disk any more.
    pub fn stop_saving(&mut self) {
        if let Some(d) = &mut self.disk {
            d.store.broken = true;
        }
    }

    fn write_changes(&mut self, d: &mut Disk) -> Answer<()> {
        fn add(d: &mut Disk, numbers: &[u64], bytes: &[u8]) -> Answer<()> {
            let all: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).chain(bytes.iter().copied()).collect();
            d.store.add(&all)
        }
        fn node(d: &mut Disk, number: u64, n: &Node) -> Answer<()> {
            let (kind, size, link) = match &n.kind {
                Kind::File { size, .. } => (0, *size, &[][..]),
                Kind::Folder(_) => (1, 0, &[][..]),
                Kind::Link(to) => (2, to.len() as u64, &to[..]),
            };
            add(d, &[NODE, number, kind, n.mode, n.time, size], link)
        }
        // First what files hold. A file without a name is not saved: nobody could find it again.
        let mut pages = vec![];
        for (number, page) in core::mem::take(&mut d.pages) {
            let Some(Node { kind: Kind::File { pages: all, .. }, names, .. }) = self.nodes.get_mut(&number) else { continue };
            let Some(one) = all.get_mut(&page) else { continue };
            if *names == 0 {
                d.pages.insert((number, page));
            } else if let Page::Here(bytes) = one {
                let p = d.store.put(bytes)?;
                *one = Page::There(p);
                self.pages -= 1;
                self.facts += THERE;
                pages.push((number, page, p));
            }
        }
        let (nodes, names, cuts) = (core::mem::take(&mut d.nodes), core::mem::take(&mut d.names), core::mem::take(&mut d.cuts));
        if d.store.pieces() > d.list + 32 + self.facts / PAGE {
            // The list has become long, and most of it is old. So all is written once, and it begins anew.
            d.store.anew();
            let all = || self.nodes.iter().filter(|(number, n)| on_disk(**number) && n.names > 0);
            for (number, n) in all() {
                node(d, *number, n)?;
                if let Kind::File { pages, .. } = &n.kind {
                    for (page, p) in pages {
                        if let Page::There(p) = p {
                            add(d, &[PAGE_AT, *number, *page], &p.bytes())?;
                        }
                    }
                }
            }
            for (folder, n) in all().chain(self.nodes.get_key_value(&ROOT)) {
                let Kind::Folder(inside) = &n.kind else { continue };
                for (name, to) in inside.iter().filter(|(_, to)| on_disk(**to)) {
                    add(d, &[NAME, *folder, *to, name.len() as u64], name)?;
                }
            }
            d.list = d.store.pieces();
        } else {
            let there = |number: &u64| self.nodes.get(number).filter(|n| n.names > 0);
            for number in &nodes {
                if let Some(n) = there(number) {
                    node(d, *number, n)?;
                }
            }
            for (number, first) in cuts {
                if there(&number).is_some() {
                    add(d, &[CUT, number, first], b"")?;
                }
            }
            for (number, page, p) in pages {
                add(d, &[PAGE_AT, number, page], &p.bytes())?;
            }
            for (folder, name) in names {
                if let Some(Node { kind: Kind::Folder(inside), .. }) = there(&folder) {
                    let to = inside.get(&name).copied().unwrap_or(0);
                    add(d, &[NAME, folder, to, name.len() as u64], &name)?;
                }
            }
            for number in &nodes {
                if there(number).is_none() {
                    add(d, &[GONE, *number], b"")?;
                }
            }
        }
        d.touched = false;
        d.store.commit()
    }

    /// Files on this new and empty disk from now on. These folders are there from the start.
    pub fn use_new(&mut self, store: Store, folders: &[(&str, u64)], time: u64) -> Answer<()> {
        self.disk = Some(Disk { store, last: ROOT, touched: true, nodes: BTreeSet::new(), names: BTreeSet::new(), cuts: BTreeMap::new(), pages: BTreeSet::new(), list: 0 });
        for (path, mode) in folders {
            let p = self.walk(&view("/=w"), path.as_bytes(), false)?;
            self.add(&p, Kind::Folder(BTreeMap::new()), *mode, time, true)?;
        }
        self.save()
    }

    /// The files of this disk, with the list from it. Error: the disk is damaged.
    pub fn use_old(&mut self, mut store: Store, list: &[Pointer]) -> Answer<()> {
        let mut nodes: BTreeMap<u64, Node> = BTreeMap::new();
        let mut top: BTreeMap<Vec<u8>, u64> = BTreeMap::new();
        fn numbers<const N: usize>(rest: &mut &[u8]) -> Answer<[u64; N]> {
            let (all, more) = crate::unpack(rest).ok_or(BROKEN)?;
            *rest = more;
            Ok(all)
        }
        fn bytes<'a>(rest: &mut &'a [u8], count: u64) -> Answer<&'a [u8]> {
            let (all, more) = rest.split_at_checked(count as usize).ok_or(BROKEN)?;
            *rest = more;
            Ok(all)
        }
        let mut records: Vec<u8> = vec![];
        for (n, piece) in list.iter().enumerate() {
            records.extend(store.records(piece)?);
            // A record can go on in the next piece. The longest ones are those of links.
            let enough = if n + 1 == list.len() { 1 } else { LONGEST + 100 };
            let mut rest = &records[..];
            while rest.len() >= enough {
                let [what, number] = numbers(&mut rest)?;
                if !on_disk(number) && !(what == NAME && number == ROOT) {
                    return Err(BROKEN);
                }
                match what {
                    NODE => {
                        let [kind, mode, time, size] = numbers(&mut rest)?;
                        let new = match kind {
                            0 => Kind::File { size, pages: BTreeMap::new() },
                            1 => Kind::Folder(BTreeMap::new()),
                            2 => Kind::Link(bytes(&mut rest, size)?.into()),
                            _ => return Err(BROKEN),
                        };
                        let n = nodes.entry(number).or_insert(Node { kind: new, mode, names: 0, open: 0, time });
                        (n.mode, n.time) = (mode, time);
                        if let Kind::File { size: s, .. } = &mut n.kind {
                            *s = size;
                        }
                    }
                    NAME => {
                        let [to, count] = numbers(&mut rest)?;
                        let name = bytes(&mut rest, count)?;
                        let folder = if number == ROOT {
                            &mut top
                        } else {
                            let Some(Node { kind: Kind::Folder(all), .. }) = nodes.get_mut(&number) else { return Err(BROKEN) };
                            all
                        };
                        if to == 0 { folder.remove(name) } else { folder.insert(name.into(), to) };
                    }
                    PAGE_AT | CUT => {
                        let [page] = numbers(&mut rest)?;
                        let Some(Node { kind: Kind::File { pages, .. }, .. }) = nodes.get_mut(&number) else { return Err(BROKEN) };
                        if what == CUT {
                            pages.split_off(&page);
                        } else {
                            let p = bytes(&mut rest, POINTER as u64)?;
                            pages.insert(page, Page::There(Pointer::from(p.try_into().map_err(|_| BROKEN)?)));
                        }
                    }
                    GONE => _ = nodes.remove(&number),
                    _ => return Err(BROKEN),
                }
            }
            records = rest.to_vec();
        }
        // Count all again.
        let mut facts = 0;
        let mut names: BTreeMap<u64, u64> = BTreeMap::new();
        for (name, to) in nodes.values().filter_map(|n| if let Kind::Folder(all) = &n.kind { Some(all) } else { None }).chain([&top]).flatten() {
            *names.entry(*to).or_default() += 1;
            facts += cost(name);
        }
        for (number, n) in &mut nodes {
            n.names = names.remove(number).ok_or(BROKEN)?;
            facts += ONE;
            match &n.kind {
                Kind::File { pages, .. } => {
                    facts += pages.len() * THERE;
                    for p in pages.values() {
                        if let Page::There(p) = p {
                            store.mark(p.block)?;
                        }
                    }
                }
                Kind::Link(to) => facts += to.len(),
                Kind::Folder(_) => {}
            }
        }
        if !names.is_empty() {
            return Err(BROKEN);
        }
        self.take(facts)?;
        let last = nodes.last_key_value().map_or(ROOT, |n| *n.0);
        self.nodes.append(&mut nodes);
        if let Kind::Folder(all) = &mut self.node_mut(ROOT)?.kind {
            all.append(&mut top);
        }
        self.disk = Some(Disk { store, last, touched: false, nodes: BTreeSet::new(), names: BTreeSet::new(), cuts: BTreeMap::new(), pages: BTreeSet::new(), list: 0 });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::store::Blocks;
    use alloc::rc::Rc;
    use core::cell::RefCell;

    fn all() -> View {
        view("/=w")
    }

    fn file(t: &mut Tree, path: &str, text: &str) -> u64 {
        let (n, _) = t.open(&all(), path.as_bytes(), true, true, Some((0o600, false)), 1).unwrap();
        t.cut(n, 0, 1).unwrap();
        t.write(n, Some(0), text.as_bytes(), 1).unwrap();
        t.close(n);
        n
    }

    fn text(t: &mut Tree, path: &str) -> Answer<String> {
        t.look(&all(), path.as_bytes(), true).and_then(|n| t.read(n, 0, 100)).map(|b| String::from_utf8(b).unwrap())
    }

    fn names(t: &Tree, path: &str) -> Vec<String> {
        t.list(t.look(&all(), path.as_bytes(), true).unwrap(), None).unwrap().map(|(n, _)| String::from_utf8(n.clone()).unwrap()).collect()
    }

    #[test]
    fn paths_and_links() {
        let mut t = Tree::new(1 << 20);
        for p in ["/a", "/a/b", "/c"] {
            t.make_folder(&all(), p.as_bytes(), 0o755, 1).unwrap();
        }
        file(&mut t, "/a/b/f", "hello");
        t.make_link(&all(), b"/c/up", b"../a/b", 1).unwrap();
        t.make_link(&all(), b"/c/round", b"round", 1).unwrap();
        t.make_link(&all(), b"/c/nothing", b"/x", 1).unwrap();
        for p in ["/a/b/f", "//a/./b//f", "/a/b/../b/f", "/c/up/f", "/c/up/../b/f", "/../../a/b/f"] {
            assert_eq!(text(&mut t, p).unwrap(), "hello", "{p}");
        }
        for (p, e) in [("", NOT_FOUND), ("/a/x", NOT_FOUND), ("/x/y", NOT_FOUND), ("/a/b/f/", NOT_A_FOLDER), ("/a/b/f/x", NOT_A_FOLDER), ("/a/b/f/..", NOT_A_FOLDER), ("/c/round", LOOP), ("/c/nothing", NOT_FOUND), ("/a", A_FOLDER)] {
            assert_eq!(text(&mut t, p), Err(e), "{p}");
        }
        assert_eq!(t.read_link(&all(), b"/c/up").unwrap(), b"../a/b");
        assert_eq!(t.read_link(&all(), b"/a"), Err(WRONG));
        assert_eq!(t.look(&all(), &[b'a'; 5000], true), Err(TOO_LONG));
        assert_eq!(t.look(&all(), &[&b"/"[..], &[b'a'; 300]].concat(), true), Err(TOO_LONG));
        // The file that a link names is made, not the link.
        file(&mut t, "/c/nothing", "new");
        assert_eq!(text(&mut t, "/x").unwrap(), "new");
    }

    #[test]
    fn a_view_is_a_wall() {
        let mut t = Tree::new(1 << 20);
        for p in ["/own", "/own/in", "/other", "/look", "/own2"] {
            t.make_folder(&all(), p.as_bytes(), 0o755, 1).unwrap();
        }
        file(&mut t, "/other/secret", "secret");
        file(&mut t, "/look/book", "book");
        file(&mut t, "/own2/x", "x");
        t.make_link(&all(), b"/own/door", b"/other", 1).unwrap();
        t.make_link(&all(), b"/look/door", b"/own/in", 1).unwrap();
        let who = view("/own=w /look=r");
        for p in ["/other", "/other/secret", "/own/door", "/own/door/secret", "/own/../other/secret", "/own2/x", "/new"] {
            assert_eq!(t.look(&who, p.as_bytes(), true), Err(CLOSED), "{p}");
            assert_eq!(t.open(&who, p.as_bytes(), true, true, Some((0, false)), 1), Err(CLOSED), "{p}");
        }
        assert_eq!(t.make_folder(&who, b"/own/door/x", 0, 1), Err(CLOSED));
        // Nobody learns what is behind the wall.
        for p in ["/none/x", "/other/none/x", "/other/secret/x", "/own/door/none/x", "/own/door/secret/x"] {
            assert_eq!(t.look(&who, p.as_bytes(), true), Err(CLOSED), "{p}");
        }
        // What is only for reading stays so, also if somebody moves the folder around it.
        let mixed = view("/=w /own/in=r");
        assert_eq!(t.rename(&mixed, b"/own", b"/moved", false, 1), Err(CLOSED));
        assert_eq!(t.make_folder(&mixed, b"/own/in/x", 0, 1), Err(READ_ONLY));
        // The root can be seen, but not what is in it.
        let (root, list) = t.open(&who, b"/", true, false, None, 1).unwrap();
        assert!(!list);
        t.close(root);
        assert!(t.look(&who, b"/look/book", true).is_ok());
        assert!(t.open(&who, b"/look/book", true, false, Some((0, false)), 1).is_ok());
        assert_eq!(t.open(&who, b"/look/book", true, true, None, 1), Err(READ_ONLY));
        assert_eq!(t.open(&who, b"/look/new", true, false, Some((0, false)), 1), Err(READ_ONLY));
        assert_eq!(t.remove(&who, b"/look/book", false, 1), Err(READ_ONLY));
        assert_eq!(t.rename(&who, b"/look/book", b"/own/book", false, 1), Err(READ_ONLY));
        assert_eq!(t.link(&who, b"/look/book", b"/own/book", 1), Err(READ_ONLY));
        assert_eq!(t.make_folder(&who, b"/look/door/deep", 0, 1), Ok(()));
        assert_eq!(t.remove(&who, b"/own", true, 1), Err(NOT_EMPTY));
        let empty = view("/own/in=w");
        t.remove(&who, b"/own/in/deep", true, 1).unwrap();
        assert_eq!(t.remove(&empty, b"/own/in", true, 1), Err(CLOSED));
        // The most exact folder counts.
        let part = view("/own=r /own/in=w");
        assert_eq!(t.make_folder(&part, b"/own/x", 0, 1), Err(READ_ONLY));
        assert_eq!(t.make_folder(&part, b"/own/in/x", 0, 1), Ok(()));
        assert_eq!(t.look(&vec![], b"/", true), Err(CLOSED));
    }

    #[test]
    fn names_move() {
        let mut t = Tree::new(1 << 20);
        for p in ["/a", "/a/b", "/empty"] {
            t.make_folder(&all(), p.as_bytes(), 0o755, 1).unwrap();
        }
        file(&mut t, "/one", "1");
        file(&mut t, "/two", "2");
        t.rename(&all(), b"/one", b"/two", false, 1).unwrap();
        assert_eq!((text(&mut t, "/one"), text(&mut t, "/two").unwrap()), (Err(NOT_FOUND), "1".into()));
        t.link(&all(), b"/two", b"/a/three", 1).unwrap();
        assert_eq!(t.node(t.look(&all(), b"/two", true).unwrap()).unwrap().names, 2);
        assert_eq!(t.rename(&all(), b"/two", b"/a/three", false, 1), Ok(()));
        t.remove(&all(), b"/two", false, 1).unwrap();
        assert_eq!(text(&mut t, "/a/three").unwrap(), "1");
        for (from, to, e) in [("/a", "/a/b/c", WRONG), ("/empty", "/a/three", NOT_A_FOLDER), ("/a/three", "/a", A_FOLDER), ("/empty", "/a", NOT_EMPTY), ("/x", "/y", NOT_FOUND), ("/", "/y", CLOSED)] {
            assert_eq!(t.rename(&all(), from.as_bytes(), to.as_bytes(), false, 1), Err(e), "{from} {to}");
        }
        assert_eq!(t.rename(&all(), b"/a", b"/empty", true, 1), Err(EXISTS));
        t.rename(&all(), b"/a", b"/empty", false, 1).unwrap();
        assert_eq!(names(&t, "/"), ["empty"]);
        assert_eq!(names(&t, "/empty"), ["b", "three"]);
        assert_eq!(t.remove(&all(), b"/empty", false, 1), Err(A_FOLDER));
        assert_eq!(t.remove(&all(), b"/empty", true, 1), Err(NOT_EMPTY));
        assert_eq!(t.remove(&all(), b"/empty/three", true, 1), Err(NOT_A_FOLDER));
    }

    #[test]
    fn bytes_are_where_they_were_put() {
        let mut t = Tree::new(20 * PAGE);
        let n = t.open(&all(), b"/f", true, true, Some((0o600, true)), 1).unwrap().0;
        assert_eq!(t.open(&all(), b"/f", true, true, Some((0o600, true)), 1), Err(EXISTS));
        let used = t.used();
        // A hole of zeros, and a part over two pages.
        t.write(n, Some(3 * PAGE as u64 - 2), b"abcd", 1).unwrap();
        assert_eq!(t.used(), used + 2 * PAGE);
        assert_eq!(t.read(n, 3 * PAGE as u64 - 4, 100).unwrap(), b"\0\0abcd");
        assert_eq!(t.read(n, u64::MAX, 100).unwrap(), b"");
        assert_eq!(t.write(n, None, b"ef", 1).unwrap(), 3 * PAGE as u64 + 4);
        // Shorter and longer again: the old bytes are gone.
        t.cut(n, 3 * PAGE as u64 - 1, 1).unwrap();
        t.cut(n, 4 * PAGE as u64, 1).unwrap();
        assert_eq!(t.read(n, 3 * PAGE as u64 - 3, 5).unwrap(), b"\0a\0\0\0");
        // Too much changes nothing.
        assert_eq!(t.write(n, Some(0), &[1; 30 * PAGE], 1), Err(NO_SPACE));
        assert_eq!(t.write(n, Some(u64::MAX), b"a", 1), Err(TOO_LARGE));
        assert_eq!(t.read(n, 0, 2).unwrap(), b"\0\0");
        let free = t.space().1;
        t.take(free as usize - 5).unwrap();
        assert_eq!(t.rename(&all(), b"/f", b"/much longer", false, 1), Err(NO_SPACE));
        assert_eq!((t.space().1, t.look(&all(), b"/f", true).is_ok()), (5, true));
        t.facts -= free as usize - 5;
        // A file without a name goes away with the last one who uses it.
        t.remove(&all(), b"/f", false, 1).unwrap();
        assert_eq!(t.write(n, Some(0), b"x", 1), Ok(1));
        t.close(n);
        assert!(t.node(n).is_err());
        assert_eq!(t.used(), 0);
    }

    #[test]
    fn nothing_is_left_of_what_is_gone() {
        let mut t = Tree::new(1 << 20);
        t.make_folder(&all(), b"/a", 0o755, 1).unwrap();
        file(&mut t, "/a/long name", "x");
        file(&mut t, "/b", "y");
        t.make_link(&all(), b"/l", b"/a", 1).unwrap();
        t.rename(&all(), b"/b", b"/a/long name", false, 1).unwrap();
        t.link(&all(), b"/a/long name", b"/c", 1).unwrap();
        for p in ["/a/long name", "/c", "/l"] {
            t.remove(&all(), p.as_bytes(), false, 1).unwrap();
        }
        // Nothing new gets into a folder that is gone but still open.
        let (n, _) = t.open(&all(), b"/a", true, false, None, 1).unwrap();
        t.remove(&all(), b"/a", true, 1).unwrap();
        t.close(n);
        assert_eq!((t.used(), t.nodes.len()), (0, 1));
    }

    /// A disk that is only pretended. It forgets what was not kept when the power is cut.
    #[derive(Clone)]
    struct Pretended(Rc<RefCell<Inside>>);

    struct Inside {
        kept: Vec<u8>,
        /// Written, but not kept.
        new: Vec<(usize, Vec<u8>)>,
        /// So many writes are left before the power is cut.
        left: usize,
    }

    impl Pretended {
        fn new(blocks: usize) -> Pretended {
            Pretended(Rc::new(RefCell::new(Inside { kept: vec![0xAA; blocks * PAGE], new: vec![], left: usize::MAX })))
        }

        /// The power is cut. Of what was not kept, each piece can be there, or not, or some of its
        /// sectors. So a later one can be there without the earlier one.
        fn cut(&self, random: &mut impl FnMut(usize) -> usize) -> Pretended {
            let i = self.0.borrow();
            let mut kept = i.kept.clone();
            for (at, data) in &i.new {
                let part = [0, 2, 4][random(3)];
                for (n, sector) in data.chunks(512).enumerate() {
                    if random(4) < part {
                        kept[at + n * 512..][..512].copy_from_slice(sector);
                    }
                }
            }
            Pretended(Rc::new(RefCell::new(Inside { kept, new: vec![], left: usize::MAX })))
        }
    }

    impl Blocks for Pretended {
        fn count(&self) -> u64 {
            (self.0.borrow().kept.len() / PAGE) as u64
        }

        fn read(&mut self, first: u64, count: usize) -> Answer<Vec<u8>> {
            let i = self.0.borrow();
            let from = first as usize * PAGE;
            let end = from + count * PAGE;
            let mut out = i.kept[from..end].to_vec();
            for (at, data) in &i.new {
                for (n, b) in data.iter().enumerate().filter(|(n, _)| (from..end).contains(&(at + n))) {
                    out[at + n - from] = *b;
                }
            }
            Ok(out)
        }

        fn write(&mut self, first: u64, data: &[u8]) -> Answer<()> {
            let mut i = self.0.borrow_mut();
            i.left = i.left.checked_sub(1).ok_or(BROKEN)?;
            i.new.push((first as usize * PAGE, data.to_vec()));
            Ok(())
        }

        fn keep(&mut self) -> Answer<()> {
            let mut i = self.0.borrow_mut();
            i.left = i.left.checked_sub(1).ok_or(BROKEN)?;
            for (at, data) in core::mem::take(&mut i.new) {
                i.kept[at..at + data.len()].copy_from_slice(&data);
            }
            Ok(())
        }
    }

    const KEY: [u8; 32] = [7; 32];

    fn fresh(disk: &Pretended, most: usize) -> Tree {
        let mut t = Tree::new(most);
        t.make_folder(&all(), b"/tmp", 0o777, 1).unwrap();
        t.use_new(Store::format(Box::new(disk.clone()), &KEY).unwrap(), &[("/data", 0o700), ("/home", 0o755)], 1).unwrap();
        t
    }

    fn opened(disk: &Pretended, most: usize) -> Answer<Tree> {
        let (store, list) = Store::open(Box::new(disk.clone()), &KEY)?;
        let mut t = Tree::new(most);
        t.use_old(store, &list)?;
        Ok(t)
    }

    /// All that is in this folder: paths, rights, times, and what is in the files.
    fn picture(t: &mut Tree, folder: &str) -> BTreeMap<String, (u64, u64, Vec<u8>)> {
        let mut out = BTreeMap::new();
        for name in names(t, folder) {
            let path = std::format!("{folder}/{name}");
            let n = t.look(&all(), path.as_bytes(), false).unwrap();
            let node = t.node(n).unwrap();
            let (mode, time) = (node.mode, node.time);
            let what = match &node.kind {
                Kind::Folder(_) => {
                    out.extend(picture(t, &path));
                    b"folder".to_vec()
                }
                Kind::Link(to) => to.clone(),
                Kind::File { size, .. } => {
                    let size = *size as usize;
                    t.read(n, 0, size).unwrap()
                }
            };
            out.insert(path, (mode, time, what));
        }
        out
    }

    /// Always the same numbers for the same start.
    fn dice(mut n: u64) -> impl FnMut(usize) -> usize {
        n = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move |most| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 20) as usize % most
        }
    }

    /// One change by chance. It may also fail.
    fn change(t: &mut Tree, random: &mut impl FnMut(usize) -> usize, time: u64) {
        let some = |random: &mut dyn FnMut(usize) -> usize| {
            let folder = ["/data", "/data/a", "/home", "/home/b"][random(4)];
            std::format!("{folder}/{}", ["a", "b", "x", "y", "z"][random(5)])
        };
        let (one, two) = (some(random), some(random));
        let (one, two) = (one.as_bytes(), two.as_bytes());
        let done = match random(12) {
            0 => t.make_folder(&all(), one, 0o700, time),
            1 => t.rename(&all(), one, two, false, time),
            2 => t.link(&all(), one, two, time),
            3 => t.make_link(&all(), one, two, time),
            4 => t.remove(&all(), one, random(2) == 0, time),
            5 => t.may_change(&all(), one, false).and_then(|n| t.set_mode(n, random(0o777) as u64)),
            _ => t.open(&all(), one, false, true, Some((0o600, false)), time).and_then(|(n, _)| {
                let done = match random(5) {
                    0 => t.cut(n, random(30_000) as u64, time),
                    1 => t.cut(n, 0, time),
                    2 => t.write(n, None, &vec![random(256) as u8; random(9000)], time).map(|_| ()),
                    _ => t.write(n, Some(random(30_000) as u64), &vec![random(256) as u8; random(20_000)], time).map(|_| ()),
                };
                t.close(n);
                done
            }),
        };
        if let Err(e) = done {
            let broken = t.disk.as_ref().unwrap().store.broken;
            assert!([NOT_FOUND, EXISTS, NOT_A_FOLDER, A_FOLDER, WRONG, NOT_EMPTY, LOOP, NOT_ALLOWED, NO_SPACE].contains(&e) || broken, "{e}");
        }
    }

    #[test]
    fn a_power_cut_at_any_moment_does_no_harm() {
        let mut later = 0;
        for round in 0..100 {
            let mut random = dice(round);
            let mut disk = Pretended::new(700);
            let mut t = fresh(&disk, 300 << 10);
            // Several times: work, a cut, and work again with what is there.
            for life in 0..3 {
                disk.0.borrow_mut().left = 1 + random(120);
                // All states since the last save. After a cut, it must be one of them.
                let mut states = vec![(picture(&mut t, "/data"), picture(&mut t, "/home"))];
                for time in 0..400 {
                    // A change can save what was before it, and fail while it does that.
                    let broken = |t: &Tree| t.disk.as_ref().unwrap().store.broken;
                    if random(6) == 0 {
                        if t.save().is_ok() {
                            let last = states.pop().unwrap();
                            states = vec![last];
                        }
                    } else {
                        change(&mut t, &mut random, life * 1000 + time);
                        if broken(&t) {
                            break;
                        }
                        states.push((picture(&mut t, "/data"), picture(&mut t, "/home")));
                    }
                    if broken(&t) {
                        break;
                    }
                }
                if random(2) == 0 {
                    disk = disk.cut(&mut random);
                } else {
                    // Only the program ended. The disk goes on, and has not kept all yet.
                    disk.0.borrow_mut().left = usize::MAX;
                }
                t = opened(&disk, 300 << 10).unwrap_or_else(|e| panic!("round {round}, life {life}: {e}"));
                let now = (picture(&mut t, "/data"), picture(&mut t, "/home"));
                let at = states.iter().rposition(|s| *s == now);
                assert!(at.is_some(), "round {round}, life {life}: this was never there: {:?}", now.0.keys());
                later += u32::from(at > Some(0));
            }
        }
        assert!(later > 5, "a cut in the last step of a save has to happen, too: {later}");
    }

    /// The program ends at any moment of a save, the next one goes on, and then the power is cut.
    #[test]
    fn a_new_start_before_a_power_cut_does_no_harm() {
        let mut random = dice(1);
        for first in 0..12 {
            for second in 1..8 {
                for _ in 0..4 {
                    let disk = Pretended::new(300);
                    let mut t = fresh(&disk, 1 << 20);
                    // Only one save, so its blocks are the first that the next start would use again.
                    file(&mut t, "/data/x", &"3".repeat(20_000));
                    t.save().unwrap();
                    file(&mut t, "/data/x", &"4".repeat(20_000));
                    disk.0.borrow_mut().left = first;
                    let _ = t.save();
                    disk.0.borrow_mut().left = usize::MAX;
                    let mut t = opened(&disk, 1 << 20).unwrap();
                    file(&mut t, "/data/x", &"5".repeat(20_000));
                    disk.0.borrow_mut().left = second;
                    let _ = t.save();
                    let mut t = opened(&disk.cut(&mut random), 1 << 20).unwrap_or_else(|e| panic!("{first} {second}: {e}"));
                    let there = text(&mut t, "/data/x").unwrap();
                    assert!(["3", "4", "5"].iter().any(|n| there == n.repeat(100)), "{there}");
                }
            }
        }
    }

    #[test]
    fn a_full_disk_gives_its_space_back() {
        let disk = Pretended::new(400);
        let mut t = fresh(&disk, 1 << 20);
        file(&mut t, "/data/before", "stays");
        for _ in 0..3 {
            let (n, _) = t.open(&all(), b"/data/huge", true, true, Some((0o600, false)), 1).unwrap();
            let mut count = 0;
            let e = loop {
                match t.write(n, None, &[count as u8; 50_000], 1) {
                    Ok(_) => count += 1,
                    Err(e) => break e,
                }
            };
            assert!(e == NO_SPACE && count > 15, "{e} {count}");
            while t.write(n, None, &[1; PAGE], 1).is_ok() {}
            t.close(n);
            assert!(t.space().1 <= PAGE as u64);
            // Also many small changes one after the other don't break it.
            for time in 0..300 {
                t.set_time(n, time).unwrap();
                t.save().unwrap();
            }
            t.remove(&all(), b"/data/huge", false, 1).unwrap();
            t.save().unwrap();
        }
        // Many files become shorter at once while the disk is full.
        let small: Vec<String> = (0..120).map(|n| std::format!("/data/{n}")).collect();
        small.iter().for_each(|p| _ = file(&mut t, p, &"x".repeat(5000)));
        let (n, _) = t.open(&all(), b"/data/huge", true, true, Some((0o600, false)), 1).unwrap();
        while t.write(n, None, &[1; PAGE], 1).is_ok() {}
        t.close(n);
        for p in &small {
            let n = t.look(&all(), p.as_bytes(), true).unwrap();
            t.cut(n, 10, 1).unwrap();
        }
        t.save().unwrap();
        for p in small.iter().map(|p| &p[..]).chain(["/data/huge"]) {
            t.remove(&all(), p.as_bytes(), false, 1).unwrap();
        }
        t.save().unwrap();
        assert_eq!(text(&mut opened(&disk, 1 << 20).unwrap(), "/data/before").unwrap(), "stays");
        // What is only in memory is not on the disk, and does not go there.
        file(&mut t, "/tmp/x", "x");
        assert_eq!(t.rename(&all(), b"/tmp/x", b"/data/x", false, 1), Err(ANOTHER_DISK));
        assert_eq!(t.link(&all(), b"/data/before", b"/tmp/y", 1), Err(ANOTHER_DISK));
        assert_eq!(t.remove(&all(), b"/home", true, 1), Err(CLOSED));
        t.save().unwrap();
        assert!(opened(&disk, 1 << 20).unwrap().look(&all(), b"/tmp", true).is_err());
        // Nobody makes a "/data" in memory while the real one is not there.
        let mut locked = Tree::new(1 << 20);
        locked.make_folder(&all(), b"/tmp", 0o777, 1).unwrap();
        locked.closed = true;
        assert_eq!(locked.make_folder(&view("/data=w"), b"/data", 0o700, 1), Err(READ_ONLY));
        locked.make_folder(&all(), b"/tmp/x", 0o700, 1).unwrap();
        // An error of the disk does no harm to what is only in memory.
        t.stop_saving();
        let (n, there) = (t.look(&all(), b"/tmp/x", true).unwrap(), t.look(&all(), b"/data/before", true).unwrap());
        assert_eq!((t.save_for(n), t.save_for(there)), (Ok(()), Err(BROKEN)));
        assert_eq!(Store::format(Box::new(Pretended::new(200)), &KEY).err(), Some(NO_SPACE), "too small");
    }

    #[test]
    fn every_changed_block_is_noticed() {
        let disk = Pretended::new(300);
        let mut t = fresh(&disk, 1 << 20);
        file(&mut t, "/data/diary", &"dear diary ".repeat(2000));
        t.save().unwrap();
        file(&mut t, "/home/later", "x");
        t.save().unwrap();
        let good = disk.0.borrow().kept.clone();
        for word in ["dear diary", "diary", "data", "later"] {
            assert!(!good.windows(word.len()).any(|w| w == word.as_bytes()), "{word}");
        }
        let whole = picture(&mut opened(&disk, 1 << 20).unwrap(), "/data");
        assert!(Store::open(Box::new(disk.clone()), &[8; 32]).is_err(), "another key");
        let (mut closed, mut one, mut same) = (0, 0, 0);
        for block in 1..300 {
            let bad = Pretended::new(300);
            bad.0.borrow_mut().kept.copy_from_slice(&good);
            bad.0.borrow_mut().kept[block * PAGE + 77] ^= 1;
            let Ok(mut t) = opened(&bad, 1 << 20) else {
                closed += 1;
                continue;
            };
            let n = t.look(&all(), b"/data/diary", true);
            match n.and_then(|n| t.read(n, 0, 22_000)) {
                // The last head is gone: then the one before counts, and there the diary is, too.
                Ok(text) => {
                    assert!(text == whole["/data/diary"].2);
                    same += 1;
                }
                Err(e) => {
                    assert_eq!(e, BROKEN);
                    one += 1;
                }
            }
        }
        assert_eq!(one, 6, "all blocks of the diary");
        assert!((1..10).contains(&closed), "{closed} and {same}");
        // Two blocks change places.
        let bad = Pretended::new(300);
        let mut mixed = good.clone();
        let diary: Vec<usize> = (3..299).filter(|b| good[b * PAGE..][..PAGE] != [0xAA; PAGE]).take(2).collect();
        mixed[diary[0] * PAGE..][..PAGE].copy_from_slice(&good[diary[1] * PAGE..][..PAGE]);
        mixed[diary[1] * PAGE..][..PAGE].copy_from_slice(&good[diary[0] * PAGE..][..PAGE]);
        bad.0.borrow_mut().kept = mixed;
        assert!(opened(&bad, 1 << 20).and_then(|mut t| t.look(&all(), b"/data/diary", true).and_then(|n| t.read(n, 0, 22_000))).is_err());
    }
}
