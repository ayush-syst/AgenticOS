//! Files, folders and links in memory. Who asks has a `View`: the folders that it may use. The numbers
//! of the errors are those of Linux.
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use os_core::pages::PAGE;

macro_rules! numbers {
    ($($name:ident = $n:expr),*) => { $(pub const $name: u64 = $n;)* };
}
numbers!(NOT_ALLOWED = 1, NOT_FOUND = 2, BAD_NUMBER = 9, CLOSED = 13, EXISTS = 17, NOT_A_FOLDER = 20, A_FOLDER = 21, WRONG = 22, TOO_LARGE = 27, NO_SPACE = 28, READ_ONLY = 30, TOO_LONG = 36, NOT_EMPTY = 39, LOOP = 40);

pub type Answer<T> = Result<T, u64>;

/// The folders that a program may use, and if it may change something there.
pub type View = Vec<(Vec<u8>, bool)>;

/// From "/data=w /usr=r".
pub fn view(text: &str) -> View {
    text.split_whitespace().filter_map(|one| one.split_once('=')).map(|(path, how)| (path.trim_end_matches('/').into(), how == "w")).collect()
}

pub enum Kind {
    File { size: u64, pages: BTreeMap<u64, Box<[u8; PAGE]>> },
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
    last: u64,
    /// So much memory may all of it use, and does use.
    most: usize,
    pub used: usize,
}

const ROOT: u64 = 1;
/// What we count for each thing beside its bytes.
const ONE: usize = 256;
const MOST_FILE: u64 = 1 << 40;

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
        Tree { nodes: BTreeMap::from([(ROOT, root)]), last: ROOT, most, used: 0 }
    }

    /// So many bytes there are for all, and so many are free.
    pub fn space(&self) -> (u64, u64) {
        (self.most as u64, (self.most - self.used) as u64)
    }

    fn take(&mut self, size: usize) -> Answer<()> {
        self.used = self.used.checked_add(size).filter(|n| *n <= self.most).ok_or(NO_SPACE)?;
        Ok(())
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
        if path.len() > 4095 {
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

    fn add(&mut self, at: &Place, kind: Kind, mode: u64, time: u64) -> Answer<u64> {
        if self.node(at.folder)?.names == 0 {
            return Err(NOT_FOUND); // the folder itself is gone
        }
        let more = if let Kind::Link(to) = &kind { to.len() } else { 0 };
        self.take(ONE + at.name.len() + more)?;
        self.last += 1;
        self.nodes.insert(self.last, Node { kind, mode: mode & 0o7777, names: 1, open: 0, time });
        self.name(at, self.last, time)?;
        Ok(self.last)
    }

    fn name(&mut self, at: &Place, node: u64, time: u64) -> Answer<()> {
        let folder = self.node_mut(at.folder)?;
        folder.time = time;
        if let Kind::Folder(all) = &mut folder.kind {
            all.insert(at.name.clone(), node);
        }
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
        self.sweep(node);
        Ok(())
    }

    fn sweep(&mut self, node: u64) {
        if let Some(n) = self.nodes.get(&node)
            && n.names == 0
            && n.open == 0
        {
            self.used -= ONE + match &n.kind {
                Kind::File { pages, .. } => pages.len() * PAGE,
                Kind::Link(to) => to.len(),
                Kind::Folder(_) => 0,
            };
            self.nodes.remove(&node);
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
                self.add(&p, Kind::File { size: 0, pages: BTreeMap::new() }, mode, time)?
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

    pub fn read(&self, node: u64, at: u64, count: usize) -> Answer<Vec<u8>> {
        let (size, pages) = match &self.node(node)?.kind {
            Kind::File { size, pages } => (*size, pages),
            Kind::Folder(_) => return Err(A_FOLDER),
            Kind::Link(_) => return Err(WRONG),
        };
        let end = at.saturating_add(count as u64).min(size);
        let mut out = vec![0; end.saturating_sub(at) as usize];
        let mut done = 0;
        while done < out.len() {
            let (page, from) = ((at + done as u64) / PAGE as u64, (at + done as u64) as usize % PAGE);
            let part = (PAGE - from).min(out.len() - done);
            if let Some(p) = pages.get(&page) {
                out[done..done + part].copy_from_slice(&p[from..from + part]);
            }
            done += part;
        }
        Ok(out)
    }

    /// Writes all, or nothing. `None` as the place: at the end. Gives the new end of what it wrote.
    pub fn write(&mut self, node: u64, at: Option<u64>, bytes: &[u8], time: u64) -> Answer<u64> {
        let Kind::File { size, pages } = &self.node(node)?.kind else { return Err(WRONG) };
        let at = at.unwrap_or(*size);
        let end = at.checked_add(bytes.len() as u64).filter(|end| *end <= MOST_FILE).ok_or(TOO_LARGE)?;
        if bytes.is_empty() {
            return Ok(at);
        }
        let all = at / PAGE as u64..=(end - 1) / PAGE as u64;
        let new = all.filter(|n| !pages.contains_key(n)).count();
        self.take(new * PAGE)?;
        let n = self.node_mut(node)?;
        n.time = time;
        let Kind::File { size, pages } = &mut n.kind else { return Err(WRONG) };
        *size = end.max(*size);
        let mut done = 0;
        while done < bytes.len() {
            let (page, from) = ((at + done as u64) / PAGE as u64, (at + done as u64) as usize % PAGE);
            let part = (PAGE - from).min(bytes.len() - done);
            let p = pages.entry(page).or_insert_with(|| Box::new([0; PAGE]));
            p[from..from + part].copy_from_slice(&bytes[done..done + part]);
            done += part;
        }
        Ok(end)
    }

    /// Makes a file longer with zeros, or shorter.
    pub fn cut(&mut self, node: u64, to: u64, time: u64) -> Answer<()> {
        if to > MOST_FILE {
            return Err(TOO_LARGE);
        }
        let n = self.node_mut(node)?;
        n.time = time;
        let Kind::File { size, pages } = &mut n.kind else { return Err(WRONG) };
        let before = pages.len();
        if to < *size {
            pages.retain(|n, _| n * (PAGE as u64) < to);
            if let Some(p) = pages.get_mut(&(to / PAGE as u64)) {
                p[to as usize % PAGE..].fill(0);
            }
        }
        *size = to;
        let gone = before - pages.len();
        self.used -= gone * PAGE;
        Ok(())
    }

    pub fn make_folder(&mut self, who: &View, path: &[u8], mode: u64, time: u64) -> Answer<()> {
        self.new_thing(who, path, Kind::Folder(BTreeMap::new()), mode, time)
    }

    pub fn make_link(&mut self, who: &View, path: &[u8], to: &[u8], time: u64) -> Answer<()> {
        if to.is_empty() {
            return Err(NOT_FOUND);
        }
        self.new_thing(who, path, Kind::Link(to.into()), 0o777, time)
    }

    fn new_thing(&mut self, who: &View, path: &[u8], kind: Kind, mode: u64, time: u64) -> Answer<()> {
        // That it is there already counts more than that it can't be changed.
        if self.find(who, path, false, false)?.node.is_some() {
            return Err(EXISTS);
        }
        let p = self.find(who, path, false, true)?;
        self.add(&p, kind, mode, time).map(|_| ())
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
        self.used -= p.name.len();
        self.forget(&p, time)
    }

    /// Nobody can move or remove a folder that was given to it, also not with the folder around it:
    /// in another place, it would have other rights.
    fn may_go(&self, who: &View, p: &Place) -> Answer<()> {
        if p.name.is_empty() || who.iter().any(|(own, _)| within(&p.path, own)) { Err(CLOSED) } else { Ok(()) }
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
        self.take(p.name.len())?;
        self.node_mut(node)?.names += 1;
        self.name(&p, node, time)
    }

    /// `keep`: not if there is something with the new name.
    pub fn rename(&mut self, who: &View, from: &[u8], to: &[u8], keep: bool, time: u64) -> Answer<()> {
        let old = self.find(who, from, false, true)?;
        let node = old.node.ok_or(NOT_FOUND)?;
        let new = self.find(who, to, false, true)?;
        self.may_go(who, &old)?;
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
            self.take(new.name.len())?;
        }
        self.used -= old.name.len();
        self.node_mut(node)?.names += 1;
        self.name(&new, node, time)?;
        self.forget(&old, time)
    }

    pub fn set_mode(&mut self, node: u64, mode: u64) -> Answer<()> {
        self.node_mut(node)?.mode = mode & 0o7777;
        Ok(())
    }

    pub fn set_time(&mut self, node: u64, time: u64) -> Answer<()> {
        self.node_mut(node)?.time = time;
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
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn text(t: &Tree, path: &str) -> Answer<String> {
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
            assert_eq!(text(&t, p).unwrap(), "hello", "{p}");
        }
        for (p, e) in [("", NOT_FOUND), ("/a/x", NOT_FOUND), ("/x/y", NOT_FOUND), ("/a/b/f/", NOT_A_FOLDER), ("/a/b/f/x", NOT_A_FOLDER), ("/a/b/f/..", NOT_A_FOLDER), ("/c/round", LOOP), ("/c/nothing", NOT_FOUND), ("/a", A_FOLDER)] {
            assert_eq!(text(&t, p), Err(e), "{p}");
        }
        assert_eq!(t.read_link(&all(), b"/c/up").unwrap(), b"../a/b");
        assert_eq!(t.read_link(&all(), b"/a"), Err(WRONG));
        assert_eq!(t.look(&all(), &[b'a'; 5000], true), Err(TOO_LONG));
        assert_eq!(t.look(&all(), &[&b"/"[..], &[b'a'; 300]].concat(), true), Err(TOO_LONG));
        // The file that a link names is made, not the link.
        file(&mut t, "/c/nothing", "new");
        assert_eq!(text(&t, "/x").unwrap(), "new");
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
        assert_eq!((text(&t, "/one"), text(&t, "/two").unwrap()), (Err(NOT_FOUND), "1".into()));
        t.link(&all(), b"/two", b"/a/three", 1).unwrap();
        assert_eq!(t.node(t.look(&all(), b"/two", true).unwrap()).unwrap().names, 2);
        assert_eq!(t.rename(&all(), b"/two", b"/a/three", false, 1), Ok(()));
        t.remove(&all(), b"/two", false, 1).unwrap();
        assert_eq!(text(&t, "/a/three").unwrap(), "1");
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
        let used = t.used;
        // A hole of zeros, and a part over two pages.
        t.write(n, Some(3 * PAGE as u64 - 2), b"abcd", 1).unwrap();
        assert_eq!(t.used, used + 2 * PAGE);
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
        t.used -= free as usize - 5;
        // A file without a name goes away with the last one who uses it.
        t.remove(&all(), b"/f", false, 1).unwrap();
        assert_eq!(t.write(n, Some(0), b"x", 1), Ok(1));
        t.close(n);
        assert!(t.node(n).is_err());
        assert_eq!(t.used, 0);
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
        assert_eq!((t.used, t.nodes.len()), (0, 1));
    }
}
