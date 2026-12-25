//! The first program that the computer's firmware (UEFI) starts from our image. It clears the
//! screen and looks at the two places for the system on the same disk. It starts the newest one
//! that we signed and that works. The kernel is Linux for now, which is scaffolding
//! (DECISIONS.md, 17).
#![cfg_attr(target_os = "uefi", no_main, no_std)]

#[cfg(not(target_os = "uefi"))]
fn main() {
    println!("This starts only from UEFI firmware. See scripts\\appliance.ps1.");
}

#[cfg(target_os = "uefi")]
mod boot {
    use core::ffi::c_void;
    use core::ptr::{null_mut, slice_from_raw_parts_mut};
    use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
    use core::time::Duration;
    use os_update::{Check, Head, PAYLOAD, SECTOR, Tries, is_recovery, order, places};
    use uefi::boot::{self, AllocateType, LoadImageSource, MemoryType, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
    use uefi::prelude::*;
    use uefi::proto::device_path::DevicePath;
    use uefi::proto::loaded_image::LoadedImage;
    use uefi::proto::media::block::BlockIO;
    use uefi::{CStr16, cstr16};
    use uefi_raw::Boolean;
    use uefi_raw::protocol::device_path::DevicePathProtocol;
    use uefi_raw::protocol::media::LoadFile2Protocol;

    /// Kernel messages go to the serial line, never to the screen. After a kernel crash the
    /// computer starts again after 10 seconds. The last word tells our program its place.
    const OPTIONS: [&CStr16; 2] = [
        cstr16!("console=ttyS0 quiet loglevel=4 vt.global_cursor_default=0 panic=10 mascot.place=0"),
        cstr16!("console=ttyS0 quiet loglevel=4 vt.global_cursor_default=0 panic=10 mascot.place=1"),
    ];
    /// The same on a recovery disk. It has only one system.
    const RECOVERY: &CStr16 = cstr16!("mascot.place=0 mascot.recovery");

    const KEY: Option<[u8; 32]> = os_update::key(option_env!("MASCOT_KEY"));

    #[entry]
    fn main() -> Status {
        let Err(e) = start() else { return Status::SUCCESS };
        uefi::println!("I can't start the system: {e}");
        boot::stall(Duration::from_secs(30));
        e.status()
    }

    fn start() -> uefi::Result {
        uefi::helpers::init()?;
        uefi::system::with_stdout(|screen| screen.clear())?;
        let mut disk = our_disk()?;
        let mut first = Sector([0; SECTOR]);
        read(&mut disk, 0, &mut first.0)?;
        let places = places(&first.0).ok_or(Status::VOLUME_CORRUPTED)?;
        let mut found = [None, None];
        for (place, found) in places.iter().zip(&mut found) {
            let (mut head, mut tries) = (Sector([0; SECTOR]), Sector([0; SECTOR]));
            if read(&mut disk, place.start, &mut head.0).is_ok() && read(&mut disk, place.start + 1, &mut tries.0).is_ok() {
                *found = KEY.and_then(|key| Head::read(&head.0, &key)).filter(|h| place.holds(h)).map(|h| (h, Tries::read(&tries.0)));
            }
        }
        give_files()?;
        let mut last = Status::SECURITY_VIOLATION.into();
        for n in order([&found[0], &found[1]].map(|f| f.as_ref().map(|(h, t)| (h.version, *t)))).into_iter().flatten() {
            let Some((head, tries)) = &found[n] else { continue };
            // Somebody changed it, or the disk is damaged. Then the other place may still be good.
            let Ok(Some(system)) = load(&mut disk, places[n].start + (PAYLOAD / SECTOR) as u64, head) else { continue };
            if !tries.good {
                // It counts before the start. A disk that can't be written has no updates.
                let next = Sector(Tries { count: tries.count.saturating_add(1), good: false }.sector());
                let id = disk.media().media_id();
                let _ = disk.write_blocks(id, places[n].start + 1, &next.0).and_then(|()| disk.flush_blocks());
            }
            if let Err(e) = run(system, head, if is_recovery(&first.0) { RECOVERY } else { OPTIONS[n] }) {
                last = e;
            }
        }
        Err(last)
    }

    /// The firmware wants its data at good places in the memory.
    #[repr(align(512))]
    struct Sector([u8; SECTOR]);

    /// The whole disk from which the firmware started us.
    fn our_disk() -> uefi::Result<ScopedProtocol<BlockIO>> {
        let part = boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())?.device().ok_or(Status::NOT_FOUND)?;
        let part = boot::open_protocol_exclusive::<DevicePath>(part)?;
        for handle in boot::find_handles::<BlockIO>()? {
            let look = |handle| OpenProtocolParams { handle, agent: boot::image_handle(), controller: None };
            // SAFETY: nobody else runs now, and nothing takes the disk away. The usual way would
            // first stop the firmware's own drivers for it.
            let Ok(disk) = (unsafe { boot::open_protocol::<BlockIO>(look(handle), OpenProtocolAttributes::GetProtocol) }) else { continue };
            // SAFETY: the same.
            let Ok(path) = (unsafe { boot::open_protocol::<DevicePath>(look(handle), OpenProtocolAttributes::GetProtocol) }) else { continue };
            let media = disk.media();
            // The way to a partition begins with the way to its disk.
            let ours = part.node_iter().count() == path.node_iter().count() + 1 && path.node_iter().zip(part.node_iter()).all(|(a, b)| a == b);
            if ours && !media.is_logical_partition() && media.block_size() as usize == SECTOR {
                return Ok(disk);
            }
        }
        Err(Status::NOT_FOUND.into())
    }

    fn read(disk: &mut BlockIO, at: u64, to: &mut [u8]) -> uefi::Result {
        let id = disk.media().media_id();
        disk.read_blocks(id, at, to)
    }

    /// The kernel and the files in memory. `None`: somebody changed them.
    fn load(disk: &mut BlockIO, mut at: u64, head: &Head) -> uefi::Result<Option<&'static mut [u8]>> {
        let size = head.size() as usize;
        let room = size.next_multiple_of(boot::PAGE_SIZE);
        let memory = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, room / boot::PAGE_SIZE)?;
        // SAFETY: these pages are ours for ever, and any byte is a good value.
        let memory = unsafe { &mut *slice_from_raw_parts_mut(memory.as_ptr(), room) };
        let mut check = Check::new();
        let mut left = size;
        for piece in memory.chunks_mut(1 << 20) {
            read(disk, at, piece)?;
            at += (piece.len() / SECTOR) as u64;
            check.take(&piece[..left.min(piece.len())]);
            left -= left.min(piece.len());
        }
        Ok(check.is(head).then_some(&mut memory[..size]))
    }

    fn run(system: &'static mut [u8], head: &Head, options: &'static CStr16) -> uefi::Result {
        let (kernel, files) = system.split_at_mut(head.kernel as usize);
        SIZE.store(files.len(), Ordering::SeqCst);
        FILES.store(files.as_mut_ptr(), Ordering::SeqCst);
        let kernel = boot::load_image(boot::image_handle(), LoadImageSource::FromBuffer { buffer: kernel, file_path: None })?;
        // SAFETY: the options are a constant, so they live long enough.
        unsafe { boot::open_protocol_exclusive::<LoadedImage>(kernel)?.set_load_options(options.as_ptr().cast(), options.num_bytes() as u32) };
        boot::start_image(kernel)
    }

    /// The first files. The kernel asks for them at an address that Linux has chosen for this.
    static FILES: AtomicPtr<u8> = AtomicPtr::new(null_mut());
    static SIZE: AtomicUsize = AtomicUsize::new(0);

    #[repr(C, align(8))]
    struct Address([u8; 24]);
    static ADDRESS: Address = Address([
        4, 3, 20, 0, 0x27, 0xe4, 0x68, 0x55, 0xfc, 0x68, 0x3d, 0x4f, 0xac, 0x74, 0xca, 0x55, 0x52, 0x31, 0xcc, 0x68, //
        0x7f, 0xff, 4, 0,
    ]);
    static GIVER: LoadFile2Protocol = LoadFile2Protocol { load_file: give };

    fn give_files() -> uefi::Result {
        // SAFETY: both live as long as the firmware can ask, and have the form that it expects.
        unsafe {
            let handle = boot::install_protocol_interface(None, &DevicePathProtocol::GUID, (&raw const ADDRESS).cast())?;
            boot::install_protocol_interface(Some(handle), &LoadFile2Protocol::GUID, (&raw const GIVER).cast())?;
        }
        Ok(())
    }

    unsafe extern "efiapi" fn give(_: *mut LoadFile2Protocol, _: *const DevicePathProtocol, _: Boolean, room: *mut usize, to: *mut c_void) -> Status {
        let size = SIZE.load(Ordering::SeqCst);
        if room.is_null() {
            return Status::INVALID_PARAMETER;
        }
        // SAFETY: the kernel gives a place for the size, and then a place for so many bytes.
        unsafe {
            let enough = !to.is_null() && *room >= size;
            *room = size;
            if !enough {
                return Status::BUFFER_TOO_SMALL;
            }
            core::ptr::copy_nonoverlapping(FILES.load(Ordering::SeqCst), to.cast(), size);
        }
        Status::SUCCESS
    }
}
