//! Keeps the computer online by cable. This part is root: it switches the network card on and sets
//! the address. It never reads from the network itself. A process with no rights does that.
use crate::dhcp::{self, Lease};
use crate::init::{ENDING, check};
use std::ffi::CString;
use std::fs;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A user that owns nothing and runs nothing else.
const NOBODY: u32 = 1001;
/// The computer slept. The cable may lead to another place now, and the address may be too old.
pub static WOKE: AtomicBool = AtomicBool::new(false);
const CARDS: &str = "/sys/class/net";

/// Never ends. Cables come and go.
pub fn keep() {
    let _ = fs::create_dir_all("/etc").and_then(|()| fs::write("/etc/hosts", "127.0.0.1 localhost\n"));
    // Nobody finds this computer by asking around. It speaks the old address format only, for now.
    for (name, value) in [("ipv4/icmp_echo_ignore_all", "1"), ("ipv6/conf/all/disable_ipv6", "1"), ("ipv6/conf/default/disable_ipv6", "1")] {
        let _ = fs::write(format!("/proc/sys/net/{name}"), value);
    }
    let mut now: Option<(String, Lease, Instant)> = None;
    let mut next = Instant::now();
    loop {
        let cable = cable();
        let woke = WOKE.swap(false, Ordering::SeqCst);
        // Without the cable, or when its time is over, the address is not ours any more.
        let over = now.as_ref().is_some_and(|(card, lease, since)| woke || cable.as_ref() != Some(card) || since.elapsed().as_secs() >= lease.seconds.into());
        if over && let Some((card, ..)) = now.take() {
            let _ = set(&card, None);
            println!("network: not connected");
            next = Instant::now();
        }
        if let Some(card) = cable.filter(|_| Instant::now() >= next && !ENDING.load(Ordering::SeqCst)) {
            let change = |lease: Lease| {
                // Another address: the old way out must go first.
                if now.as_ref().is_some_and(|(_, old, _)| (old.address, old.mask, old.router) != (lease.address, lease.mask, lease.router)) {
                    set(&card, None)?;
                }
                set(&card, Some(&lease)).map(|()| lease)
            };
            match ask(&card).and_then(change) {
                Ok(lease) => {
                    if now.is_none() {
                        println!("network: connected");
                    }
                    // Half of the time is left to ask again.
                    next = Instant::now() + Duration::from_secs(lease.seconds as u64 / 2);
                    now = Some((card, lease, Instant::now()));
                }
                Err(_) => next = Instant::now() + Duration::from_secs(10),
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The first network card with a cable that leads somewhere. Each card is switched on for this.
fn cable() -> Option<String> {
    let cards = fs::read_dir(CARDS).into_iter().flatten().flatten().filter_map(|c| c.file_name().into_string().ok());
    let mut cards: Vec<_> = cards.filter(|c| c != "lo").collect();
    cards.sort();
    cards.into_iter().find(|c| switch_on(c).is_ok() && fs::read_to_string(format!("{CARDS}/{c}/carrier")).is_ok_and(|t| t.trim() == "1"))
}

/// The answer is only one short line. It is checked here again.
fn ask(card: &str) -> io::Result<Lease> {
    let socket = UdpSocket::bind("0.0.0.0:68")?;
    socket.set_broadcast(true)?;
    let name = CString::new(card)?;
    // SAFETY: the name lives until the call is over, and its length is right.
    check(unsafe { libc::setsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_BINDTODEVICE, name.as_ptr().cast(), name.as_bytes().len() as _) })?;
    let mut asks = Command::new("/init")
        .args(["get-address", fs::read_to_string(format!("{CARDS}/{card}/address"))?.trim()])
        .uid(NOBODY)
        .gid(NOBODY)
        .env_clear()
        .stdin(OwnedFd::from(socket))
        .stdout(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    asks.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?.take(300).read_to_string(&mut line)?;
    let _ = asks.wait(); // the first process may have seen its end already
    line.parse().map_err(|()| io::ErrorKind::InvalidData.into())
}

/// The process with no rights. Its input is the socket.
pub fn get_address(card: Option<String>) -> Result<(), String> {
    let card = card.as_deref().and_then(dhcp::card).ok_or("no network card")?;
    let socket: UdpSocket = io::stdin().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?.into();
    let mut id = [0; 4];
    getrandom::fill(&mut id).map_err(|e| e.to_string())?;
    let lease = dhcp::ask(&socket, SocketAddrV4::new(Ipv4Addr::BROADCAST, 67), card, id, &[1000, 2000, 4000]);
    println!("{}", lease.map_err(|e| format!("network: {e}"))?);
    Ok(())
}

fn request(card: &str) -> io::Result<(UdpSocket, libc::ifreq)> {
    // SAFETY: zero is a good value for every part of the struct.
    let mut r: libc::ifreq = unsafe { std::mem::zeroed() };
    let room = r.ifr_name.len() - 1; // the last one stays 0
    for (to, from) in r.ifr_name[..room].iter_mut().zip(card.bytes()) {
        *to = from as _;
    }
    Ok((UdpSocket::bind("0.0.0.0:0")?, r))
}

pub fn switch_on(card: &str) -> io::Result<()> {
    let (socket, mut r) = request(card)?;
    r.ifr_ifru.ifru_flags = libc::IFF_UP as _;
    // SAFETY: the call reads the struct that belongs to it.
    check(unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCSIFFLAGS as _, &r) })
}

fn address(ip: Ipv4Addr) -> libc::sockaddr {
    // SAFETY: zero is a good value for every part of the struct.
    let mut a: libc::sockaddr = unsafe { std::mem::zeroed() };
    a.sa_family = libc::AF_INET as _;
    for (to, from) in a.sa_data[2..].iter_mut().zip(ip.octets()) {
        *to = from as _;
    }
    a
}

/// Without a lease, the card has no address, and nothing can come or go.
fn set(card: &str, lease: Option<&Lease>) -> io::Result<()> {
    let names: String = lease.iter().flat_map(|l| &l.names).map(|n| format!("nameserver {n}\n")).collect();
    fs::write("/etc/resolv.conf", format!("{names}options timeout:3\n"))?;
    let (socket, mut r) = request(card)?;
    let mut tell = |what, ip| {
        r.ifr_ifru.ifru_addr = address(ip);
        // SAFETY: the call reads the struct that belongs to it.
        check(unsafe { libc::ioctl(socket.as_raw_fd(), what as _, &r) })
    };
    let Some(lease) = lease else { return tell(libc::SIOCSIFADDR, Ipv4Addr::UNSPECIFIED) };
    tell(libc::SIOCSIFADDR, lease.address)?;
    tell(libc::SIOCSIFNETMASK, lease.mask)?;
    // SAFETY: zero is a good value for every part of the struct.
    let mut way: libc::rtentry = unsafe { std::mem::zeroed() };
    (way.rt_dst, way.rt_genmask, way.rt_gateway) = (address(Ipv4Addr::UNSPECIFIED), address(Ipv4Addr::UNSPECIFIED), address(lease.router));
    way.rt_flags = (libc::RTF_UP | libc::RTF_GATEWAY) as _;
    // SAFETY: the call reads the struct that belongs to it.
    match check(unsafe { libc::ioctl(socket.as_raw_fd(), libc::SIOCADDRT as _, &way) }) {
        Err(e) if e.raw_os_error() != Some(libc::EEXIST) => Err(e),
        _ => Ok(()),
    }
}
