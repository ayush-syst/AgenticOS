//! What our programs need from Linux. These tests pass on real Linux, and on our own kernel with the
//! helper (`src/linux.rs`). So the helper does the same as the real one.
#![cfg(target_os = "linux")]

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write, pipe};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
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

/// What `poll` says about these: something to read (1), room to write (4), the other side is gone (16).
fn ready(all: &[(i32, i16)], most: i32) -> Vec<i16> {
    #[repr(C)]
    struct Poll(i32, i16, i16);
    unsafe extern "C" {
        fn poll(all: *mut Poll, count: u64, most: i32) -> i32;
    }
    let mut list: Vec<Poll> = all.iter().map(|(fd, want)| Poll(*fd, *want, 0)).collect();
    // SAFETY: the list has this length and lives until the call is over.
    let count = unsafe { poll(list.as_mut_ptr(), list.len() as u64, most) };
    assert_eq!(count as usize, list.iter().filter(|p| p.2 != 0).count());
    list.iter().map(|p| p.2).collect()
}

#[test]
fn pipes_carry_all_in_order() {
    let (mut from, mut to) = pipe().unwrap();
    assert_eq!(ready(&[(from.as_raw_fd(), 1), (to.as_raw_fd(), 4)], 0), [0, 4]);
    // Much more than a pipe can hold, so both have to wait for each other.
    let big: Vec<u8> = (0..700_000u32).flat_map(|n| n.to_le_bytes()).collect();
    let copy = big.clone();
    let writer = thread::spawn(move || {
        to.write_all(&copy).unwrap();
        let mut second = to.try_clone().unwrap();
        drop(to);
        second.write_all(b"end").unwrap();
    });
    let mut all = vec![0; 3];
    from.read_exact(&mut all).unwrap(); // a small part of a large one
    from.read_to_end(&mut all).unwrap();
    writer.join().unwrap();
    assert!(all.strip_suffix(b"end").unwrap() == big);
    assert_eq!(from.read(&mut [0; 9]).unwrap(), 0, "it stays at its end");

    // Nobody reads any more.
    let (from, mut to) = pipe().unwrap();
    drop(from);
    assert_eq!(to.write(b"x").unwrap_err().kind(), ErrorKind::BrokenPipe);
    // The wrong side.
    let (from, _to) = pipe().unwrap();
    // SAFETY: `from` stays open until the end, and `ManuallyDrop` does not close it twice.
    let mut wrong = std::mem::ManuallyDrop::new(unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(from.as_raw_fd()) });
    assert_eq!(error(wrong.write(b"x")), 9);
}

#[test]
fn poll_wakes_up_for_the_right_one() {
    let (mut a, wake_a) = pipe().unwrap();
    let (b, wake_b) = pipe().unwrap();
    let both = [(a.as_raw_fd(), 1), (b.as_raw_fd(), 1), (-1, 1)];
    let start = Instant::now();
    assert_eq!(ready(&both, 30), [0; 3]);
    assert!(start.elapsed() >= Duration::from_millis(30));
    let later = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        (&wake_a).write_all(b"12").unwrap();
        wake_a
    });
    assert_eq!(ready(&both, -1), [1, 0, 0]);
    let _wake_a = later.join().unwrap();
    a.read_exact(&mut [0]).unwrap();
    assert_eq!(ready(&both, -1), [1, 0, 0], "one byte is still there");
    a.read_exact(&mut [0]).unwrap();
    assert_eq!(ready(&both, 0), [0; 3]);
    drop(wake_b);
    assert_eq!(ready(&both, -1)[1] & 16, 16, "the other side is gone");
}

#[test]
fn two_sides_talk() {
    let (mut a, mut b) = UnixStream::pair().unwrap();
    a.write_all(b"one\ntwo\n").unwrap();
    let mut four = [0; 4];
    b.read_exact(&mut four).unwrap();
    assert_eq!(&four, b"one\n");
    b.write_all(b"back").unwrap();
    a.read_exact(&mut four).unwrap();
    assert_eq!(&four, b"back");
    // Only as long as it was told to wait.
    a.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    assert_eq!(a.read(&mut four).unwrap_err().kind(), ErrorKind::WouldBlock);
    a.set_nonblocking(true).unwrap();
    assert_eq!(a.read(&mut four).unwrap_err().kind(), ErrorKind::WouldBlock);
    // One direction ends, and the other one goes on.
    a.shutdown(std::net::Shutdown::Write).unwrap();
    let mut rest = vec![];
    b.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"two\n");
    assert_eq!(a.write(b"x").unwrap_err().kind(), ErrorKind::BrokenPipe);
    b.write_all(b"last").unwrap();
    a.set_nonblocking(false).unwrap();
    a.read_exact(&mut four).unwrap();
    assert_eq!(&four, b"last");
}

#[test]
fn calls_inside_the_computer() {
    let house = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = house.local_addr().unwrap();
    assert!(at.port() != 0 && at.ip().is_loopback());
    assert_eq!(TcpListener::bind(at).unwrap_err().kind(), ErrorKind::AddrInUse);
    let calls: Vec<_> = (0..8u32)
        .map(|n| {
            thread::spawn(move || {
                let mut s = TcpStream::connect(at).unwrap();
                assert_eq!(s.peer_addr().unwrap(), at);
                s.write_all(&n.to_le_bytes()).unwrap();
                let mut big = vec![];
                s.read_to_end(&mut big).unwrap();
                assert!(big.len() == 200_000 && big.iter().all(|b| *b == n as u8));
            })
        })
        .collect();
    let mut seen = 0;
    for _ in 0..8 {
        let (mut s, from) = house.accept().unwrap();
        assert!(from.ip().is_loopback());
        let mut n = [0; 4];
        s.read_exact(&mut n).unwrap();
        seen |= 1 << n[0];
        s.write_all(&vec![n[0]; 200_000]).unwrap();
    }
    calls.into_iter().for_each(|c| c.join().unwrap());
    assert_eq!(seen, 0xFF);
    drop(house);
    assert_eq!(TcpStream::connect(at).unwrap_err().kind(), ErrorKind::ConnectionRefused);
    TcpListener::bind(at).unwrap();
}

#[test]
fn a_locked_file_is_taken() {
    let t = Folder::new();
    let open = || OpenOptions::new().write(true).create(true).truncate(false).open(t.at("lock")).unwrap();
    let (one, two) = (open(), open());
    one.lock().unwrap();
    assert!(matches!(two.try_lock(), Err(fs::TryLockError::WouldBlock)));
    assert!(matches!(two.try_lock_shared(), Err(fs::TryLockError::WouldBlock)));
    let waits = thread::spawn(move || {
        two.lock().unwrap();
        two
    });
    thread::sleep(Duration::from_millis(20));
    one.unlock().unwrap();
    let two = waits.join().unwrap();
    assert!(one.try_lock().is_err());
    drop(two); // closing it is enough
    one.try_lock_shared().unwrap();
    open().try_lock_shared().unwrap();
}

mod far;

/// On our own kernel, `FAR` says where somebody outside of the virtual machine is.
mod online {
    use super::*;
    use std::net::{Shutdown, SocketAddr, ToSocketAddrs, UdpSocket};
    use std::sync::LazyLock;

    static FAR: LazyLock<SocketAddr> = LazyLock::new(|| {
        let Ok(at) = std::env::var("FAR") else { return far::start() };
        // Our kernel starts together with the network, which has no address yet.
        while fs::read_to_string("/proc/net/route").unwrap().lines().count() < 2 {
            thread::sleep(Duration::from_millis(20));
        }
        at.parse().unwrap()
    });

    fn call(what: u8) -> TcpStream {
        let mut s = TcpStream::connect(*FAR).unwrap();
        s.write_all(&[what]).unwrap();
        s
    }

    #[test]
    fn much_goes_there_and_back() {
        let mut s = call(far::ECHO);
        assert_eq!(s.peer_addr().unwrap(), *FAR);
        let mine = s.local_addr().unwrap();
        assert!(mine.port() != 0 && !mine.ip().is_unspecified());
        let mut to = s.try_clone().unwrap();
        let writer = thread::spawn(move || {
            to.write_all(&(0..far::MUCH).map(far::number).collect::<Vec<u8>>()).unwrap();
            // We are done, but we still want to hear.
            to.shutdown(Shutdown::Write).unwrap();
            assert_eq!(to.write(b"x").unwrap_err().kind(), ErrorKind::BrokenPipe);
        });
        let mut all = vec![];
        s.read_to_end(&mut all).unwrap();
        writer.join().unwrap();
        assert!(all.len() == far::MUCH && all.iter().enumerate().all(|(n, b)| *b == far::number(n)));
        assert_eq!(s.read(&mut [0; 9]).unwrap(), 0, "it stays at its end");
    }

    #[test]
    fn a_slow_reader_gets_all() {
        let mut s = call(far::GIVES);
        let mut first = [0; 10];
        s.read_exact(&mut first).unwrap();
        thread::sleep(Duration::from_millis(300)); // all places on the way are full now
        let mut all = first.to_vec();
        s.read_to_end(&mut all).unwrap();
        assert!(all.len() == far::MUCH && all.iter().enumerate().all(|(n, b)| *b == far::number(n)));
        // Whoever goes away early does no harm.
        for _ in 0..5 {
            call(far::GIVES).read_exact(&mut first).unwrap();
        }
    }

    #[test]
    fn many_calls_at_the_same_time() {
        // They are all open together, and more than one `wait` could take before. QEMU on Windows can't
        // look after more than 64 calls. So some of the open ones are for single messages.
        let _mail: Vec<_> = (0..40).map(|_| UdpSocket::bind("0.0.0.0:0").unwrap()).collect();
        let mut all: Vec<_> = (0..40).map(|_| call(far::ECHO)).collect();
        for (n, s) in all.iter_mut().enumerate() {
            s.write_all(&[n as u8; 1000]).unwrap();
        }
        for (n, mut s) in all.into_iter().enumerate() {
            let mut back = [0; 1000];
            s.read_exact(&mut back).unwrap();
            assert!(back == [n as u8; 1000]);
        }
    }

    /// On our kernel, this has a start of its own: QEMU on Windows doesn't notice that a call is refused.
    #[test]
    fn nobody_is_there() {
        let nobody = SocketAddr::new(FAR.ip(), 1);
        assert_eq!(TcpStream::connect(nobody).unwrap_err().kind(), ErrorKind::ConnectionRefused);
        assert_eq!(TcpStream::connect_timeout(&nobody, Duration::from_secs(30)).unwrap_err().kind(), ErrorKind::ConnectionRefused);
    }

    /// The way is full when we say that this was all. The other side still learns it.
    #[test]
    fn the_end_is_not_lost() {
        for wait_first in [false, true] {
            let door = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut s = TcpStream::connect(door.local_addr().unwrap()).unwrap();
            let mut other = door.accept().unwrap().0;
            s.set_nonblocking(true).unwrap();
            let mut sent = 0;
            while let Ok(n) = s.write(&[7; 30_000]) {
                sent += n;
            }
            s.shutdown(Shutdown::Write).unwrap();
            s.set_nonblocking(false).unwrap();
            let reader = thread::spawn(move || {
                let mut all = vec![];
                other.read_to_end(&mut all).unwrap();
                other.write_all(b"thanks").unwrap();
                all.len()
            });
            if wait_first {
                assert_eq!(ready(&[(s.as_raw_fd(), 1)], -1)[0] & 1, 1);
            }
            let mut answer = [0; 6];
            s.read_exact(&mut answer).unwrap();
            assert_eq!((&answer, reader.join().unwrap()), (b"thanks", sent));
        }
    }

    #[test]
    fn errors_have_the_right_names() {
        // The other side breaks it off. This must not look like a good end.
        let mut s = call(far::BREAKS);
        let mut word = [0; 4];
        s.read_exact(&mut word).unwrap();
        assert_eq!(&word, b"word");
        s.write_all(b"more than anybody reads").unwrap();
        assert_eq!(s.read(&mut word).unwrap_err().kind(), ErrorKind::ConnectionReset);
        // Nobody says anything.
        let mut s = call(far::SILENT);
        s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert_eq!(s.read(&mut word).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(ready(&[(s.as_raw_fd(), 1)], 20), [0]);
        assert_eq!(ready(&[(s.as_raw_fd(), 5)], 20), [4]);
        s.set_nonblocking(true).unwrap();
        assert_eq!(s.read(&mut word).unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn a_call_can_begin_without_waiting() {
        let mut s = TcpStream::connect_timeout(&FAR, Duration::from_secs(30)).unwrap();
        assert!(s.take_error().unwrap().is_none());
        s.write_all(&[far::ECHO, 7]).unwrap();
        let mut one = [0];
        s.read_exact(&mut one).unwrap();
        assert_eq!(one, [7]);
    }

    #[test]
    fn single_messages() {
        let s = UdpSocket::bind("0.0.0.0:0").unwrap();
        assert_ne!(s.local_addr().unwrap().port(), 0);
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (mut to, mut tries) = ([0; 1500], 0);
        // Such messages may get lost.
        let mut ask = |bytes: &[u8]| {
            loop {
                tries += 1;
                assert!(tries < 20);
                assert_eq!(s.send_to(bytes, *FAR).unwrap(), bytes.len());
                match s.recv_from(&mut to) {
                    Ok((n, from)) => {
                        assert_eq!(from, *FAR);
                        return to[..n].to_vec();
                    }
                    Err(e) => assert_eq!(e.kind(), ErrorKind::WouldBlock),
                }
            }
        };
        assert_eq!(ask(b"one"), b"one");
        assert_eq!(ask(&[9; 1400]), [9; 1400]);
        // With one partner only.
        let s = UdpSocket::bind("0.0.0.0:0").unwrap();
        assert_eq!(s.send(b"x").unwrap_err().raw_os_error(), Some(89));
        s.connect(*FAR).unwrap();
        s.send(b"two").unwrap();
        assert_eq!(ready(&[(s.as_raw_fd(), 1)], 10_000), [1]);
        assert_eq!((s.recv(&mut to).unwrap(), &to[..3]), (3, &b"two"[..]));
        s.set_nonblocking(true).unwrap();
        assert_eq!(s.recv(&mut to).unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn this_computer_has_a_name() {
        let all: Vec<_> = "localhost:80".to_socket_addrs().unwrap().collect();
        assert!(all.iter().any(|a| a.to_string() == "127.0.0.1:80"), "{all:?}");
    }

    /// Only on our kernel. Meanwhile, `src/bin/inside.rs` ends the driver of the card and the one that
    /// speaks with the internet.
    #[test]
    #[ignore = "only on our own kernel"]
    fn comes_back() {
        // The new driver of the card goes on where the old one was, so nobody notices.
        let mut s = call(far::ECHO);
        fs::write("/data/ready-card", "").unwrap();
        for n in 0..200u32 {
            let mut back = [0; 4];
            s.write_all(&n.to_le_bytes()).unwrap();
            s.read_exact(&mut back).unwrap();
            assert_eq!(back, n.to_le_bytes());
            thread::sleep(Duration::from_millis(5));
        }
        // After the other one, the open calls are broken. New ones work as soon as there is an address.
        let mut s = call(far::SILENT);
        fs::write("/data/ready-net", "").unwrap();
        assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::ConnectionReset);
        while let Err(e) = TcpStream::connect(*FAR) {
            assert_eq!(e.kind(), ErrorKind::NetworkUnreachable);
            thread::sleep(Duration::from_millis(50));
        }
        a_call_can_begin_without_waiting();
        // The disk keeps them for the next start.
        fs::remove_file("/data/ready-card").unwrap();
        fs::remove_file("/data/ready-net").unwrap();
    }

    /// Only on our kernel, where this program has no right to the internet.
    #[test]
    #[ignore = "only on our own kernel"]
    fn may_not() {
        let at: SocketAddr = std::env::var("FAR").unwrap().parse().unwrap();
        assert_eq!(TcpStream::connect(at).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(UdpSocket::bind("0.0.0.0:0").unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert!(!Path::new("/proc/net/route").exists());
    }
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

    /// It may use the keyboard and not the mouse. Each time it opens one, it asks for it again.
    #[test]
    #[ignore = "only on our own kernel"]
    fn each_gets_its_own_answer() {
        let open = |n: usize| (0..1000).filter(|_| File::open(format!("/dev/input/event{}", n % 2)).is_ok()).count();
        let all: Vec<_> = (0..4).map(|n| thread::spawn(move || open(n))).collect();
        let all: Vec<_> = all.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(all, [1000, 0, 1000, 0]);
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

    /// With the rights of the real window.
    #[test]
    #[ignore = "only on our own kernel"]
    fn window() {
        let far = std::env::var("FAR").unwrap();
        assert_eq!(TcpStream::connect(far).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert!(OpenOptions::new().read(true).write(true).open("/dev/fb0").is_ok());
        assert!(File::open("/dev/input/event0").is_ok());
        for no in ["/data", "/home/Mascot", "/run/mascot", "/run/mascot/mascot.key"] {
            assert!(fs::read_dir(no).is_err() && File::open(no).is_err(), "{no}");
        }
        assert!(fs::write("/run/meeting/session", "").is_err());
        assert!(fs::write("/dev/input/event9", "").is_err());
    }

    /// With the rights of the real service.
    #[test]
    #[ignore = "only on our own kernel"]
    fn service() {
        for no in ["/dev/fb0", "/dev/input/event0", "/dev/input/event1", "/dev/input/event2", "/run/screen"] {
            assert!(File::open(no).is_err(), "{no}");
        }
        fs::write("/data/mine", "").and_then(|()| fs::remove_file("/data/mine")).unwrap();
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

/// Who may call whom.
mod calls {
    use super::*;

    const AT: &str = "127.0.0.1:4711";

    /// Answers until somebody says "end".
    #[test]
    #[ignore = "only on our own kernel"]
    fn answers() {
        let house = TcpListener::bind(AT).unwrap();
        loop {
            let (mut s, _) = house.accept().unwrap();
            let mut word = [0; 3];
            s.read_exact(&mut word).unwrap();
            s.write_all(&word).unwrap();
            if &word == b"end" {
                return;
            }
        }
    }

    /// Calls again and again. The one who connects them ends in between.
    #[test]
    #[ignore = "only on our own kernel"]
    fn asks() {
        let call = |word: &[u8; 3]| {
            let mut s = loop {
                match TcpStream::connect(AT) {
                    Ok(s) => break s,
                    // The other one is not there yet, or not again.
                    Err(e) => assert_eq!(e.kind(), ErrorKind::ConnectionRefused),
                }
                thread::sleep(Duration::from_millis(5));
            };
            s.write_all(word).unwrap();
            s.read_exact(&mut [0; 3]).unwrap();
            s
        };
        let _old = call(b"one");
        fs::write("/data/ready-talk", "").unwrap();
        while Path::new("/data/ready-talk").exists() {
            thread::sleep(Duration::from_millis(5));
        }
        call(b"two");
        call(b"end");
    }

    #[test]
    #[ignore = "only on our own kernel"]
    fn may_not() {
        assert_eq!(error(TcpStream::connect(AT)), 13);
        assert_eq!(error(TcpListener::bind(AT)), 13);
        assert!(UnixStream::pair().is_ok());
    }

    /// This one may call, but nobody may call it.
    #[test]
    #[ignore = "only on our own kernel"]
    fn only_calls() {
        assert_eq!(TcpStream::connect(AT).unwrap_err().kind(), ErrorKind::ConnectionRefused);
        assert_eq!(error(TcpListener::bind(AT)), 13);
        assert!(!Path::new("/dev/fb0").exists() || File::open("/dev/fb0").is_err());
        for n in 0..3 {
            assert!(File::open(format!("/dev/input/event{n}")).is_err());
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
