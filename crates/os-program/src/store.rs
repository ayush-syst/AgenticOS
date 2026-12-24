//! Keeps blocks on a disk so that nobody can read or change them, and a power cut does no harm.
//!
//! Each block is encrypted, and has a seal. The seal lies with the pointer to it, and the last pointer
//! lies in a "head". So whoever changes a block, or puts an old one back, is noticed. Nothing is ever
//! written over that the last two heads need. A new head comes last, so all before it counts at once.
//!
//! Block 0 has the keys (`disk-keys`), 1 and 2 have the heads in turns. A list of records tells what
//! is in all other blocks: each piece of it leads to the one before.
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{Tag, XChaCha20Poly1305, XNonce};
use os_core::pages::PAGE;

/// Linux errors: the disk can't do it, or a seal is wrong. And: there is no free block.
pub const BROKEN: u64 = 5;
pub const NO_SPACE: u64 = 28;

pub type Answer<T> = Result<T, u64>;

/// Any disk. All in blocks of `PAGE` bytes.
pub trait Blocks {
    fn count(&self) -> u64;
    fn read(&mut self, first: u64, count: usize) -> Answer<Vec<u8>>;
    fn write(&mut self, first: u64, data: &[u8]) -> Answer<()>;
    /// What was written before this stays, also after a power cut.
    fn keep(&mut self) -> Answer<()>;
}

/// Where a block is, and how it is sealed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pointer {
    pub block: u64,
    nonce: [u8; 24],
    seal: [u8; 16],
}

/// So many bytes a pointer has when it is written.
pub const POINTER: usize = 48;

impl Pointer {
    pub fn bytes(&self) -> [u8; POINTER] {
        let mut all = [0; POINTER];
        all[..8].copy_from_slice(&self.block.to_le_bytes());
        all[8..32].copy_from_slice(&self.nonce);
        all[32..].copy_from_slice(&self.seal);
        all
    }

    pub fn from(b: &[u8; POINTER]) -> Pointer {
        let (block, rest) = b.split_first_chunk::<8>().expect("its size");
        let (nonce, seal) = rest.split_first_chunk::<24>().expect("its size");
        Pointer { block: u64::from_le_bytes(*block), nonce: *nonce, seal: seal.try_into().expect("its size") }
    }
}

const FIRST: u64 = 3;
/// Fewer blocks are not worth it.
const FEWEST: u64 = 256;
/// So many blocks are written at once.
const ROW: usize = 8;
/// In a piece of the list: the pointer to the one before, the count of bytes, and the bytes.
const PIECE: usize = PAGE - POINTER - 8;

pub struct Store {
    disk: Box<dyn Blocks>,
    cipher: XChaCha20Poly1305,
    /// No two blocks ever get the same one: random for each start, and a number.
    nonce: [u8; 24],
    count: u64,
    /// One bit for each block.
    used: Vec<u64>,
    blocks: u64,
    free: u64,
    /// The search for a free block goes on here.
    next: u64,
    /// The number of the last head, and the last piece of its list.
    number: u64,
    last: Option<Pointer>,
    list: Vec<u64>,
    piece: Vec<u8>,
    /// Blocks that nobody needs after the next head, and after the one behind it.
    waiting: [Vec<u64>; 2],
    /// Blocks beside each other that are not written yet, and where they go.
    row: (u64, Vec<u8>),
    /// Something went wrong. Nothing is written any more, so the disk stays as it was.
    pub broken: bool,
}

impl Store {
    fn new(disk: Box<dyn Blocks>, key: &[u8; 32]) -> Answer<Store> {
        let blocks = disk.count();
        if blocks < FEWEST {
            return Err(NO_SPACE);
        }
        let mut nonce = [0; 24];
        crate::random(&mut nonce[..16]).map_err(|_| BROKEN)?;
        let used = vec![0; blocks.div_ceil(64) as usize];
        let (list, piece, waiting, row) = (vec![], vec![], Default::default(), (0, vec![]));
        let mut s = Store { disk, cipher: XChaCha20Poly1305::new(key.into()), nonce, count: 0, used, blocks, free: blocks, next: FIRST, number: 0, last: None, list, piece, waiting, row, broken: false };
        (0..FIRST).try_for_each(|b| s.mark(b))?;
        Ok(s)
    }

    /// A new and empty one. It counts after the first `commit`.
    pub fn format(disk: Box<dyn Blocks>, key: &[u8; 32]) -> Answer<Store> {
        let mut s = Store::new(disk, key)?;
        // Whatever was there, no old head counts any more.
        s.disk.write(1, &vec![0; 2 * PAGE]).and_then(|()| s.disk.keep())?;
        Ok(s)
    }

    /// Also gives the pieces of the list, for `records`. Whoever reads them has to `mark` all blocks in
    /// them.
    pub fn open(disk: Box<dyn Blocks>, key: &[u8; 32]) -> Answer<(Store, Vec<Pointer>)> {
        let mut s = Store::new(disk, key)?;
        let mut heads: Vec<(u64, [u8; POINTER])> = vec![];
        for slot in 1..=2 {
            let mut all = s.disk.read(slot, 1)?;
            let (seal, text) = all.split_at_mut(40);
            let (nonce, seal) = seal.split_first_chunk::<24>().expect("its size");
            let seal = Tag::from(<[u8; 16]>::try_from(seal).expect("its size"));
            if s.cipher.decrypt_inout_detached(&XNonce::from(*nonce), &head_name(slot), (&mut *text).into(), &seal).is_ok() {
                let number = u64::from_le_bytes(*text.first_chunk().expect("its size"));
                heads.push((number, *text[8..].first_chunk().expect("its size")));
            }
        }
        let (number, last) = heads.into_iter().max_by_key(|h| h.0).ok_or(BROKEN)?;
        // The last one of us perhaps ended before the disk really kept this head. What the head before
        // it needs is used again from now on, so this one must stay.
        s.disk.keep()?;
        s.number = number;
        let mut before = Pointer::from(&last);
        s.last = (before.block != 0).then_some(before);
        let mut pieces = vec![];
        // Only the pointers stay in memory: the list can be long.
        while before.block != 0 {
            s.mark(before.block)?;
            s.list.push(before.block);
            pieces.push(before);
            before = Pointer::from(s.get(&[before])?.first_chunk().expect("its size"));
        }
        pieces.reverse();
        Ok((s, pieces))
    }

    /// The part of the records that is in this piece.
    pub fn records(&mut self, piece: &Pointer) -> Answer<Vec<u8>> {
        let mut all = self.get(&[*piece])?.split_off(POINTER);
        let bytes = all.split_off(8);
        let count = u64::from_le_bytes(*all.first_chunk().expect("its size")) as usize;
        Ok(bytes.get(..count).ok_or(BROKEN)?.to_vec())
    }

    /// Somebody needs this block. Error: another one needs it already, or it is not there.
    pub fn mark(&mut self, block: u64) -> Answer<()> {
        let (place, bit) = (block as usize / 64, 1 << (block % 64));
        if block >= self.blocks || self.used[place] & bit != 0 {
            return Err(BROKEN);
        }
        self.used[place] |= bit;
        self.free -= 1;
        Ok(())
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// So many blocks the list of records has.
    pub fn pieces(&self) -> usize {
        self.list.len()
    }

    pub fn free(&self) -> u64 {
        self.free
    }

    /// Writes a block to a free place.
    pub fn put(&mut self, data: &[u8; PAGE]) -> Answer<Pointer> {
        let blocks = self.blocks;
        let block = (0..blocks).map(|n| (self.next + n) % blocks).find(|b| self.used[*b as usize / 64] >> (b % 64) & 1 == 0).ok_or(NO_SPACE)?;
        self.mark(block)?;
        self.next = (block + 1) % blocks;
        if self.row.0 + (self.row.1.len() / PAGE) as u64 != block || self.row.1.len() >= ROW * PAGE {
            self.write_row()?;
            self.row.0 = block;
        }
        let nonce = self.nonce();
        let at = self.row.1.len();
        self.row.1.extend(data);
        let seal = self.cipher.encrypt_inout_detached(&XNonce::from(nonce), b"", (&mut self.row.1[at..]).into()).map_err(|_| BROKEN)?;
        Ok(Pointer { block, nonce, seal: seal.into() })
    }

    fn nonce(&mut self) -> [u8; 24] {
        self.count += 1;
        self.nonce[16..].copy_from_slice(&self.count.to_le_bytes());
        self.nonce
    }

    fn write_row(&mut self) -> Answer<()> {
        if !self.row.1.is_empty() {
            self.disk.write(self.row.0, &self.row.1)?;
            self.row.1.clear();
        }
        Ok(())
    }

    /// Reads all of these, one after the other. Error: a seal is wrong.
    pub fn get(&mut self, all: &[Pointer]) -> Answer<Vec<u8>> {
        self.write_row()?;
        let mut out = Vec::with_capacity(all.len() * PAGE);
        let mut rest = all;
        while let Some(first) = rest.first() {
            let count = rest.iter().zip(first.block..).take(ROW).take_while(|(p, b)| p.block == *b).count();
            if first.block.checked_add(count as u64).is_none_or(|end| end > self.blocks) {
                return Err(BROKEN);
            }
            let at = out.len();
            out.extend(self.disk.read(first.block, count)?);
            for (p, text) in rest.iter().zip(out[at..].as_chunks_mut::<PAGE>().0) {
                self.cipher.decrypt_inout_detached(&XNonce::from(p.nonce), b"", (&mut text[..]).into(), &Tag::from(p.seal)).map_err(|_| BROKEN)?;
            }
            rest = &rest[count..];
        }
        Ok(out)
    }

    /// Nobody needs this block any more after the next `commit`.
    pub fn release(&mut self, block: u64) {
        self.waiting[0].push(block);
    }

    /// The list begins anew. All that counts has to be added again.
    pub fn anew(&mut self) {
        self.waiting[0].append(&mut self.list);
        self.last = None;
    }

    pub fn add(&mut self, record: &[u8]) -> Answer<()> {
        self.piece.extend(record);
        while self.piece.len() >= PIECE {
            self.write_piece(PIECE)?;
        }
        Ok(())
    }

    fn write_piece(&mut self, count: usize) -> Answer<()> {
        let mut data = Box::new([0; PAGE]);
        if let Some(last) = self.last {
            data[..POINTER].copy_from_slice(&last.bytes());
        }
        data[POINTER..POINTER + 8].copy_from_slice(&(count as u64).to_le_bytes());
        data[POINTER + 8..][..count].copy_from_slice(&self.piece[..count]);
        self.piece.drain(..count);
        let p = self.put(&data)?;
        self.last = Some(p);
        self.list.push(p.block);
        Ok(())
    }

    /// From now on, all that was put and added counts.
    pub fn commit(&mut self) -> Answer<()> {
        if !self.piece.is_empty() {
            self.write_piece(self.piece.len())?;
        }
        self.write_row()?;
        self.disk.keep()?;
        self.number += 1;
        let slot = 1 + self.number % 2;
        let mut all = vec![0; PAGE];
        let nonce = self.nonce();
        let (head, text) = all.split_at_mut(40);
        text[..8].copy_from_slice(&self.number.to_le_bytes());
        if let Some(last) = self.last {
            text[8..8 + POINTER].copy_from_slice(&last.bytes());
        }
        let seal = self.cipher.encrypt_inout_detached(&XNonce::from(nonce), &head_name(slot), text.into()).map_err(|_| BROKEN)?;
        head[..24].copy_from_slice(&nonce);
        head[24..].copy_from_slice(&seal);
        self.disk.write(slot, &all)?;
        self.disk.keep()?;
        let [next, now] = &mut self.waiting;
        for block in now.drain(..) {
            self.used[block as usize / 64] &= !(1 << (block % 64));
            self.free += 1;
        }
        core::mem::swap(next, now);
        Ok(())
    }
}

/// So that nobody can put one head in the place of the other, or a normal block there.
fn head_name(slot: u64) -> [u8; 12] {
    let mut name = *b"MASCOT HEAD ";
    name[11] = slot as u8;
    name
}
