//! The first program that the computer's firmware (UEFI) starts from our image. It clears the
//! screen, loads the kernel from the same disk and starts it. The kernel is Linux for now, which
//! is scaffolding (DECISIONS.md, 17).
#![cfg_attr(target_os = "uefi", no_main, no_std)]

#[cfg(not(target_os = "uefi"))]
fn main() {
    println!("This starts only from UEFI firmware. See scripts\\appliance.ps1.");
}

#[cfg(target_os = "uefi")]
mod boot {
    use core::time::Duration;
    use uefi::boot::{self, LoadImageSource};
    use uefi::prelude::*;
    use uefi::proto::BootPolicy;
    use uefi::proto::device_path::build::{BuildError, DevicePathBuilder, media::FilePath};
    use uefi::proto::device_path::{DeviceSubType, DeviceType, LoadedImageDevicePath};
    use uefi::proto::loaded_image::LoadedImage;
    use uefi::{CStr16, cstr16};

    const KERNEL: &CStr16 = cstr16!("\\mascot\\kernel");
    /// Kernel messages go to the serial line, never to the screen. After a kernel crash the
    /// computer starts again after 10 seconds.
    const OPTIONS: &CStr16 = cstr16!("initrd=\\mascot\\initrd console=ttyS0 quiet loglevel=4 vt.global_cursor_default=0 panic=10");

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
        let kernel = {
            // Our own path, with the kernel's name in the place of ours.
            let mine = boot::open_protocol_exclusive::<LoadedImageDevicePath>(boot::image_handle())?;
            let mut space = [core::mem::MaybeUninit::uninit(); 1024];
            let too_long = |_: BuildError| uefi::Error::from(Status::BUFFER_TOO_SMALL);
            let mut path = DevicePathBuilder::with_buf(&mut space);
            for part in mine.node_iter().take_while(|n| n.full_type() != (DeviceType::MEDIA, DeviceSubType::MEDIA_FILE_PATH)) {
                path = path.push(&part).map_err(too_long)?;
            }
            let device_path = path.push(&FilePath { path_name: KERNEL }).map_err(too_long)?.finalize().map_err(too_long)?;
            boot::load_image(boot::image_handle(), LoadImageSource::FromDevicePath { device_path, boot_policy: BootPolicy::ExactMatch })?
        };
        // SAFETY: the options are a constant, so they live long enough.
        unsafe { boot::open_protocol_exclusive::<LoadedImage>(kernel)?.set_load_options(OPTIONS.as_ptr().cast(), OPTIONS.num_bytes() as u32) };
        boot::start_image(kernel)
    }
}
