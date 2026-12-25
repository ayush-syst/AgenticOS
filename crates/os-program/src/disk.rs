//! The driver for the disk of a virtual machine ("virtio-blk").
use crate::manager::{Service, serve};
use crate::virtio::{DATA, Virtio};
use crate::{Answer, Handle, pack, unpack};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::error;

pub const SECTOR: usize = 512;
/// So many sectors at once.
pub const MOST: usize = 64;

/// What one can ask: (what, first sector, count), and then the bytes to write. The answer begins with
/// a number: 0, or an error.
pub const READ: u64 = 0;
pub const WRITE: u64 = 1;
/// What was written before stays, also after a power cut.
pub const KEEP: u64 = 2;
/// -> sectors, and 1 if it is read-only.
pub const INFO: u64 = 3;

const READ_ONLY: u64 = 1 << 5;
const CAN_KEEP: u64 = 1 << 9;
/// The head of an order, the answer of the disk, and then the sectors.
const HEAD: usize = DATA;
const STATUS: usize = DATA + 16;
const SECTORS: usize = DATA + SECTOR;

/// And who may only read.
struct Disk(Virtio, Vec<u32>);

pub fn run(control: &Handle, given: [Handle; 3], parts: [u64; 5]) -> Answer<()> {
    let v = Virtio::start(given, parts, READ_ONLY | CAN_KEEP, 1)?;
    serve(control, &mut Disk(v, vec![]))
}

impl Disk {
    fn sectors(&self) -> u64 {
        u64::from(self.0.own::<u32>(0)) | u64::from(self.0.own::<u32>(4)) << 32
    }

    fn ask(&mut self, bytes: &[u8]) -> Answer<Vec<u8>> {
        let ([what, first, count], data) = unpack::<3>(bytes).ok_or(error::VALUE)?;
        let read_only = self.0.features & READ_ONLY != 0;
        let size = count as usize * SECTOR;
        if what == INFO {
            return Ok(pack(&[self.sectors(), read_only.into()]));
        }
        let mut pieces = vec![(HEAD, 16, false)];
        let kind = match what {
            KEEP if self.0.features & CAN_KEEP == 0 => return Ok(vec![]), // it always keeps all
            KEEP => 4u32,
            READ | WRITE => {
                if count == 0 || count > MOST as u64 || first.checked_add(count).is_none_or(|end| end > self.sectors()) {
                    return Err(error::VALUE);
                }
                pieces.push((SECTORS, size, what == READ));
                if what == WRITE {
                    if read_only {
                        return Err(error::RIGHT);
                    }
                    if data.len() != size {
                        return Err(error::VALUE);
                    }
                    self.0.shared.write(SECTORS, data);
                }
                what as u32
            }
            _ => return Err(error::VALUE),
        };
        pieces.push((STATUS, 1, true));
        self.0.shared.set(HEAD, kind);
        self.0.shared.set(HEAD + 4, 0u32);
        self.0.shared.set(HEAD + 8, if what == KEEP { 0 } else { first });
        self.0.shared.set(STATUS, 0xFFu8);
        self.0.order(0, &pieces);
        self.0.finish();
        if self.0.shared.get::<u8>(STATUS) != 0 {
            return Err(error::CLOSED); // the disk itself could not do it
        }
        let mut answer = vec![0; if what == READ { size } else { 0 }];
        self.0.shared.read(SECTORS, &mut answer);
        Ok(answer)
    }
}

impl Service for Disk {
    fn comes(&mut self, who: &Handle, may: &str) {
        if may == "read" {
            self.1.push(who.0);
        }
    }

    fn gone(&mut self, who: &Handle) {
        self.1.retain(|n| *n != who.0);
    }

    fn message(&mut self, who: &Handle, bytes: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        let reads = unpack::<1>(bytes).is_some_and(|([what], _)| [READ, INFO].contains(&what));
        let answer = if reads || !self.1.contains(&who.0) { self.ask(bytes) } else { Err(error::RIGHT) };
        Some(match answer {
            Ok(mut answer) => {
                answer.splice(0..0, [0; 8]);
                answer
            }
            Err(e) => pack(&[e as u64]),
        })
    }
}
