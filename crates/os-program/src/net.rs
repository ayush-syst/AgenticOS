//! Speaks with the internet over the driver of the network card. It gets an address from the network,
//! and gives each call a channel of its own. What it carries is mostly encrypted, and it has no keys.
use crate::card::{MOST, NEWS};
use crate::manager::{Service, find, serve};
use crate::{Answer, Handle, look, now, pack, random, say, send, unpack, wait};
use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use os_core::abi::{NEVER, SECOND, Wait, error, news};
use smoltcp::iface::{Config, Interface, PollResult, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, tcp, udp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{EthernetAddress, HardwareAddress, IpAddress, IpCidr};

/// -> 1 if there is a way to the internet, then who knows the names there
pub const STATE: u64 = 0;
/// (address, port), with a channel -> our own port and address. The first message on the channel is 0 if
/// the other side answers, or an error. After that, all messages are what the two sides say. An empty
/// one means that this side has said all. If the channel ends without it, the call was broken off.
pub const CALL: u64 = 1;
/// (0), with a channel -> our own port and address. Each message there is (address, port) and a packet.
pub const MAIL: u64 = 2;

/// There is no way to the internet.
pub const OFFLINE: i64 = -101;

/// So many calls at the same time, and the memory for all of them.
const CALLS: usize = 128;
const IN: usize = 64 << 10;
const OUT: usize = 32 << 10;
pub const MEMORY: usize = 48 << 20;
/// So long we try to reach somebody, and wait for the end of a call when our side is gone.
const PATIENCE: u64 = 75;
const ENDING: u64 = 60 * SECOND;
/// Our own ports begin here.
const ANY: u16 = 32768;
/// After so many rounds, others may ask us something.
const ROUNDS: usize = 8;

/// The way to the card.
struct Card {
    to: Option<Handle>,
    /// It did not take more. A packet has to wait.
    full: bool,
    news: Option<Vec<u8>>,
}

struct Packet(Vec<u8>);
struct Place<'a>(&'a Handle);

impl RxToken for Packet {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Place<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, size: usize, f: F) -> R {
        let mut all = vec![0; size];
        let done = f(&mut all);
        // If the driver has just ended, this one is lost.
        let _ = send(self.0, &all, vec![]);
        done
    }
}

/// What is true of it now.
fn state(h: &Handle, want: u32) -> u32 {
    let mut one = [Wait { handle: h.0, want, got: 0 }];
    let _ = wait(&mut one, 0);
    one[0].got
}

impl Card {
    fn has_room(&mut self) -> bool {
        self.full = self.to.as_ref().is_some_and(|to| state(to, news::ROOM) == 0);
        !self.full && self.to.is_some()
    }
}

impl Device for Card {
    type RxToken<'a> = Packet;
    type TxToken<'a> = Place<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Packet, Place<'_>)> {
        while self.has_room() {
            match look(self.to.as_ref()?) {
                Ok(m) if m.bytes.len() == NEWS => self.news = Some(m.bytes),
                Ok(m) => return Some((Packet(m.bytes), Place(self.to.as_ref()?))),
                Err(error::EMPTY) => break,
                Err(_) => self.to = None,
            }
        }
        None
    }

    fn transmit(&mut self, _: Instant) -> Option<Place<'_>> {
        if self.has_room() { self.to.as_ref().map(Place) } else { None }
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = MOST;
        c
    }
}

/// One call, or one place for single packets.
struct Call {
    socket: SocketHandle,
    /// Our port, which nobody else has.
    port: u16,
    mail: bool,
    /// To the program.
    to: Handle,
    /// What to wait for there. `None`: nothing more comes from there.
    want: Option<u32>,
    /// The other side did not answer yet.
    calling: bool,
    /// What the program said and we could not send yet, and how much of it is done.
    rest: Vec<u8>,
    at: usize,
    /// The program has said all, and we told it that the other side has.
    said: bool,
    told: bool,
    /// When we stop to wait for the other side.
    end: u64,
    /// Only a last packet has to go out.
    over: bool,
}

struct Net {
    manager: Handle,
    card: Card,
    /// The driver will not come back.
    given_up: bool,
    cable: bool,
    face: Interface,
    sockets: SocketSet<'static>,
    asks: SocketHandle,
    /// Our address, and who knows the names.
    way: Option<(Ipv4Addr, Vec<Ipv4Addr>)>,
    calls: Vec<Call>,
    next: u64,
}

fn time() -> Instant {
    Instant::from_micros((now() / 1000) as i64)
}

/// Somebody outside of this computer, and only one.
fn is_outside(a: Ipv4Addr) -> bool {
    !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || a.is_broadcast())
}

fn address(n: u64) -> Option<Ipv4Addr> {
    u32::try_from(n).ok().map(Ipv4Addr::from_bits).filter(|a| is_outside(*a))
}

pub fn run(control: &Handle, manager: Handle) -> Answer<()> {
    let mut seed = [0; 8];
    random(&mut seed)?;
    let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress([2, 0, 0, 0, 0, 1])));
    config.random_seed = u64::from_le_bytes(seed);
    let mut card = Card { to: None, full: false, news: None };
    let face = Interface::new(config, &mut card, time());
    let mut sockets = SocketSet::new(vec![]);
    let asks = sockets.add(dhcpv4::Socket::new());
    let mut n = Net { manager, card, given_up: false, cable: false, face, sockets, asks, way: None, calls: vec![], next: 0 };
    n.turn()?;
    serve(control, &mut n)
}

impl Net {
    /// The card, the cable and our address.
    fn look_around(&mut self) {
        if self.card.to.is_none() && !self.given_up {
            match find(&self.manager, "card0") {
                Ok(all) => self.card.to = all.into_iter().next(),
                Err(_) => {
                    self.given_up = true;
                    self.lose();
                }
            }
        }
        if let Some(n) = self.card.news.take() {
            if let Some(number) = n[1..].first_chunk::<6>() {
                self.face.set_hardware_addr(HardwareAddress::Ethernet(EthernetAddress(*number)));
            }
            let cable = n[0] == 1;
            if cable != self.cable {
                self.cable = cable;
                self.ask_again();
            }
        }
        match self.sockets.get_mut::<dhcpv4::Socket>(self.asks).poll() {
            Some(dhcpv4::Event::Configured(c)) => {
                let (at, router) = (c.address, c.router.filter(|r| is_outside(*r)));
                let names = c.dns_servers.iter().copied().filter(|a| is_outside(*a)).collect();
                let Some(router) = router.filter(|_| self.cable && is_outside(at.address())) else { return self.lose() };
                if self.way.as_ref().is_some_and(|w| w.0 != at.address()) {
                    self.lose();
                }
                self.face.update_ip_addrs(|all| {
                    all.clear();
                    let _ = all.push(IpCidr::Ipv4(at));
                });
                if self.face.routes_mut().add_default_ipv4_route(router).is_ok() && self.way.replace((at.address(), names)).is_none() {
                    say!("network: connected");
                }
            }
            Some(dhcpv4::Event::Deconfigured) => self.lose(),
            None => {}
        }
    }

    /// The address is not ours any more. All calls end.
    fn lose(&mut self) {
        self.face.update_ip_addrs(|all| all.clear());
        self.face.routes_mut().remove_default_ipv4_route();
        for c in self.calls.drain(..) {
            if c.calling {
                let _ = send(&c.to, &pack(&[OFFLINE as u64]), vec![]);
            }
            self.sockets.remove(c.socket);
        }
        if self.way.take().is_some() {
            say!("network: not connected");
        }
    }

    /// A port that nobody can guess.
    fn port(&self) -> Answer<u16> {
        loop {
            let mut n = [0; 2];
            random(&mut n)?;
            let port = u16::from_le_bytes(n) | ANY;
            if !self.calls.iter().any(|c| c.port == port) {
                return Ok(port);
            }
        }
    }

    /// We could be somewhere else now, so we ask for an address again.
    fn ask_again(&mut self) {
        self.lose();
        self.sockets.get_mut::<dhcpv4::Socket>(self.asks).reset();
    }

    fn ask(&mut self, bytes: &[u8], mut given: Vec<Handle>) -> Answer<Vec<u64>> {
        let ([what], rest) = unpack::<1>(bytes).ok_or(error::VALUE)?;
        if what == STATE {
            let names = self.way.iter().flat_map(|w| &w.1).map(|a| a.to_bits().into());
            return Ok([u64::from(self.way.is_some())].into_iter().chain(names).collect());
        }
        let to = given.pop().ok_or(error::VALUE)?;
        let mine = self.way.as_ref().ok_or(OFFLINE)?.0;
        if self.calls.len() >= CALLS {
            return Err(error::FULL);
        }
        let port = self.port()?;
        let socket = match what {
            CALL => {
                let ([at, there], _) = unpack::<2>(rest).ok_or(error::VALUE)?;
                let (at, there) = (address(at).ok_or(error::VALUE)?, u16::try_from(there).map_err(|_| error::VALUE)?);
                if at == mine {
                    return Err(error::EMPTY); // nobody listens for calls from outside
                }
                let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; IN]), tcp::SocketBuffer::new(vec![0; OUT]));
                s.set_timeout(Some(Duration::from_secs(PATIENCE)));
                s.set_nagle_enabled(false); // programs give us whole parts
                s.connect(self.face.context(), (IpAddress::Ipv4(at), there), port).map_err(|_| error::VALUE)?;
                self.sockets.add(s)
            }
            MAIL => {
                let room = || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 << 10]);
                let mut s = udp::Socket::new(room(), room());
                s.bind(port).map_err(|_| error::VALUE)?;
                self.sockets.add(s)
            }
            _ => return Err(error::VALUE),
        };
        let mail = what == MAIL;
        self.calls.push(Call { socket, port, mail, to, want: Some(0), calling: !mail, rest: vec![], at: 0, said: false, told: false, end: if mail { NEVER } else { now() + PATIENCE * SECOND }, over: false });
        Ok(vec![port.into(), mine.to_bits().into()])
    }
}

/// What to do with a call after a look at it.
#[derive(PartialEq)]
enum Next {
    /// Something went on, so look again.
    Again,
    Waits,
    /// The program learns it at once. We still send a last packet.
    Over,
}

impl Call {
    fn mail(&mut self, s: &mut udp::Socket) -> Next {
        loop {
            match look(&self.to) {
                Ok(m) => {
                    if let Some(([at, port], packet)) = unpack::<2>(&m.bytes)
                        && let (Some(at), Ok(port)) = (address(at), u16::try_from(port))
                    {
                        // If there is no room, it is lost. Whoever uses such packets expects this.
                        let _ = s.send_slice(packet, (IpAddress::Ipv4(at), port));
                    }
                }
                Err(error::EMPTY) => break,
                Err(_) => return Next::Over,
            }
        }
        while let Ok((packet, from)) = s.recv() {
            let IpAddress::Ipv4(at) = from.endpoint.addr;
            let mut all = pack(&[at.to_bits().into(), from.endpoint.port.into()]);
            all.extend(packet);
            let _ = send(&self.to, &all, vec![]);
        }
        self.want = Some(news::MESSAGE);
        Next::Waits
    }

    fn call(&mut self, s: &mut tcp::Socket) -> Next {
        let mut next = Next::Waits;
        let gone = state(&self.to, 0) & news::CLOSED != 0;
        if self.calling {
            let answer = match s.state() {
                tcp::State::SynSent | tcp::State::SynReceived if gone => {
                    s.abort();
                    return Next::Over;
                }
                tcp::State::SynSent | tcp::State::SynReceived => return Next::Waits,
                tcp::State::Closed => if now() + SECOND > self.end { error::TIME } else { error::EMPTY },
                _ => 0,
            };
            let _ = send(&self.to, &pack(&[answer as u64]), vec![]);
            if answer != 0 {
                return Next::Over;
            }
            (self.calling, self.end) = (false, NEVER);
        }
        // From the program to the other side.
        loop {
            if self.at < self.rest.len() {
                if !s.may_send() {
                    self.rest.clear(); // nobody hears it any more
                } else if let Ok(n @ 1..) = s.send_slice(&self.rest[self.at..]) {
                    self.at += n;
                    next = Next::Again;
                }
                if self.at < self.rest.len() {
                    break;
                }
            }
            if self.said {
                break;
            }
            match look(&self.to) {
                Ok(m) if !m.bytes.is_empty() => (self.rest, self.at) = (m.bytes, 0),
                Err(error::EMPTY) => break,
                _ => {
                    self.said = true;
                    s.close();
                    next = Next::Again;
                }
            }
        }
        let done = matches!(s.state(), tcp::State::Closed | tcp::State::TimeWait);
        if gone {
            self.want = None;
            self.end = self.end.min(now() + ENDING);
            // Nobody wants to hear more, or it takes too long.
            if s.can_recv() || now() >= self.end {
                s.abort();
                return Next::Over;
            }
            return if done { Next::Over } else { next };
        }
        // From the other side to the program.
        let mut want = 0;
        while !self.told {
            let part = s.peek(32 << 10).map(<[u8]>::to_vec);
            if part.as_ref().is_ok_and(Vec::is_empty) {
                break;
            }
            match part {
                // Broken off. The channel ends without an empty message.
                Err(tcp::RecvError::InvalidState) => return Next::Over,
                part => {
                    let part = part.unwrap_or_default();
                    match send(&self.to, &part, vec![]) {
                        Ok(()) => {
                            let _ = s.recv(|_| (part.len(), ()));
                            self.told = part.is_empty();
                            next = Next::Again;
                        }
                        Err(error::FULL) => {
                            want = news::ROOM;
                            break;
                        }
                        Err(error::CLOSED) => break, // the next look sees it
                        Err(_) => {
                            s.abort();
                            return Next::Over;
                        }
                    }
                }
            }
        }
        if self.told && done {
            return Next::Over;
        }
        if !self.said && self.at >= self.rest.len() {
            want |= news::MESSAGE;
        }
        self.want = Some(want);
        next
    }
}

impl Service for Net {
    fn comes(&mut self, _: &Handle, may: &str) {
        if may == "woke" {
            self.ask_again();
        }
    }

    fn also(&self) -> Vec<Wait> {
        let card = self.card.to.iter().map(|h| (h, news::MESSAGE | if self.card.full { news::ROOM } else { 0 }));
        let calls = self.calls.iter().filter(|c| !c.over).filter_map(|c| Some((&c.to, c.want?)));
        card.chain(calls).map(|(h, want)| Wait { handle: h.0, want, got: 0 }).collect()
    }

    fn until(&self) -> u64 {
        self.next
    }

    fn message(&mut self, _: &Handle, bytes: &[u8], given: Vec<Handle>) -> Option<Vec<u8>> {
        Some(match self.ask(bytes, given) {
            Ok(all) => pack(&[&[0], &all[..]].concat()),
            Err(e) => pack(&[e as u64]),
        })
    }

    fn turn(&mut self) -> Answer<()> {
        for _ in 0..ROUNDS {
            let mut again = self.face.poll(time(), &mut self.card, &mut self.sockets) != PollResult::None;
            again |= self.card.news.is_some() || self.card.to.is_none() && !self.given_up;
            self.look_around();
            let sockets = &mut self.sockets;
            self.calls.retain_mut(|c| {
                if c.over {
                    sockets.remove(c.socket);
                    return false;
                }
                let next = if c.mail { c.mail(sockets.get_mut(c.socket)) } else { c.call(sockets.get_mut(c.socket)) };
                again |= next != Next::Waits;
                c.over = next == Next::Over;
                true
            });
            if !again {
                // If the card is full, it says when it has room.
                let packets = self.face.poll_at(time(), &self.sockets).filter(|_| !self.card.full).map_or(NEVER, |t| t.total_micros() as u64 * 1000);
                let ends = self.calls.iter().map(|c| c.end).min().unwrap_or(NEVER);
                self.next = packets.min(ends).max(now() + SECOND / 1000);
                return Ok(());
            }
        }
        self.next = 0;
        Ok(())
    }
}
