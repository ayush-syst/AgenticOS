//! The internet, as Linux shows it to a program.
use super::talk::{GONE, IN, OUT, Stream, sleep_for, state};
use super::{Answer, linux, no};
use crate::manager::{GIVEN_UP, find};
use crate::{Handle, channel, format, look, net, pack, receive, send, unpack};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use core::sync::atomic::{AtomicU64, Ordering};
use os_core::abi::{Wait, error, news};

/// An address and a port.
pub type Place = ([u8; 4], u16);

/// Asks the program that speaks with the internet.
fn ask(numbers: &[u64], thing: impl Fn() -> Answer<Option<Handle>>) -> Answer<Vec<u64>> {
    let l = linux();
    l.net.with(|line| {
        loop {
            if line.is_none() {
                *line = match find(&l.manager, "net0") {
                    Ok(all) => all.into_iter().next(),
                    Err(error::EMPTY | GIVEN_UP) => return Err(no::NO_WAY),
                    Err(_) => return Err(no::ACCESS),
                };
            }
            let to = line.as_ref().ok_or(no::ACCESS)?;
            match send(to, &pack(numbers), thing()?.into_iter().collect()).and_then(|()| receive(to)) {
                Ok(m) => {
                    let ([code], mut rest) = unpack::<1>(&m.bytes).ok_or(no::BROKEN)?;
                    if code != 0 {
                        return Err(error_of(code));
                    }
                    let mut all = vec![];
                    while let Some(([n], more)) = unpack::<1>(rest) {
                        all.push(n);
                        rest = more;
                    }
                    return Ok(all);
                }
                Err(error::CLOSED) => *line = None,
                Err(_) => return Err(no::BROKEN),
            }
        }
    })
}

fn error_of(code: u64) -> i64 {
    match code as i64 {
        net::OFFLINE => no::NO_WAY,
        error::EMPTY => no::REFUSED,
        error::TIME => no::TIME,
        error::FULL => no::TOO_MANY,
        _ => no::WRONG,
    }
}

/// A channel for a call or for packets, and our own place there.
fn open(numbers: &[u64]) -> Answer<(Handle, Place)> {
    let mut mine = None;
    let ours = crate::Lock::new(&mut mine);
    let all = ask(numbers, || {
        let [here, there] = channel().map_err(|_| no::MEMORY)?;
        ours.with(|o| **o = Some(here));
        Ok(Some(there))
    })?;
    let [port, at] = all[..] else { return Err(no::BROKEN) };
    Ok((mine.ok_or(no::BROKEN)?, (Ipv4Addr::from_bits(at as u32).octets(), port as u16)))
}

fn number(at: [u8; 4]) -> u64 {
    Ipv4Addr::from(at).to_bits().into()
}

/// Begins a call. Nobody has answered yet: see `Stream::answered`.
pub fn call(to: Place) -> Answer<Stream> {
    let (line, mine) = open(&[net::CALL, number(to.0), to.1.into()])?;
    Ok(Stream::outside(line, [mine, to]))
}

pub fn answered(line: &Handle) -> Option<Answer<()>> {
    match look(line) {
        Ok(m) => Some(match unpack::<1>(&m.bytes) {
            Some(([0], _)) => Ok(()),
            Some(([code], _)) => Err(error_of(code)),
            None => Err(no::BROKEN),
        }),
        Err(error::EMPTY) => None,
        Err(_) => Some(Err(no::BROKEN_OFF)),
    }
}

/// Sends and gets single packets.
pub struct Mail {
    line: Handle,
    pub mine: Place,
    /// The only partner: 1 << 48, the address and the port. 0: everybody.
    partner: AtomicU64,
}

impl Mail {
    pub fn new() -> Answer<Mail> {
        let (line, mine) = open(&[net::MAIL])?;
        Ok(Mail { line, mine, partner: AtomicU64::new(0) })
    }

    pub fn partner(&self) -> Option<Place> {
        let p = self.partner.load(Ordering::Relaxed);
        (p != 0).then(|| (((p >> 16) as u32).to_be_bytes(), p as u16))
    }

    pub fn connect(&self, (at, port): Place) {
        self.partner.store(1 << 48 | number(at) << 16 | u64::from(port), Ordering::Relaxed);
    }

    pub fn send(&self, bytes: &[u8], to: Option<Place>) -> Answer {
        let (at, port) = to.or(self.partner()).ok_or(no::NO_PARTNER)?;
        if at[0] == 127 {
            return Err(no::NO_WAY);
        }
        // One packet holds no more: 20 bytes before it are the addresses, and 8 the ports.
        if bytes.len() > 1500 - 28 {
            return Err(no::TOO_LONG);
        }
        let mut all = pack(&[number(at), port.into()]);
        all.extend(bytes);
        match send(&self.line, &all, vec![]) {
            // Too many wait already, so this one is lost. That is usual for packets.
            Ok(()) | Err(error::FULL) => Ok(bytes.len() as u64),
            Err(_) => Err(no::NO_WAY),
        }
    }

    /// The packet, and who sent it.
    pub fn receive(&self, until: u64) -> Answer<(Vec<u8>, Place)> {
        loop {
            match look(&self.line) {
                Ok(mut m) => {
                    let ([at, port], _) = unpack::<2>(&m.bytes).ok_or(no::BROKEN)?;
                    let from = ((at as u32).to_be_bytes(), port as u16);
                    if self.partner().is_none_or(|p| p == from) {
                        return Ok((m.bytes.split_off(16), from));
                    }
                }
                Err(error::EMPTY) => sleep_for(&self.line, news::MESSAGE, until)?,
                Err(_) => return Err(no::NO_WAY),
            }
        }
    }

    pub fn ready(&self, want: i16, sleep: &mut Vec<Wait>) -> i16 {
        let got = state(&self.line, news::MESSAGE);
        let all = want & OUT | if got != 0 { want & IN } else { 0 } | if got & news::CLOSED != 0 { GONE } else { 0 };
        if all == 0 {
            sleep.push(Wait { handle: self.line.0, want: news::MESSAGE, got: 0 });
        }
        all
    }
}

/// The files that say how this computer is connected.
pub fn file(path: &[u8]) -> Option<Answer<Vec<u8>>> {
    let way = || ask(&[net::STATE], || Ok(None));
    Some(match path {
        b"/etc/hosts" => Ok(b"127.0.0.1 localhost\n".to_vec()),
        b"/etc/resolv.conf" => way().map(|all| {
            let names: String = all.iter().skip(1).map(|n| format!("nameserver {}\n", Ipv4Addr::from_bits(*n as u32))).collect();
            format!("{names}options timeout:3\n").into_bytes()
        }),
        // Programs only want to know if there is a way to every address.
        b"/proc/net/route" => match way() {
            Ok(all) => {
                let line = if all.first() == Some(&1) { "net0\t00000000\t00000000\t0003\t0\t0\t0\t00000000\t0\t0\t0\n" } else { "" };
                Ok(format!("Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n{line}").into_bytes())
            }
            Err(_) => Err(no::NOT_FOUND),
        },
        _ => return None,
    })
}
