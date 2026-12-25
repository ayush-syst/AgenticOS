//! Builds the appliance's disk image: a file for a virtual machine. It never touches a real disk.
//! Inside are one FAT partition with our loader, and two places for the system: the kernel and one
//! archive that the kernel unpacks into memory. It signs the system, and it also makes updates.
use ed25519_dalek::{Signer, SigningKey};
use fatfs::{FileSystem, FormatVolumeOptions, FsOptions};
use os_update::{CORE, Head, KIND, PAYLOAD, PLACE, RECOVERY};
use std::error::Error;
use std::fs::OpenOptions;
use std::io::{Cursor, Write};
use std::path::Path;
use std::{env, fs};

/// The drivers for a virtual machine: screen, keyboard and mouse, power button, the encrypted data
/// disk, the network, the battery and the microphone.
const DRIVERS: [&str; 13] = ["simpledrm", "evdev", "psmouse", "virtio_input", "button", "virtio_blk", "aesni_intel", "dm_crypt", "ext4", "virtio_net", "ac", "battery", "virtio_snd"];
const BLOCK: usize = 512;
/// The partition starts at 1 MB, as usual.
const START: usize = 2048 * BLOCK;

/// Name and code.
type Drivers = Vec<(String, Vec<u8>)>;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [word, key] = &args[..]
        && word == "key"
    {
        let public = signing_key(Path::new(key))?.verifying_key();
        println!("{}", public.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>());
        return Ok(());
    }
    let [out, key, version, loader, kernel, drivers, init, more @ ..] = &args[..] else {
        return Err("Use: os-image key KEY-FILE\n or: os-image OUT.img|OUT.update|OUT.recovery.img KEY-FILE VERSION LOADER.efi KERNEL DRIVERS-FOLDER|- INIT [MORE-FILES-OR-FOLDERS ...]".into());
    };
    if !may_write(Path::new(out)) {
        return Err(format!("{out} is not a normal file.").into());
    }
    let mut a = Archive::default();
    a.folder("dev");
    a.add("dev/console", 0o020600, (5, 1), &[]);
    a.folder("modules");
    for (n, (name, code)) in load_order(Path::new(drivers))?.iter().enumerate() {
        println!("driver {name}");
        a.file(&format!("modules/{n:02}-{name}.ko"), 0o600, code);
    }
    a.file("init", 0o755, &fs::read(init)?);
    for f in more {
        let name = Path::new(f).file_name().ok_or("no file name")?.to_string_lossy();
        if Path::new(f).is_dir() {
            a.folder(&name);
            // Windows and Linux give them in different orders.
            let mut files = fs::read_dir(f)?.map(|f| f.map(|f| f.path())).collect::<Result<Vec<_>, _>>()?;
            files.sort();
            for f in files {
                a.file(&format!("{name}/{}", f.file_name().unwrap_or_default().to_string_lossy()), 0o644, &fs::read(&f)?);
            }
        } else {
            a.file(&name, 0o755, &fs::read(f)?);
        }
    }
    let place = system(&signing_key(Path::new(key))?, version.parse()?, &fs::read(kernel)?, &a.finish())?;
    let mut image = if out.ends_with(".update") { place } else { disk(&fs::read(loader)?, &place)? };
    if out.ends_with(".recovery.img") {
        image[..RECOVERY.len()].copy_from_slice(RECOVERY);
    } else if drivers == "-" && !out.ends_with(".update") {
        image[..CORE.len()].copy_from_slice(CORE);
    }
    fs::write(out, &image)?;
    println!("{out}: {} MB", image.len() / 1_000_000);
    Ok(())
}

/// Our secret key. Who has it can make a system that our appliance trusts. The first call makes it.
fn signing_key(file: &Path) -> Result<SigningKey, Box<dyn Error>> {
    if !file.exists() {
        let mut new = [0; 32];
        getrandom::fill(&mut new)?;
        fs::create_dir_all(file.parent().ok_or("no folder")?)?;
        OpenOptions::new().write(true).create_new(true).open(file)?.write_all(&new)?;
    }
    let key: [u8; 32] = fs::read(file)?.try_into().map_err(|_| format!("{} is no key.", file.display()))?;
    Ok(SigningKey::from_bytes(&key))
}

/// One place with a system, or an update file. Both look the same.
fn system(key: &SigningKey, version: u32, kernel: &[u8], files: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    if kernel.len() + files.len() + PAYLOAD > PLACE as usize {
        return Err("The system is too large for its place.".into());
    }
    let head = Head::new(version, kernel, files);
    let mut out = head.sector(&key.sign(&head.bytes()).to_bytes()).to_vec();
    out.resize(PAYLOAD, 0);
    out.extend(kernel);
    out.extend(files);
    out.resize(out.len().next_multiple_of(BLOCK), 0);
    Ok(out)
}

/// Never a disk: only a normal file, or a name that does not exist yet. Windows can't describe a
/// disk like \\.\PhysicalDrive0 and gives an error, so every other error means no.
fn may_write(out: &Path) -> bool {
    match fs::metadata(out) {
        Ok(m) => m.is_file(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// The drivers we want and what they need, in the order in which the kernel can take them.
fn load_order(folder: &Path) -> Result<Drivers, Box<dyn Error>> {
    if folder == Path::new("-") {
        return Ok(vec![]); // our own kernel
    }
    let list = fs::read_to_string(folder.join("modules.dep"))?;
    let mut out: Drivers = vec![];
    for wanted in DRIVERS {
        // "a.ko: b.ko c.ko" says that a needs b and c, and c comes first.
        let line = list.lines().filter_map(|l| l.split_once(':')).find(|(file, _)| driver_name(file) == wanted);
        let (file, needs) = line.ok_or_else(|| format!("There is no driver {wanted}."))?;
        for file in needs.split_whitespace().rev().chain([file]) {
            let name = driver_name(file);
            if out.iter().any(|(n, _)| *n == name) {
                continue;
            }
            out.push((name, fs::read(folder.join(file)).map_err(|e| format!("{file}: {e}"))?));
        }
    }
    Ok(out)
}

fn driver_name(file: &str) -> String {
    file.rsplit('/').next().and_then(|f| f.split('.').next()).unwrap_or_default().replace('-', "_")
}

/// The kernel's own archive format, "newc" of cpio.
#[derive(Default)]
struct Archive {
    bytes: Vec<u8>,
    count: usize,
}

impl Archive {
    fn folder(&mut self, name: &str) {
        self.add(name, 0o040755, (0, 0), &[]);
    }

    fn file(&mut self, name: &str, mode: usize, data: &[u8]) {
        self.add(name, 0o100000 | mode, (0, 0), data);
    }

    /// Everything belongs to root and has no time, so the same input gives the same image.
    fn add(&mut self, name: &str, mode: usize, device: (usize, usize), data: &[u8]) {
        self.count += 1;
        self.bytes.extend(b"070701");
        for n in [self.count, mode, 0, 0, 1, 0, data.len(), 0, 0, device.0, device.1, name.len() + 1, 0] {
            self.bytes.extend(format!("{n:08x}").bytes());
        }
        self.bytes.extend(name.bytes());
        self.bytes.push(0);
        self.fill();
        self.bytes.extend(data);
        self.fill();
    }

    fn fill(&mut self) {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }

    fn finish(mut self) -> Vec<u8> {
        self.add("TRAILER!!!", 0, (0, 0), &[]);
        self.bytes
    }
}

/// A whole disk: a partition with the loader for UEFI firmware, and two places for the system. The
/// second one is empty and waits for an update.
fn disk(loader: &[u8], system: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    const PLACE: usize = os_update::PLACE as usize;
    if system.len() > PLACE {
        return Err("The system is too large for its place.".into());
    }
    let boot = (loader.len() * 21 / 20 + 4_000_000).next_multiple_of(1 << 20);
    let parts = [(0xEF, START, boot), (KIND, START + boot, PLACE), (KIND, START + boot + PLACE, PLACE)];
    let mut image = vec![0; START + boot + 2 * PLACE];
    for (n, (kind, start, size)) in parts.into_iter().enumerate() {
        // The old way to say where it is (cylinder, head, sector) is not used, so it has the
        // largest number.
        let mut entry = vec![0x00, 0xFE, 0xFF, 0xFF, kind, 0xFE, 0xFF, 0xFF];
        entry.extend(((start / BLOCK) as u32).to_le_bytes());
        entry.extend(((size / BLOCK) as u32).to_le_bytes());
        image[446 + 16 * n..][..16].copy_from_slice(&entry);
    }
    image[510..512].copy_from_slice(&[0x55, 0xAA]);
    image[START + boot..][..system.len()].copy_from_slice(system);

    let files = [("efi/boot/bootx64.efi", loader)];
    let mut part = Cursor::new(&mut image[START..START + boot]);
    fatfs::format_volume(&mut part, FormatVolumeOptions::new().volume_label(*b"MASCOT     "))?;
    part.set_position(0);
    let fat = FileSystem::new(part, FsOptions::new())?;
    for (path, data) in files {
        for (n, _) in path.match_indices('/') {
            fat.root_dir().create_dir(&path[..n])?;
        }
        let mut f = fat.root_dir().create_file(path)?;
        f.write_all(data)?;
        f.flush()?;
    }
    fat.unmount()?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn the_files_can_be_read_back_from_the_image() {
        let kernel: Vec<u8> = (0..3_000_000u32).map(|n| n as u8).collect();
        let key = SigningKey::from_bytes(&[7; 32]);
        let mut image = disk(b"loader", &system(&key, 5, &kernel, b"files").unwrap()).unwrap();
        assert_eq!((image[450], &image[510..512]), (0xEF, &[0x55, 0xAA][..]));
        // As the loader and the update do it.
        let sector = |at: u64| image[at as usize * BLOCK..][..BLOCK].try_into().unwrap();
        let places = os_update::places(&sector(0)).unwrap();
        assert_eq!(places.map(|p| p.size), [PLACE / BLOCK as u64; 2]);
        let [one, two] = places.map(|p| p.start);
        let head = Head::read(&sector(one), &key.verifying_key().to_bytes()).unwrap();
        assert_eq!((head.version, head.kernel, head.files), (5, 3_000_000, 5));
        let mut check = os_update::Check::new();
        check.take(&image[one as usize * BLOCK + PAYLOAD..][..head.size() as usize]);
        assert!(check.is(&head));
        assert_eq!(sector(two), [0; BLOCK]);
        assert_eq!((two as usize * BLOCK + PLACE as usize, two - one), (image.len(), PLACE / BLOCK as u64));
        let room = PLACE as usize - PAYLOAD;
        assert!(system(&key, 5, &vec![0; room + 1], b"").is_err(), "too large");
        assert!(places[0].holds(&Head::new(5, &vec![0; room], b"")), "it fits exactly");
        assert!(disk(b"loader", &vec![0; PLACE as usize + 1]).is_err(), "too large");

        let end = one as usize * BLOCK;
        let fat = FileSystem::new(Cursor::new(&mut image[START..end]), FsOptions::new()).unwrap();
        let read = |name| {
            let mut v = vec![];
            fat.root_dir().open_file(name).unwrap().read_to_end(&mut v).unwrap();
            v
        };
        assert_eq!(read("EFI/BOOT/BOOTX64.EFI"), b"loader");
    }

    #[test]
    fn it_never_writes_to_a_disk_or_a_device() {
        // This only asks. Nothing is opened for writing.
        let devices: &[&str] = if cfg!(windows) { &["\\\\.\\PhysicalDrive0", "\\\\.\\C:", "NUL", "C:\\"] } else { &["/dev/null", "/dev", "/"] };
        for d in devices {
            assert!(!may_write(Path::new(d)), "{d}");
        }
        assert!(may_write(&env::current_exe().unwrap()));
        assert!(may_write(&env::temp_dir().join("os-image-no-such-file.img")));
    }

    #[test]
    fn the_archive_has_the_kernels_format() {
        let mut a = Archive::default();
        a.file("init", 0o755, b"hello");
        let all = a.finish();
        assert_eq!(&all[..6], b"070701");
        assert_eq!(&all[14..22], b"000081ed", "a file that can run");
        assert_eq!(&all[54..62], b"00000005", "its size");
        assert_eq!(&all[110..115], b"init\0");
        assert_eq!(&all[116..121], b"hello");
        assert_eq!(&all[124..130], b"070701", "the next one starts at a multiple of 4");
    }

    #[test]
    fn drivers_come_after_what_they_need_and_only_once() {
        let t = env::temp_dir().join(format!("os-image-{}", std::process::id()));
        fs::create_dir_all(t.join("k")).unwrap();
        let list = "k/drm.ko:\nk/helper.ko: k/drm.ko\nk/simpledrm.ko: k/helper.ko k/drm.ko\nk/evdev.ko:\nk/psmouse.ko:\nk/virtio_input.ko:\nk/button.ko: k/drm.ko\nk/virtio_blk.ko:\nk/aesni-intel.ko:\nk/dm-crypt.ko:\nk/ext4.ko:\nk/virtio_net.ko:\nk/ac.ko:\nk/battery.ko:\nk/virtio_snd.ko:\n";
        fs::write(t.join("modules.dep"), list).unwrap();
        for name in ["drm", "helper", "simpledrm", "evdev", "psmouse", "virtio_input", "button", "virtio_blk", "aesni-intel", "dm-crypt", "ext4", "virtio_net", "ac", "battery", "virtio_snd"] {
            fs::write(t.join(format!("k/{name}.ko")), name).unwrap();
        }
        let order: Vec<_> = load_order(&t).unwrap().into_iter().map(|d| d.0).collect();
        fs::remove_dir_all(&t).unwrap();
        assert_eq!(order[..2], ["drm", "helper"]);
        assert_eq!(order[2..], DRIVERS);
    }
}
