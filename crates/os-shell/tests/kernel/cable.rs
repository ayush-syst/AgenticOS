//! The other end of the network cable, played by the test. It gives an address, refuses each call, and
//! first sends all kinds of bad packets.
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::thread;

const OURS: [u8; 4] = [10, 0, 2, 2];
const THEIRS: [u8; 4] = [10, 0, 2, 15];
const CARD: [u8; 6] = [2, 0, 0, 0, 0, 9];
const SYN: u8 = 2;
const RST: u8 = 4;
const ACK: u8 = 16;

/// What the virtual machine answered when somebody outside called it: (port, flags).
pub type Answers = Arc<Mutex<Vec<(u16, u8)>>>;

/// -> what QEMU needs, and the answers
pub fn start() -> (String, Answers) {
    let ours = UdpSocket::bind("127.0.0.1:0").unwrap();
    let theirs = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let to = |what: &str, port: u16| format!("{what}.type=inet,{what}.host=127.0.0.1,{what}.port={port}");
    let how = format!("dgram,id=cable,{},{}", to("local", theirs.port()), to("remote", ours.local_addr().unwrap().port()));
    let answers = Answers::default();
    let all = answers.clone();
    thread::spawn(move || {
        let mut bytes = [0; 4000];
        loop {
            // On Windows, there is an error here while QEMU is not there.
            let Ok((n, _)) = ours.recv_from(&mut bytes) else { continue };
            for p in answer(&bytes[..n], &all) {
                let _ = ours.send_to(&p, theirs);
            }
        }
    });
    (how, answers)
}

fn answer(p: &[u8], answers: &Answers) -> Vec<Vec<u8>> {
    let card = &p[6..12];
    let (sort, rest) = (&p[12..14], &p[14..]);
    if sort == [8, 6] && rest[24..28] == OURS {
        return vec![[card, &CARD, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2], &CARD, &OURS, card, &rest[14..18]].concat()];
    }
    if sort != [8, 0] {
        return vec![];
    }
    let (from, what) = (&rest[12..16], &rest[20..]);
    let ports = [u16::from_be_bytes([what[0], what[1]]), u16::from_be_bytes([what[2], what[3]])];
    match rest[9] {
        17 if ports == [68, 67] => vec![frame(card, 17, [255; 4], &gives_address(&what[8..]))],
        6 if ports[1] == 1 && what[13] == SYN && from == THEIRS => {
            let next = u32::from_be_bytes(what[4..8].try_into().unwrap()) + 1;
            let tcp = |from, to, flags, next| frame(card, 6, THEIRS, &tcp(from, to, flags, next));
            let good = tcp(1, ports[0], SYN | ACK, next);
            let changed = |at: usize, to: u8| {
                let mut p = good.clone();
                p[at] = to;
                p
            };
            let long = |n: usize| [&good[..], &vec![0; n - good.len()]].concat();
            vec![
                // If one of these counts, the call is answered and not refused.
                good[..5].to_vec(),
                good[..14].to_vec(),
                good[..20].to_vec(),
                good[..40].to_vec(),
                long(1515),
                long(1600),
                long(3000),
                changed(14, 0x40), // a head without a length
                changed(14, 0x4F),
                changed(16, 0xFF), // longer than it is
                changed(24, good[24] ^ 1),
                changed(46, good[46] ^ 0xF0),
                changed(50, good[50] ^ 1),
                // Somebody outside calls.
                tcp(5000, 80, SYN, 0),
                tcp(5001, ports[0] ^ 1, SYN, 0),
                tcp(1, ports[0], RST | ACK, next),
            ]
        }
        6 if ports[1] >= 5000 => {
            answers.lock().unwrap().push((ports[0], what[13]));
            vec![]
        }
        _ => vec![],
    }
}

/// The sum that each part of a packet carries.
fn sum(all: &[u8]) -> [u8; 2] {
    let mut n: u32 = all.chunks(2).map(|c| u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0))).sum();
    while n > 0xFFFF {
        n = (n >> 16) + (n & 0xFFFF);
    }
    (!(n as u16)).to_be_bytes()
}

fn frame(card: &[u8], kind: u8, to: [u8; 4], what: &[u8]) -> Vec<u8> {
    let size = (20 + what.len() as u16).to_be_bytes();
    let mut head = [&[0x45, 0, size[0], size[1], 0, 0, 0x40, 0, 64, kind, 0, 0], &OURS[..], &to].concat();
    let sum = sum(&head);
    head[10..12].copy_from_slice(&sum);
    [card, &CARD, &[8, 0], &head, what].concat()
}

fn tcp(from: u16, to: u16, flags: u8, next: u32) -> Vec<u8> {
    let mut all = [&from.to_be_bytes()[..], &to.to_be_bytes(), &7u32.to_be_bytes(), &next.to_be_bytes(), &[0x50, flags, 0x40, 0, 0, 0, 0, 0]].concat();
    let sum = sum(&[&OURS[..], &THEIRS, &[0, 6, 0, 20], &all].concat());
    all[16..18].copy_from_slice(&sum);
    all
}

/// The answer to a question for an address (DHCP).
fn gives_address(asks: &[u8]) -> Vec<u8> {
    let mut all = asks[..240].to_vec();
    all[0] = 2;
    all[16..20].copy_from_slice(&THEIRS);
    // It looks for somebody (1), or takes the address (3).
    let kind = if asks[240..].windows(3).find(|o| o[..2] == [53, 1]).unwrap()[2] == 1 { 2 } else { 5 };
    all.extend([53, 1, kind, 54, 4]);
    all.extend(OURS);
    all.extend([51, 4, 0, 1, 0, 0, 1, 4, 255, 255, 255, 0, 3, 4]);
    all.extend(OURS);
    all.push(255);
    // A sum of 0 says that there is none.
    [&[0, 67, 0, 68][..], &(8 + all.len() as u16).to_be_bytes(), &[0, 0], &all].concat()
}
