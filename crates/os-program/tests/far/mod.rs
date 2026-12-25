//! Somebody outside for the tests of the network. The first byte of a call says what it does.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::thread;

/// Sends back what comes, until the other side has said all.
pub const ECHO: u8 = b'e';
/// Sends `MUCH` numbers and ends.
pub const GIVES: u8 = b'g';
/// Says one word, and breaks the call off.
pub const BREAKS: u8 = b'b';
/// Never says anything.
pub const SILENT: u8 = b's';

pub const MUCH: usize = 3 << 20;

pub fn number(n: usize) -> u8 {
    (n.wrapping_mul(31) >> 3) as u8
}

/// The same port for calls and for single messages. It answers until the program ends.
pub fn start() -> SocketAddr {
    // Windows gives out one port after the other, and keeps blocks of 100 or more closed for messages.
    // So this goes through all of them once.
    let (calls, mail) = (0..16_384)
        .find_map(|_| {
            let calls = TcpListener::bind("127.0.0.1:0").ok()?;
            let mail = UdpSocket::bind(calls.local_addr().ok()?).ok()?;
            Some((calls, mail))
        })
        .expect("a free port");
    let at = calls.local_addr().unwrap();
    thread::spawn(move || {
        let mut bytes = [0; 2000];
        loop {
            // On Windows, there is an error here when somebody did not take our last answer.
            if let Ok((n, from)) = mail.recv_from(&mut bytes) {
                let _ = mail.send_to(&bytes[..n], from);
            }
        }
    });
    thread::spawn(move || {
        for s in calls.incoming().flatten() {
            thread::spawn(move || answer(s));
        }
    });
    at
}

fn answer(mut s: TcpStream) -> Option<()> {
    let mut what = [0];
    s.read_exact(&mut what).ok()?;
    match what[0] {
        ECHO => {
            let mut bytes = vec![0; 50_000];
            loop {
                match s.read(&mut bytes).ok()? {
                    0 => return Some(()),
                    n => s.write_all(&bytes[..n]).ok()?,
                }
            }
        }
        GIVES => s.write_all(&(0..MUCH).map(number).collect::<Vec<u8>>()).ok(),
        BREAKS => {
            s.write_all(b"word").ok()?;
            // Wait until it was read. Then there is something that we never read, so this is no good end.
            s.read_exact(&mut what).ok()?;
            s.peek(&mut what).ok().map(|_| ())
        }
        SILENT => s.read(&mut what).ok().map(|_| ()),
        _ => None,
    }
}
