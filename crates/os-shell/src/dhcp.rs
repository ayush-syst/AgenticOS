//! Asks the network for an address, as every computer does (DHCP, RFC 2131). What comes back is
//! from strangers. So this runs as a user with no rights, and the first process checks the result.
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::str::FromStr;
use std::time::{Duration, Instant};

/// What the network gives: an address for some time, and who knows the way and the names.
#[derive(Debug, Clone, PartialEq)]
pub struct Lease {
    pub address: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub router: Ipv4Addr,
    pub seconds: u32,
    pub names: Vec<Ipv4Addr>,
}

impl Lease {
    /// Only an address that makes sense. A stranger must not send our own traffic astray.
    fn good(mut self) -> Option<Lease> {
        let usable = |a: &Ipv4Addr| !(a.is_unspecified() || a.is_loopback() || a.is_multicast() || a.is_broadcast() || a.octets()[0] == 0);
        let mask = self.mask.to_bits();
        let near = |a: Ipv4Addr| a.to_bits() & mask == self.address.to_bits() & mask;
        self.names.retain(usable);
        self.names.truncate(3);
        self.seconds = self.seconds.clamp(60, 7 * 24 * 3600);
        let ok = usable(&self.address)
            && usable(&self.router)
            && mask.leading_ones() + mask.trailing_zeros() == 32
            && (8..=30).contains(&mask.leading_ones())
            && near(self.router)
            && self.router != self.address
            && !self.names.is_empty();
        ok.then_some(self)
    }
}

impl fmt::Display for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {} {}", self.address, self.mask, self.router, self.seconds)?;
        self.names.iter().try_for_each(|n| write!(f, " {n}"))
    }
}

impl FromStr for Lease {
    type Err = ();

    fn from_str(line: &str) -> Result<Lease, ()> {
        let parts: Vec<_> = line.split_whitespace().collect();
        let [address, mask, router, seconds, names @ ..] = &parts[..] else { return Err(()) };
        let ip = |t: &str| t.parse::<Ipv4Addr>().map_err(|_| ());
        let names = names.iter().map(|n| ip(n)).collect::<Result<_, _>>()?;
        let lease = Lease { address: ip(address)?, mask: ip(mask)?, router: ip(router)?, seconds: seconds.parse().map_err(|_| ())?, names };
        lease.good().ok_or(())
    }
}

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const COOKIE: [u8; 4] = [0x63, 0x82, 0x53, 0x63];

/// The address of the network card.
pub type Card = [u8; 6];

/// "52:54:00:12:34:56"
pub fn card(text: &str) -> Option<Card> {
    let parts: Vec<_> = text.trim().split(':').map(|p| u8::from_str_radix(p, 16)).collect::<Result<_, _>>().ok()?;
    parts.try_into().ok()
}

struct Reply {
    kind: u8,
    server: [u8; 4],
    lease: Lease,
}

/// It says nothing about this computer except the address of its network card.
fn message(kind: u8, id: [u8; 4], card: Card, wish: Option<([u8; 4], [u8; 4])>) -> Vec<u8> {
    let mut m = vec![1, 1, 6, 0]; // a question, over a cable, with 6 bytes of card address
    m.extend(id);
    m.extend([0, 0, 0x80, 0]); // please answer to everybody, because we have no address yet
    m.extend([0; 16]);
    m.extend(card);
    m.extend([0; 10 + 64 + 128]);
    m.extend(COOKIE);
    m.extend([53, 1, kind, 55, 4, 1, 3, 6, 51]); // we want: mask, router, names, time
    if let Some((address, server)) = wish {
        m.extend([50, 4]);
        m.extend(address);
        m.extend([54, 4]);
        m.extend(server);
    }
    m.push(255);
    m.resize(300, 0);
    m
}

fn read(m: &[u8], id: [u8; 4], card: Card) -> Option<Reply> {
    let four = |b: &[u8]| b.first_chunk::<4>().copied();
    if m.first() != Some(&2) || m.get(4..8)? != id || m.get(28..34)? != card || m.get(236..240)? != COOKIE {
        return None;
    }
    let (mut kind, mut server) = (0, [0; 4]);
    let none = Ipv4Addr::UNSPECIFIED;
    let mut lease = Lease { address: four(m.get(16..20)?)?.into(), mask: none, router: none, seconds: 0, names: vec![] };
    let mut rest = &m[240..];
    while let [code, after @ ..] = rest {
        match code {
            0 => {
                rest = after;
                continue;
            }
            255 => break,
            _ => {}
        }
        let (length, after) = after.split_first()?;
        let (value, after) = after.split_at_checked(*length as usize)?;
        match code {
            1 => lease.mask = four(value)?.into(),
            3 => lease.router = four(value)?.into(),
            6 => lease.names = value.as_chunks::<4>().0.iter().map(|a| Ipv4Addr::from(*a)).collect(),
            51 => lease.seconds = u32::from_be_bytes(four(value)?),
            53 => kind = *value.first()?,
            54 => server = four(value)?,
            _ => {}
        }
        rest = after;
    }
    Some(Reply { kind, server, lease: lease.good()? })
}

/// Asks everybody at `to`, and waits longer each time.
pub fn ask(socket: &UdpSocket, to: SocketAddrV4, card: Card, id: [u8; 4], waits: &[u64]) -> io::Result<Lease> {
    for wait in waits {
        let end = Instant::now() + Duration::from_millis(*wait);
        let answer = |wanted: u8| -> io::Result<Reply> {
            let mut buffer = [0; 1500];
            loop {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                socket.set_read_timeout(Some(left))?;
                let n = socket.recv(&mut buffer)?;
                if let Some(r) = read(&buffer[..n], id, card).filter(|r| r.kind == wanted) {
                    return Ok(r);
                }
            }
        };
        socket.send_to(&message(DISCOVER, id, card, None), to)?;
        let Ok(offer) = answer(OFFER) else { continue };
        socket.send_to(&message(REQUEST, id, card, Some((offer.lease.address.octets(), offer.server))), to)?;
        if let Ok(done) = answer(ACK) {
            return Ok(done.lease);
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: Card = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
    const ID: [u8; 4] = [9, 8, 7, 6];

    /// What a router answers to `question`.
    fn answer(kind: u8, question: &[u8]) -> Vec<u8> {
        let mut m = question[..240].to_vec();
        m[0] = 2;
        m[16..20].copy_from_slice(&[10, 0, 2, 15]);
        m.extend([53, 1, kind, 54, 4, 10, 0, 2, 2, 1, 4, 255, 255, 255, 0, 0, 3, 4, 10, 0, 2, 2]);
        m.extend([51, 4, 0, 1, 0x51, 0x80, 6, 8, 10, 0, 2, 3, 127, 0, 0, 1, 255]);
        m
    }

    #[test]
    fn it_gets_an_address_between_wrong_and_broken_answers() {
        let router = UdpSocket::bind("127.0.0.1:0").unwrap();
        let std::net::SocketAddr::V4(to) = router.local_addr().unwrap() else { panic!() };
        let answers = std::thread::spawn(move || {
            let mut b = [0; 600];
            for kind in [OFFER, ACK] {
                let (n, from) = router.recv_from(&mut b).unwrap();
                assert_eq!(b[242], if kind == OFFER { DISCOVER } else { REQUEST });
                let good = answer(kind, &b[..n]);
                let (mut other_id, mut other_card) = (good.clone(), good.clone());
                other_id[4] ^= 1;
                other_card[28] ^= 1;
                for bad in [&b"hello"[..], &good[..239], &good[..250], &other_id, &other_card, &good] {
                    router.send_to(bad, from).unwrap();
                }
            }
        });
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let lease = ask(&socket, to, CARD, ID, &[5000]).unwrap();
        answers.join().unwrap();
        // The name server 127.0.0.1 makes no sense and is left out.
        assert_eq!(lease.to_string(), "10.0.2.15 255.255.255.0 10.0.2.2 86400 10.0.2.3");
        assert_eq!(lease.to_string().parse(), Ok(lease));
        assert!(ask(&socket, to, CARD, ID, &[50, 50]).is_err(), "nobody answers now");
    }

    #[test]
    fn broken_answers_never_crash_it() {
        let good = answer(ACK, &message(REQUEST, ID, CARD, None));
        assert!(read(&good, ID, CARD).is_some());
        for at in 0..good.len() {
            let _ = read(&good[..at], ID, CARD);
            for value in [0, 1, 6, 127, 255] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = read(&bad, ID, CARD);
            }
        }
    }

    #[test]
    fn only_an_address_that_makes_sense_is_used() {
        for good in ["10.0.2.15 255.255.255.0 10.0.2.2 86400 10.0.2.3", "192.168.1.7 255.255.0.0 192.168.0.1 1 1.1.1.1 8.8.8.8"] {
            assert!(good.parse::<Lease>().is_ok(), "{good}");
        }
        for bad in [
            "",
            "10.0.2.15 255.255.255.0 10.0.2.2 86400",                  // no names
            "127.0.0.2 255.0.0.0 127.0.0.1 86400 10.0.2.3",            // this computer itself
            "10.0.2.15 255.255.255.0 10.0.3.2 86400 10.0.2.3",         // the router is somewhere else
            "10.0.2.15 255.255.255.0 10.0.2.15 86400 10.0.2.3",        // the router is us
            "10.0.2.15 255.0.255.0 10.0.2.2 86400 10.0.2.3",           // a mask with a hole
            "10.0.2.15 0.0.0.0 10.0.2.2 86400 10.0.2.3",               // the whole world is near
            "224.0.0.1 255.255.255.0 224.0.0.2 86400 10.0.2.3",        // many computers
            "10.0.2.15 255.255.255.0 10.0.2.2 86400 10.0.2.3\nmore x", // more than one line
        ] {
            assert!(bad.parse::<Lease>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_address_of_the_card_is_read() {
        assert_eq!(card("52:54:00:12:34:56\n"), Some(CARD));
        assert_eq!(card("52:54:00:12:34"), None);
        assert_eq!(card("hello"), None);
    }
}
