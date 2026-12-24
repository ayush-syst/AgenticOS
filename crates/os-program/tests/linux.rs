//! What our programs need from Linux. These tests pass on real Linux, and on our own kernel with the
//! helper (`src/linux.rs`). So the helper does the same as the real one.
#![cfg(target_os = "linux")]

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// An empty folder that goes away.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let f = std::env::temp_dir().join(format!("linux-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&f).unwrap();
        Folder(f)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

fn error<T>(r: std::io::Result<T>) -> i32 {
    r.err().and_then(|e| e.raw_os_error()).unwrap_or(0)
}

fn names(folder: &Path) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

#[test]
fn files_keep_what_is_written() {
    let t = Folder::new();
    let big: Vec<u8> = (0..300_000u32).flat_map(|n| n.to_le_bytes()).collect();
    fs::write(t.at("big"), &big).unwrap();
    assert!(fs::read(t.at("big")).unwrap() == big);
    let mut f = OpenOptions::new().read(true).write(true).open(t.at("big")).unwrap();
    assert_eq!(f.metadata().unwrap().len(), big.len() as u64);
    assert_eq!(f.seek(SeekFrom::End(-4)).unwrap(), big.len() as u64 - 4);
    let mut end = vec![];
    f.read_to_end(&mut end).unwrap();
    assert_eq!(end, 299_999u32.to_le_bytes());
    assert_eq!(f.seek(SeekFrom::Start(4)).unwrap(), 4);
    f.write_all(b"abcd").unwrap();
    assert_eq!(f.stream_position().unwrap(), 8);
    let mut four = [0; 4];
    f.read_exact_at(&mut four, 4).unwrap();
    assert_eq!((&four, f.stream_position().unwrap()), (b"abcd", 8));
    f.write_all_at(b"ef", 4).unwrap();
    f.set_len(6).unwrap();
    f.sync_all().unwrap();
    assert_eq!(fs::read(t.at("big")).unwrap(), b"\0\0\0\0ef");
    f.set_len(9).unwrap();
    assert_eq!(fs::read(t.at("big")).unwrap(), b"\0\0\0\0ef\0\0\0");
    assert!(f.seek(SeekFrom::Current(-100)).is_err());
    // What is added always comes at the end.
    let mut both = [(); 2].map(|()| OpenOptions::new().append(true).create(true).open(t.at("log")).unwrap());
    for n in 0..6 {
        write!(both[n % 2], "{n}").unwrap();
    }
    assert_eq!(fs::read_to_string(t.at("log")).unwrap(), "012345");
    // Two handles, one place.
    let mut one = File::open(t.at("log")).unwrap();
    let mut two = one.try_clone().unwrap();
    one.read_exact(&mut [0; 2]).unwrap();
    let mut rest = String::new();
    two.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "2345");
}

#[test]
fn opening_follows_the_rules() {
    let t = Folder::new();
    let f = t.at("f");
    assert_eq!(error(File::open(&f)), 2);
    assert_eq!(error(OpenOptions::new().write(true).open(&f)), 2);
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(&f).unwrap().write_all(b"text").unwrap();
    assert_eq!(OpenOptions::new().write(true).create_new(true).open(&f).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o7777, 0o600);
    assert_eq!(error(File::open(&f).unwrap().write(b"x")), 9);
    assert_eq!(error(OpenOptions::new().write(true).open(&f).unwrap().read(&mut [0; 4])), 9);
    assert_eq!(error(File::create(&t.0)), 21);
    assert_eq!(error(File::open(&t.0).unwrap().read(&mut [0; 4])), 21);
    assert_eq!(error(File::open(f.join("x"))), 20);
    assert_eq!(error(File::open(format!("{}/", f.display()))), 20);
    File::create(&f).unwrap();
    assert_eq!(fs::read(&f).unwrap(), b"");
    assert_eq!(error(File::open(t.at(&"x".repeat(256)))), 36);
}

#[test]
fn folders_and_names() {
    let t = Folder::new();
    fs::create_dir_all(t.at("a/b/c")).unwrap();
    assert_eq!(error(fs::create_dir(t.at("a"))), 17);
    assert_eq!(error(fs::create_dir(t.at("x/y"))), 2);
    // So many that one answer is not enough.
    for n in 0..700 {
        fs::write(t.at(&format!("a/b/{n:04} {}", "long ".repeat(20))), "").unwrap();
    }
    let all = names(&t.at("a/b"));
    assert_eq!((all.len(), &all[700]), (701, &"c".to_string()));
    let kinds = |p: &str| fs::read_dir(t.at(p)).unwrap().filter(|e| e.as_ref().unwrap().file_type().unwrap().is_dir()).count();
    assert_eq!(kinds("a/b"), 1);
    fs::write(t.at("one"), "1").unwrap();
    fs::write(t.at("two"), "2").unwrap();
    fs::rename(t.at("one"), t.at("two")).unwrap();
    assert_eq!(fs::read_to_string(t.at("two")).unwrap(), "1");
    assert_eq!(error(fs::rename(t.at("one"), t.at("two"))), 2);
    assert_eq!(error(fs::rename(t.at("a"), t.at("a/b/c/d"))), 22);
    assert_eq!(error(fs::rename(t.at("two"), t.at("a"))), 21);
    assert_eq!(error(fs::rename(t.at("a"), t.at("two"))), 20);
    assert_eq!(error(fs::remove_dir(t.at("a"))), 39);
    assert_eq!(error(fs::remove_dir(t.at("two"))), 20);
    fs::rename(t.at("a/b"), t.at("b")).unwrap();
    assert_eq!((names(&t.at("a")).len(), names(&t.0)), (0, vec!["a".to_string(), "b".into(), "two".into()]));
    // A file that is open stays until it is closed.
    let mut f = File::open(t.at("two")).unwrap();
    fs::remove_file(t.at("two")).unwrap();
    let mut text = String::new();
    f.read_to_string(&mut text).unwrap();
    assert_eq!((text.as_str(), t.at("two").exists()), ("1", false));
}

#[test]
fn links() {
    let t = Folder::new();
    fs::create_dir(t.at("real")).unwrap();
    fs::write(t.at("real/f"), "text").unwrap();
    symlink("real", t.at("soft")).unwrap();
    symlink("round", t.at("round")).unwrap();
    symlink("nothing", t.at("broken")).unwrap();
    assert_eq!(fs::read_to_string(t.at("soft/f")).unwrap(), "text");
    assert_eq!(fs::read_link(t.at("soft")).unwrap(), Path::new("real"));
    assert_eq!(t.at("soft/../soft/f").canonicalize().unwrap(), t.0.canonicalize().unwrap().join("real/f"));
    assert_eq!(error(File::open(t.at("round"))), 40);
    assert_eq!(t.at("broken").canonicalize().unwrap_err().kind(), ErrorKind::NotFound);
    assert!(t.at("broken").symlink_metadata().unwrap().is_symlink());
    fs::hard_link(t.at("real/f"), t.at("second")).unwrap();
    let (a, b) = (fs::metadata(t.at("real/f")).unwrap(), fs::metadata(t.at("second")).unwrap());
    assert_eq!((a.ino(), a.nlink()), (b.ino(), 2));
    assert_eq!(fs::hard_link(t.at("real/f"), t.at("second")).unwrap_err().kind(), ErrorKind::AlreadyExists);
    fs::remove_file(t.at("real/f")).unwrap();
    assert_eq!(fs::read_to_string(t.at("second")).unwrap(), "text");
    // To remove the link does not remove what is behind it.
    fs::remove_file(t.at("soft")).unwrap();
    assert!(t.at("real").is_dir());
    // Only a new one: a link that leads to nothing is also something.
    symlink("nowhere", t.at("trap")).unwrap();
    assert_eq!(error(OpenOptions::new().write(true).create_new(true).open(t.at("trap"))), 17);
    assert!(!t.at("nowhere").exists());
    // "No links" means none.
    symlink("second", t.at("door")).unwrap();
    assert_eq!(error(OpenOptions::new().read(true).custom_flags(0o400_000).open(t.at("door"))), 40);
}

#[test]
fn rights_and_times() {
    let t = Folder::new();
    let f = File::create(t.at("f")).unwrap();
    fs::set_permissions(t.at("f"), fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(f.metadata().unwrap().mode() & 0o7777, 0o640);
    f.set_permissions(fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::metadata(t.at("f")).unwrap().mode(), 0o100_600);
    let then = SystemTime::UNIX_EPOCH + Duration::new(1_000_000_000, 5);
    f.set_modified(then).unwrap();
    assert_eq!(fs::metadata(t.at("f")).unwrap().modified().unwrap(), then);
    fs::write(t.at("f"), "new").unwrap();
    let new = fs::metadata(t.at("f")).unwrap().modified().unwrap();
    assert!(new > then && SystemTime::now().duration_since(new).unwrap_or_default() < Duration::from_secs(3600));
    // After the day on which this was written.
    assert!(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() > 1_798_000_000);
}

#[test]
fn threads_and_locks() {
    let sum = Arc::new(Mutex::new(0u64));
    let all: Vec<_> = (0..50u64)
        .map(|n| {
            let sum = sum.clone();
            thread::spawn(move || {
                for i in 0..1000 {
                    *sum.lock().unwrap() += n * i;
                }
                // Decimal numbers and own data of a thread stay right.
                thread_local!(static OWN: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) });
                OWN.set(n as f64 / 3.0);
                thread::sleep(Duration::from_millis(5));
                OWN.get() * 3.0
            })
        })
        .collect();
    let back: f64 = all.into_iter().map(|t| t.join().unwrap()).sum();
    assert!((back - 1225.0).abs() < 1e-6);
    assert_eq!(*sum.lock().unwrap(), 1225 * 499_500);
    // Many short ones after each other: their stacks are used again.
    for n in 0..300 {
        assert_eq!(thread::spawn(move || n).join().unwrap(), n);
    }
    // Nobody waits for these.
    let (tell, hear) = mpsc::channel();
    for n in 0..100 {
        let tell = tell.clone();
        drop(thread::spawn(move || tell.send(n).unwrap()));
    }
    drop(tell);
    assert_eq!(hear.iter().sum::<i32>(), 4950);
    let (barrier, lock) = (Arc::new(Barrier::new(4)), Arc::new(RwLock::new(0)));
    let all: Vec<_> = (0..4).map(|_| { let (b, l) = (barrier.clone(), lock.clone()); thread::spawn(move || { b.wait(); *l.write().unwrap() += 1; b.wait(); *l.read().unwrap() }) }).collect();
    assert!(all.into_iter().all(|t| t.join().unwrap() == 4));
}

#[test]
fn a_mistake_in_a_thread_stays_there() {
    let bad = thread::spawn(|| {
        let _text = String::from("goes away on the way out");
        panic!("on purpose");
    });
    assert!(bad.join().is_err());
}

#[test]
fn time_goes_on() {
    let start = Instant::now();
    thread::sleep(Duration::from_millis(30));
    assert!(start.elapsed() >= Duration::from_millis(30));
    let pair = (Mutex::new(false), Condvar::new());
    let start = Instant::now();
    let (_open, late) = pair.1.wait_timeout(pair.0.lock().unwrap(), Duration::from_millis(20)).unwrap();
    assert!(late.timed_out() && start.elapsed() >= Duration::from_millis(20));
    let (_tell, hear) = mpsc::channel::<()>();
    assert_eq!(hear.recv_timeout(Duration::from_millis(10)), Err(mpsc::RecvTimeoutError::Timeout));
}

#[test]
fn much_memory_comes_and_goes() {
    // Grows many times, so it has to move.
    let mut all: Vec<u64> = vec![];
    (0..2_000_000).for_each(|n| all.push(n));
    assert!(all.iter().enumerate().all(|(n, v)| n as u64 == *v));
    all.truncate(10);
    all.shrink_to_fit();
    assert_eq!(all.iter().sum::<u64>(), 45);
    // More than there is, if it did not come back.
    for n in 0..200u8 {
        let one = vec![n | 1; 4 << 20];
        assert_eq!(one[(4 << 20) - 1], n | 1);
    }
}

#[test]
fn numbers_nobody_can_guess() {
    let mut both = [[0u8; 4096]; 2];
    for one in &mut both {
        File::open("/dev/urandom").unwrap().read_exact(one).unwrap();
    }
    assert_ne!(both[0], both[1]);
    let mut seen = [false; 256];
    both.iter().flatten().for_each(|b| seen[*b as usize] = true);
    assert!(seen.iter().filter(|s| **s).count() > 250);
}

#[test]
fn words_and_settings() {
    assert!(std::env::args().next().is_some_and(|n| n.contains("linux")));
    assert!(std::env::var("NOBODY").is_err() || std::env::var("NOBODY").unwrap() == "\u{e4}");
    let t = Folder::new();
    fs::create_dir(t.at("here")).unwrap();
    // Only this test uses names that are not whole.
    std::env::set_current_dir(t.at("here/../here/.")).unwrap();
    assert_eq!(std::env::current_dir().unwrap(), t.0.canonicalize().unwrap().join("here"));
    fs::write("f", "x").unwrap();
    assert_eq!(fs::read_to_string(t.at("here/f")).unwrap(), "x");
    std::env::set_current_dir("/").unwrap();
}

/// These run only on our own kernel. `src/bin/inside.rs` starts them, each with other folders.
mod walls {
    use super::*;

    #[test]
    #[ignore = "only on our own kernel"]
    fn first() {
        for f in ["/tmp/own", "/tmp/look", "/tmp/both", "/tmp/secret"] {
            fs::create_dir_all(f).unwrap();
        }
        fs::write("/tmp/look/book", "book").unwrap();
        fs::write("/tmp/secret/s", "secret").unwrap();
        let _ = symlink("/tmp/secret", "/tmp/own/door");
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn less() {
        fs::write("/tmp/own/f", "mine").unwrap();
        assert_eq!(fs::read_to_string("/tmp/look/book").unwrap(), "book");
        assert_eq!(error(fs::write("/tmp/look/book", "x")), 30);
        assert_eq!(error(fs::write("/tmp/look/new", "x")), 30);
        assert_eq!(error(fs::set_permissions("/tmp/look/book", fs::Permissions::from_mode(0o0))), 30);
        assert_eq!(error(File::open("/tmp/look/book").unwrap().set_permissions(fs::Permissions::from_mode(0o0))), 30);
        for p in ["/tmp/secret", "/tmp/secret/s", "/tmp/own/door", "/tmp/own/door/s", "/tmp/own/../secret/s", "/tmp/both", "/home/Mascot", "/tmp/new", "/tmp/secret/none/x", "/tmp/secret/s/x", "/none/x"] {
            assert_eq!(error(fs::metadata(p)), 13, "{p}");
            assert_eq!(error(fs::write(p, "x")), 13, "{p}");
        }
        // It may go through this folder, but not look at what is there.
        assert_eq!(error(fs::read_dir("/tmp").and_then(|mut all| all.next().unwrap())), 13);
        assert_eq!(error(fs::rename("/tmp/own/f", "/tmp/secret/f")), 13);
        assert_eq!(error(fs::hard_link("/tmp/look/book", "/tmp/own/book")), 30);
        assert_eq!(error(fs::remove_dir_all("/tmp/own/door/s")), 13);
    }

    /// Two programs talk through one folder. Each step waits for the other.
    fn there(path: &str) -> String {
        loop {
            match fs::read_to_string(path) {
                Ok(text) if text.ends_with('.') => return text,
                _ => thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn writes() {
        for n in 0..50 {
            fs::write("/tmp/both/new", format!("{n}.")).unwrap();
            fs::rename("/tmp/both/new", format!("/tmp/both/{n}")).unwrap();
        }
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn reads() {
        for n in 0..50 {
            assert_eq!(there(&format!("/tmp/both/{n}")), format!("{n}."));
        }
        assert_eq!(error(fs::remove_file("/tmp/both/1")), 30);
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn full() {
        fs::write("/data/before", "stays").unwrap();
        let mut f = File::create("/data/huge").unwrap();
        let part = vec![7; 1 << 20];
        let mut count = 0;
        let e = loop {
            if let Err(e) = f.write_all(&part) {
                break e;
            }
            count += 1;
            assert!(count < 1000);
        };
        assert_eq!((e.raw_os_error(), count > 5), (Some(28), true));
        assert_eq!(fs::read_to_string("/data/before").unwrap(), "stays");
        drop(f);
        fs::remove_file("/data/huge").unwrap();
        fs::write("/data/after", &part).unwrap();
    }
}

/// The program with the files ends and starts again while we have a file open. All files are gone then.
/// An old number must not lead to a new file.
#[test]
#[ignore = "only on our own kernel"]
fn files_restart() {
    let mut old = File::create("/data/old").unwrap();
    fs::write("/data/ready", "").unwrap();
    while old.write_all(b"old").is_ok() {
        thread::sleep(Duration::from_millis(5));
    }
    let mut new = loop {
        match File::create("/data/new") {
            Ok(f) => break f,
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
    };
    assert_eq!(error(old.write_all(b"old")), 9);
    drop(old);
    new.write_all(b"new").unwrap();
    assert_eq!(fs::read_to_string("/data/new").unwrap(), "new");
}

/// Files on the encrypted disk. The names and texts here must not be found on it from outside.
mod disk {
    use super::*;

    fn numbers() -> Vec<u8> {
        (0..500_000u32).flat_map(|n| (n * 7).to_le_bytes()).collect()
    }

    fn check() {
        assert_eq!(fs::read_to_string("/home/Mascot/shopping list").unwrap(), "buy milk and honey");
        assert!(fs::read("/data/deep/down/numbers").unwrap() == numbers());
        assert_eq!(fs::read_to_string("/data/soft").unwrap(), "buy milk and honey");
        assert_eq!(fs::metadata("/data/second").unwrap().nlink(), 2);
        assert_eq!(fs::metadata("/data/second").unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata("/data/second").unwrap().modified().unwrap(), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000));
        assert!(!Path::new("/data/gone").exists());
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn first() {
        fs::create_dir_all("/data/deep/down").unwrap();
        fs::write("/home/Mascot/shopping list", "buy milk and honey").unwrap();
        fs::write("/data/gone", numbers()).unwrap();
        fs::rename("/data/gone", "/data/deep/down/numbers").unwrap();
        symlink("/home/Mascot/shopping list", "/data/soft").unwrap();
        let f = OpenOptions::new().write(true).create_new(true).mode(0o600).open("/data/first").unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
        fs::hard_link("/data/first", "/data/second").unwrap();
        f.sync_all().unwrap();
        check();
        // Between memory and disk, a file can only be copied.
        fs::write("/tmp/x", "x").unwrap();
        assert_eq!(error(fs::rename("/tmp/x", "/data/x")), 18);
        fs::copy("/tmp/x", "/data/x").unwrap();
        fs::remove_file("/data/x").unwrap();
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn again() {
        check();
        for ready in ["/data/ready", "/data/ready-disk"] {
            fs::remove_file(ready).unwrap();
        }
        println!("saved before: {}", fs::read_to_string("/data/count").unwrap());
    }

    /// The program with the files ends, or the driver of the disk. All that was saved is still there.
    #[test]
    #[ignore = "only on our own kernel"]
    fn goes_on() {
        // The first time it is the program with the files, the second time the driver.
        let ready = if Path::new("/data/ready").exists() { "/data/ready-disk" } else { "/data/ready" };
        fs::write(ready, "").unwrap();
        let start = Instant::now();
        // For some time nothing may work, but what works is right.
        while start.elapsed() < Duration::from_secs(2) {
            let n = start.elapsed().as_nanos().to_string();
            if File::create("/data/n").and_then(|mut f| f.write_all(n.as_bytes()).and_then(|()| f.sync_all())).is_ok()
                && let Ok(there) = fs::read_to_string("/data/n")
            {
                assert_eq!(there, n);
            }
            thread::sleep(Duration::from_millis(1));
        }
        check();
    }

    /// Until somebody cuts the power.
    #[test]
    #[ignore = "never ends"]
    fn endless() {
        for n in 0..u64::MAX {
            fs::write("/data/count.new", n.to_string()).unwrap();
            fs::rename("/data/count.new", "/data/count").unwrap();
            println!("saved {n}");
        }
    }
}

/// How a program can end.
mod ends {
    #[test]
    #[ignore = "ends the program"]
    fn abort() {
        std::process::abort();
    }

    #[test]
    #[ignore = "ends the program"]
    fn code() {
        std::process::exit(42);
    }

    #[test]
    #[ignore = "ends the program"]
    #[allow(unconditional_recursion)]
    fn stack() {
        fn deeper(n: [u64; 100]) -> u64 {
            std::hint::black_box(deeper(std::hint::black_box(n))) + n[0]
        }
        deeper([1; 100]);
    }

    #[test]
    #[ignore = "ends the program"]
    fn address() {
        // SAFETY: it is wrong on purpose.
        unsafe { std::hint::black_box(0x10 as *const u64).read_volatile() };
    }
}
