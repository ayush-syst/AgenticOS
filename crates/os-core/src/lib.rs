//! The parts of our own kernel that only calculate. They are also tested on a normal computer.
#![cfg_attr(not(test), no_std)]
pub mod abi;
pub mod acpi;
pub mod archive;
pub mod draw;
pub mod heap;
pub mod image;
pub mod maps;
pub mod pages;

/// A number in a list of bytes, as this processor writes it. `None`: the list ends too early.
pub(crate) fn number<const N: usize>(from: &[u8], at: usize) -> Option<u64> {
    let mut b = [0; 8];
    b[..N].copy_from_slice(from.get(at..at.checked_add(N)?)?);
    Some(u64::from_le_bytes(b))
}
