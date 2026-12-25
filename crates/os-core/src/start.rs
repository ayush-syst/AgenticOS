//! From the firmware to our kernel. The firmware has put us somewhere into the memory. We make our
//! own tables, move to our own address and jump there.
use crate::others::PAGES;
use crate::{cpu, kernel};
use core::arch::asm;
use core::ptr::{null_mut, slice_from_raw_parts_mut};
use os_core::image;
use os_core::maps::{LARGE_PAGE, Memory, NO_RUN, PRESENT, Table, WRITE, look, map};
use os_core::pages::{PAGE, Pages};
use uefi::boot::{self, AllocateType, MemoryType};
use uefi::mem::memory_map::{MemoryAttribute, MemoryDescriptor, MemoryMap};
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};
use uefi::proto::device_path::DevicePath;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::media::load_file::LoadFile2;
use uefi::table::cfg::ConfigTableEntry;
use uefi_raw::Boolean;
use uefi_raw::protocol::media::LoadFile2Protocol;

/// All memory of the computer is also here, one after the other. Nothing here can be run.
pub const ALL: u64 = 0xFFFF_8000_0000_0000;
/// The kernel's own stack ends here. Below it there is no page, so a stack that is too long is an
/// error, and not a change of something else.
pub const STACK: u64 = 0xFFFF_FF00_0000_0000;
pub const STACK_PAGES: u64 = 16;
/// The stacks of the next processor end so many bytes below.
pub const ROOM: u64 = 32 * PAGE as u64;
/// The kernel's code and data.
pub const KERNEL: u64 = 0xFFFF_FFFF_8000_0000;
/// Memory above this is not used.
pub const MOST: u64 = 512 << 30;
/// The first megabyte stays free. The other processors begin there.
const LOW: u64 = 1 << 20;

pub type Reset = unsafe extern "efiapi" fn(uefi::runtime::ResetType, Status, usize, *const u8);

#[derive(Clone, Copy)]
pub struct Shown {
    pub at: u64,
    pub size: usize,
    pub width: usize,
    pub height: usize,
    pub line: usize,
    pub red_first: bool,
}

/// What the kernel gets to know. All places are places in the memory, and no addresses.
#[derive(Clone, Copy)]
pub struct Found {
    pub root: u64,
    pub pages: (u64, usize),
    /// The firmware's memory. It is free, but only after nobody uses its tables and its stack.
    pub later: [(u64, u64); 200],
    pub memory: u64,
    pub screen: Option<Shown>,
    pub lists: Option<u64>,
    /// Pages in the first megabyte, for the other processors.
    pub low: Option<u64>,
    pub files: (u64, usize),
    /// What our loader said to us. Zeros are behind it.
    pub options: [u8; 128],
    pub reset: Reset,
}

/// The tables, while the memory is at `offset`.
pub struct Tables<'a, 'b> {
    pub pages: &'a mut Pages<'b>,
    pub offset: u64,
}

// SAFETY: `pages` gives every page only once, and all memory is at `offset`.
unsafe impl Memory for Tables<'_, '_> {
    fn give(&mut self, at: u64) {
        self.pages.give(at as usize / PAGE);
    }

    fn table(&self, at: u64) -> *mut Table {
        (at + self.offset) as *mut Table
    }

    fn empty(&mut self) -> Option<u64> {
        let at = (self.pages.take()? * PAGE) as u64;
        // SAFETY: the page is ours alone.
        unsafe { (*self.table(at)).fill(0) };
        Some(at)
    }
}

#[entry]
fn main() -> Status {
    let Err(e) = start() else { return Status::ABORTED };
    e.status()
}

fn start() -> uefi::Result {
    if cpu::five_steps() {
        return Err(Status::UNSUPPORTED.into());
    }
    let own = boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())?;
    let mut options = [0; 128];
    for (to, c) in options.iter_mut().zip(own.load_options_as_cstr16().iter().flat_map(|all| all.iter())) {
        *to = u8::try_from(u16::from(*c)).unwrap_or(b'?');
    }
    let (from, size) = own.info();
    drop(own);
    let (from, size) = (from as u64, size as usize);
    let screen = screen();
    let lists = uefi::system::with_config_table(|all| all.iter().find(|t| t.guid == ConfigTableEntry::ACPI2_GUID).map(|t| t.address as u64));
    let files = files()?;
    let table = uefi::table::system_table_raw().ok_or(Status::NOT_READY)?;
    // SAFETY: the firmware's lists live as long as the firmware.
    let reset = unsafe { (*table.as_ref().runtime_services).reset_system };
    let top = boot::memory_map(MemoryType::LOADER_DATA)?.entries().filter(|d| is_memory(d)).map(end).max().unwrap_or(0);
    let words = (top as usize / PAGE).div_ceil(64);
    let bits = room(words * 8)?;
    let new = room(size)?;
    // SAFETY: nobody uses anything of the firmware from here on. Our own memory stays.
    let all = unsafe { boot::exit_boot_services(None) };
    cpu::quiet();

    // SAFETY: both places are ours alone, and any bytes are good values.
    let (bits, new) = unsafe { (&mut *slice_from_raw_parts_mut(bits as *mut u64, words), &mut *slice_from_raw_parts_mut(new as *mut u8, size)) };
    let pages_at = bits.as_ptr() as u64;
    let mut pages = Pages::new(bits);
    let mut found = Found { root: 0, pages: (pages_at, words), later: [(0, 0); 200], memory: 0, screen, lists, low: None, files, options, reset };
    let mut count = 0;
    for d in all.entries().filter(|d| is_memory(d)) {
        found.memory += d.page_count * PAGE as u64;
        let (from, to) = (d.phys_start.max(LOW), end(d));
        if d.ty == MemoryType::CONVENTIONAL {
            let low = d.phys_start.max(PAGE as u64);
            if low + (PAGES * PAGE) as u64 <= end(d).min(LOW) {
                found.low = Some(low);
            }
            (from..to).step_by(PAGE).for_each(|at| pages.give(at as usize / PAGE));
        } else if (d.ty == MemoryType::BOOT_SERVICES_CODE || d.ty == MemoryType::BOOT_SERVICES_DATA) && count < found.later.len() && from < to {
            found.later[count] = (from, to);
            count += 1;
        }
    }
    let mut tables = Tables { pages: &mut pages, offset: 0 };
    if build(&mut tables, &mut found, &all, from, new).is_err() {
        cpu::stop();
    }
    // The same numbers, but where the kernel is from now on.
    let run = kernel::run as *const () as u64 - from + KERNEL;
    // SAFETY: the new tables have us, our stack and all memory at the old addresses, and the kernel at
    // the new ones. The kernel never comes back.
    unsafe {
        asm!(
            "mov cr3, {root}", "mov rsp, {stack}", "xor ebp, ebp", "call {run}", "ud2",
            root = in(reg) found.root, stack = in(reg) STACK, run = in(reg) run, in("rdi") &raw const found, options(noreturn)
        )
    }
}

/// Our own tables. For the jump, the memory is also at its old addresses. The kernel takes that away.
fn build(t: &mut Tables, found: &mut Found, all: &impl MemoryMap, from: u64, new: &mut [u8]) -> Result<(), &'static str> {
    let root = t.empty().ok_or("no memory")?;
    found.root = root;
    // SAFETY: the firmware put all bytes of our image there.
    new.copy_from_slice(unsafe { core::slice::from_raw_parts(from as *const u8, new.len()) });
    image::moved(new, KERNEL.wrapping_sub(from)).ok_or("our own image is broken")?;
    let place = new.as_ptr() as u64;
    // Our own code is read-only here, too, so nobody can change it through this second address.
    let fixed = |at: u64| at >= place && image::parts(new).into_iter().flatten().any(|p| !p.write && (p.at..p.at + p.size).contains(&((at - place) as usize)));
    let ours = place..place + new.len() as u64;
    for d in all.entries().filter(|d| is_memory(d) || d.att.contains(MemoryAttribute::RUNTIME)) {
        let first = d.phys_start / LARGE_PAGE as u64 * LARGE_PAGE as u64;
        for at in (first..end(d)).step_by(LARGE_PAGE) {
            if look(t, root, at).is_some() {
                continue;
            }
            if at + LARGE_PAGE as u64 <= ours.start || at >= ours.end {
                map(t, root, at, at, LARGE_PAGE, WRITE)?;
                continue;
            }
            for at in (at..at + LARGE_PAGE as u64).step_by(PAGE) {
                map(t, root, at, at, PAGE, if fixed(at) { 0 } else { WRITE })?;
            }
        }
    }
    // SAFETY: it is our table. The lower half of all addresses begins with entry 0, the upper half
    // with entry 256.
    unsafe { (*t.table(root))[256] = (*t.table(root))[0] | NO_RUN };

    for part in image::parts(new).ok_or("our own image is broken")? {
        let may = if part.write { WRITE } else { 0 } | if part.run { 0 } else { NO_RUN };
        for at in (part.at..part.at + part.size).step_by(PAGE) {
            map(t, root, KERNEL + at as u64, place + at as u64, PAGE, may)?;
        }
    }
    for n in 1..=STACK_PAGES {
        let page = t.empty().ok_or("no memory")?;
        map(t, root, STACK - n * PAGE as u64, page, PAGE, WRITE | NO_RUN)?;
    }
    // SAFETY: it is our table.
    if unsafe { (*t.table(root))[0] } & PRESENT == 0 { Err("there is no memory") } else { Ok(()) }
}

fn end(d: &MemoryDescriptor) -> u64 {
    (d.phys_start + d.page_count * PAGE as u64).min(MOST)
}

fn is_memory(d: &MemoryDescriptor) -> bool {
    use MemoryType as T;
    ![T::RESERVED, T::UNUSABLE, T::MMIO, T::MMIO_PORT_SPACE].contains(&d.ty) && d.phys_start < MOST
}

/// Memory that stays ours. All zero.
fn room(size: usize) -> uefi::Result<u64> {
    let at = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, size.div_ceil(PAGE).max(1))?;
    // SAFETY: the firmware just gave us these pages.
    unsafe { at.write_bytes(0, size) };
    Ok(at.as_ptr() as u64)
}

/// `None`: there is no screen, or one that we can't use.
fn screen() -> Option<Shown> {
    let mut g = boot::open_protocol_exclusive::<GraphicsOutput>(boot::get_handle_for_protocol::<GraphicsOutput>().ok()?).ok()?;
    let mode = g.current_mode_info();
    let red_first = match mode.pixel_format() {
        PixelFormat::Rgb => true,
        PixelFormat::Bgr => false,
        _ => return None,
    };
    let ((width, height), line) = (mode.resolution(), mode.stride());
    let mut dots = g.frame_buffer();
    (dots.size() >= line * height * 4).then_some(Shown { at: dots.as_mut_ptr() as u64, size: dots.size(), width, height, line, red_first })
}

/// The address at which our loader gives the first files. Linux has chosen it.
const FILES: [u8; 24] = [
    4, 3, 20, 0, 0x27, 0xe4, 0x68, 0x55, 0xfc, 0x68, 0x3d, 0x4f, 0xac, 0x74, 0xca, 0x55, 0x52, 0x31, 0xcc, 0x68, //
    0x7f, 0xff, 4, 0,
];

fn files() -> uefi::Result<(u64, usize)> {
    let mut room_for = [const { core::mem::MaybeUninit::uninit() }; 16];
    let handles = boot::locate_handle(boot::SearchType::from_proto::<LoadFile2>(), &mut room_for).map_err(|e| e.to_err_without_payload())?;
    for &handle in handles {
        let path = boot::open_protocol_exclusive::<DevicePath>(handle)?;
        if path.as_bytes() != FILES {
            continue;
        }
        let mut giver = boot::open_protocol_exclusive::<LoadFile2>(handle)?;
        let giver: *mut LoadFile2Protocol = (&raw mut *giver).cast();
        let mut size = 0;
        // SAFETY: first only the size, and then so many bytes into a place of ours. `LoadFile2` is
        // nothing but the firmware's own form.
        unsafe {
            let ask = |size: &mut usize, to: *mut u8| ((*giver).load_file)(giver, path.as_ffi_ptr().cast(), Boolean::FALSE, size, to.cast());
            let _ = ask(&mut size, null_mut());
            let to = room(size)?;
            ask(&mut size, to as *mut u8).to_result()?;
            return Ok((to, size));
        }
    }
    Err(Status::NOT_FOUND.into())
}
