//! Who starts the drivers, starts them again, and brings programs and drivers together. And what all
//! drivers have in common.
use crate::machine::{Device, Machine, Pci};
use crate::picture::Form;
use crate::{Answer, Handle, Lock, Message, battery, card, channel, disk, end, files, input, log_copy, look, net, now, pack, picture, receive, say, send, sound, start, talk, unpack, update, virtio, wait};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{Ended, NEVER, Wait, error, news, right, why};

/// What a driver does for others. Each has its own channel.
pub trait Service {
    /// Set when the device interrupts.
    fn event(&self) -> Option<&Handle> {
        None
    }
    fn happened(&mut self, _clients: &[Handle]) {}
    /// Gives the answer, if there is one.
    fn message(&mut self, _who: &Handle, _bytes: &[u8], _given: Vec<Handle>) -> Option<Vec<u8>> {
        None
    }
    fn gone(&mut self, _who: &Handle) {}
    /// A new client, and what it may do here.
    fn comes(&mut self, _who: &Handle, _may: &str) {}
    /// What it also waits for, and what it does each time after something happened.
    fn also(&self) -> Vec<Wait> {
        vec![]
    }
    fn turn(&mut self) -> Answer<()> {
        Ok(())
    }
    /// When `late` is called, if nothing else happens before.
    fn until(&self) -> u64 {
        NEVER
    }
    fn late(&mut self) {}
}

/// The error for a driver that ended too often. `EMPTY`: there never was one.
pub const GIVEN_UP: i64 = -100;
/// So many programs can use one driver.
const MOST_CLIENTS: usize = 60;

/// Serves until the manager is gone. New clients come over `control`, each with the number of its
/// program. A program has only one place, so it can't take the places of all others.
pub fn serve(control: &Handle, s: &mut impl Service) -> Answer<()> {
    let mut clients: Vec<Handle> = vec![];
    let mut programs: Vec<u64> = vec![];
    loop {
        let mut all: Vec<Wait> = [control].into_iter().chain(&clients).map(|h| Wait { handle: h.0, want: news::MESSAGE, got: 0 }).collect();
        all.extend(s.also());
        all.extend(s.event().map(|h| Wait { handle: h.0, want: news::SET, got: 0 }));
        let done = wait(&mut all, s.until());
        if now() >= s.until() {
            s.late();
        }
        match done {
            Err(error::TIME) => {
                s.turn()?;
                continue;
            }
            done => done?,
        };
        if s.event().is_some() && all.last().is_some_and(|w| w.got & news::SET != 0) {
            s.happened(&clients);
        }
        for w in all[1..=clients.len()].iter().filter(|w| w.got & (news::MESSAGE | news::CLOSED) != 0) {
            let Some(at) = clients.iter().position(|c| c.0 == w.handle) else { continue };
            let there = match look(&clients[at]) {
                Ok(m) => match s.message(&clients[at], &m.bytes, m.handles) {
                    // Whoever does not take the answers is gone for us.
                    Some(answer) => send(&clients[at], &answer, vec![]).is_ok(),
                    None => true,
                },
                Err(e) => e == error::EMPTY,
            };
            if !there {
                s.gone(&clients[at]);
                clients.remove(at);
                programs.remove(at);
            }
        }
        if all[0].got != 0 {
            let mut new = look(control)?;
            let (Some((program, may)), Some(client)) = (unpack::<1>(&new.bytes), new.handles.pop()) else { continue };
            if let Some(at) = programs.iter().position(|p| *p == program[0]) {
                s.gone(&clients[at]);
                clients.remove(at);
                programs.remove(at);
            }
            if clients.len() < MOST_CLIENTS {
                s.comes(&client, core::str::from_utf8(may).unwrap_or_default());
                clients.push(client);
                programs.push(program[0]);
            }
        }
        s.turn()?;
    }
}

/// What a driver has to know: the first message has its name, these numbers, and its things.
pub fn drive(name: &str, control: &Handle, m: Message) -> ! {
    let numbers = m.bytes.get(8..).unwrap_or_default();
    let mut given = m.handles.into_iter();
    let mut next = || given.next().unwrap_or_else(|| end(2));
    let done = match name {
        "disk" => unpack(numbers).map(|(n, _)| disk::run(control, [next(), next(), next()], n)),
        "mouse" => unpack(numbers).map(|(n, _)| input::mouse(control, [next(), next(), next()], n)),
        "keys" => Some(input::keys(control, next(), next())),
        "card" => unpack(numbers).map(|(n, _)| card::run(control, [next(), next(), next()], n)),
        "net" => Some(net::run(control, next())),
        "update" => unpack(numbers).map(|(n, _)| update::run(control, n, next())),
        "sound" => unpack(numbers).map(|(n, _)| sound::run(control, [next(), next(), next()], n)),
        "power" => Some(input::power(control, next())),
        "battery" => Some(battery::run(control, &next(), next())),
        "talk" => Some(talk::run(control)),
        "files" => unpack(numbers).map(|(n, more)| files::run(control, n, more, next())),
        "screen" => unpack(numbers).map(|(n, _)| picture::run(control, &next(), n)),
        _ => None,
    };
    say!("it ends: {done:?}");
    end(1)
}

/// The name in the first eight bytes of a message.
pub fn name(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes.split(|b| *b == 0).next().unwrap_or_default()).unwrap_or_default()
}

fn with_name(name: &str, more: &[u64]) -> Vec<u8> {
    let mut all = vec![0; 8];
    all[..name.len()].copy_from_slice(name.as_bytes());
    all.extend(pack(more));
    all
}

/// So much memory it takes to try a password (`disk-keys`).
const PASSWORD: usize = 66 << 20;
/// It gets this much memory at most, beside what the files need.
const LIMIT: usize = 16 << 20;
/// It ran so long: then it was no mistake at the start.
const LONG: u64 = 10_000_000_000;
const MOST_STARTS: u32 = 6;

struct Driver {
    name: &'static str,
    /// With a number, because there can be more than one of a kind.
    whole: String,
    things: Vec<Handle>,
    numbers: Vec<u64>,
    /// What the last one said over the channel for new clients. The next one gets it.
    remembers: Vec<u8>,
    device: Option<Device>,
    limit: usize,
    /// The program, and the channel for new clients.
    runs: Option<(Handle, Handle)>,
    /// When it started, and how often it ended soon after that.
    since: u64,
    ends: u32,
    /// When it starts again.
    next: u64,
}

pub struct Manager<'a> {
    pci: Option<Pci>,
    /// This program's own file. All drivers are in it, too.
    me: &'a [u8],
    drivers: Vec<Driver>,
    /// Programs that may ask for a driver by its name, and for which ones.
    clients: Vec<(Handle, Vec<String>)>,
    /// The same for drivers that need other drivers.
    helpers: Vec<(Handle, Vec<String>)>,
    /// For tests: a client also gets the driver's program.
    pub open: bool,
}

impl<'a> Manager<'a> {
    /// Looks for all devices, and starts their drivers.
    /// `files`: so much memory there is for files, and the time of the start in billionths since 1970.
    pub fn new(machine: Handle, files: Option<[u64; 2]>, screen: Option<(Handle, Form)>, me: &'a [u8]) -> Manager<'a> {
        let machine = Machine(machine);
        let mut m = Manager { pci: Pci::new(&machine).ok(), me, drivers: vec![], clients: vec![], helpers: vec![], open: false };
        if let Some(files) = files {
            m.add("files", vec![], files.to_vec(), None);
            m.drivers[0].limit += files[0] as usize * 5 / 4 + PASSWORD;
        }
        // It writes what the battery says into a file.
        if let (Some(_), Ok(lists)) = (files, machine.lists()) {
            m.add("battery", vec![lists], vec![], None);
        }
        if let Some((memory, form)) = screen {
            m.add("screen", vec![memory], form.to_vec(), None);
        }
        if let (Ok(ports), Ok(event)) = (machine.ports(0x60, 5), machine.line(1)) {
            m.add("keys", vec![ports.0, event], vec![], None);
        }
        if let Ok(event) = machine.button() {
            m.add("power", vec![event], vec![], None);
        }
        m.add("talk", vec![], vec![], None);
        let found: Vec<_> = m
            .pci
            .iter()
            .flat_map(|p| p.all().into_iter().map(move |d| (p, d)))
            .filter_map(|(p, d)| {
                let (name, shared) = match p.virtio(d)? {
                    1 => ("card", card::SHARED),
                    2 => ("disk", virtio::SHARED),
                    18 => ("mouse", virtio::SHARED),
                    25 => ("sound", sound::SHARED),
                    _ => return None,
                };
                Some((d, name, p.open(&machine, d, shared)))
            })
            .collect();
        for (d, name, parts) in found {
            match parts {
                Some((things, numbers)) => m.add(name, things, numbers.to_vec(), Some(d)),
                None => say!("a {name} that I can't use"),
            }
        }
        if m.drivers.iter().any(|d| d.name == "card") {
            m.add("net", vec![], vec![], None);
            m.drivers.last_mut().expect("it was just added").limit += net::MEMORY;
        }
        m
    }

    fn add(&mut self, name: &'static str, things: Vec<Handle>, numbers: Vec<u64>, device: Option<Device>) {
        let n = self.drivers.iter().filter(|d| d.name == name).count();
        self.drivers.push(Driver { name, whole: crate::format!("{name}{n}"), things, numbers, remembers: vec![], device, limit: LIMIT, runs: None, since: 0, ends: 0, next: 0 });
    }

    /// Also starts the program for a newer system. `options`: what our loader said to the kernel.
    pub fn may_change(&mut self, options: &str) {
        let word = |start| options.split_whitespace().find_map(|w| w.strip_prefix(start));
        if let Some(place) = word("mascot.place=").and_then(|n: &str| n.parse().ok()) {
            self.add("update", vec![], vec![place, word("mascot.recovery").is_some().into()], None);
        }
    }

    /// `client` may ask for these drivers from now on. Behind the name there can be a blank and what it
    /// may do there, such as "files0 /home=w /data=r".
    pub fn serve(&mut self, client: Handle, may: &[&str]) {
        self.clients.push((client, may.iter().map(|m| String::from(*m)).collect()));
    }

    fn start(&mut self, n: usize) -> Answer<()> {
        let d = &mut self.drivers[n];
        d.since = now();
        d.next = NEVER;
        if let (Some(pci), Some(device)) = (&self.pci, d.device) {
            pci.may_work(device, true);
        }
        let mut things = vec![log_copy()?];
        for t in &d.things {
            things.push(copy(t)?);
        }
        let needs: Vec<String> = match d.name {
            "files" | "update" => (0..8).map(|n| crate::format!("disk{n}")).collect(),
            "net" => vec!["card0".into()],
            "battery" => vec!["files0 /sys=w".into()],
            _ => vec![],
        };
        if !needs.is_empty() {
            let [here, there] = channel()?;
            self.helpers.push((here, needs));
            things.push(there);
        }
        let [here, there] = channel()?;
        let mut first = with_name(d.name, &d.numbers);
        first.extend(&d.remembers);
        send(&here, &first, things)?;
        d.runs = Some((start(&d.whole, self.me, d.limit, there)?, here));
        Ok(())
    }

    /// It has ended, or it could not even start.
    fn ended(&mut self, n: usize) {
        let d = &mut self.drivers[n];
        while let Some(m) = d.runs.as_ref().and_then(|(_, control)| look(control).ok()) {
            d.remembers = m.bytes;
        }
        d.runs = None;
        // The device must not write into memory that perhaps belongs to somebody else soon.
        if let (Some(pci), Some(device)) = (&self.pci, d.device) {
            pci.may_work(device, false);
        }
        d.ends = if now() - d.since > LONG { 1 } else { d.ends + 1 };
        if d.ends >= MOST_STARTS {
            say!("{} ended {} times, so I leave it", d.whole, d.ends);
        } else {
            say!("{} ended, so I start it again", d.whole);
            // Each time it waits longer.
            d.next = now() + (5_000_000 << d.ends);
        }
    }

    /// Goes on until all clients are gone.
    pub fn run(&mut self) {
        while !self.clients.is_empty() {
            self.turn(None);
        }
    }

    /// Goes on until this program has ended.
    pub fn run_for(&mut self, program: &Handle) -> Ended {
        loop {
            self.turn(Some(program));
            let mut how = Ended::default();
            if ask!(ENDED, program.0, &raw mut how).is_ok() && how.why != why::NOT {
                return how;
            }
        }
    }

    /// Does what there is to do, or waits until something happens.
    fn turn(&mut self, also: Option<&Handle>) {
        {
            for n in 0..self.drivers.len() {
                if self.drivers[n].next <= now() && self.start(n).is_err() {
                    self.ended(n);
                }
            }
            let runs = self.drivers.iter().filter_map(|d| Some(Wait { handle: d.runs.as_ref()?.0.0, want: news::ENDED, got: 0 }));
            let mut all: Vec<_> = runs.chain(self.clients.iter().chain(&self.helpers).map(|c| Wait { handle: c.0.0, want: news::MESSAGE, got: 0 })).collect();
            all.extend(also.map(|h| Wait { handle: h.0, want: news::ENDED, got: 0 }));
            let next = self.drivers.iter().map(|d| d.next).min().unwrap_or(NEVER);
            if wait(&mut all, next).is_err() {
                return; // a driver has to start again
            }
            for w in all.iter().filter(|w| w.got != 0) {
                if let Some(n) = self.drivers.iter().position(|d| d.runs.as_ref().is_some_and(|r| r.0.0 == w.handle)) {
                    let mut how = Ended::default();
                    let _ = ask!(ENDED, w.handle, &raw mut how);
                    self.ended(n);
                } else if let Some((client, may)) = self.clients.iter().chain(&self.helpers).find(|c| c.0.0 == w.handle) {
                    let mut new = None;
                    let answered = look(client).and_then(|mut m| {
                        // One who may bring others has a new one, and says what it may use.
                        if let (true, Some(one)) = (may.iter().any(|m| m == "others"), m.handles.pop()) {
                            new = Some((one, String::from_utf8_lossy(&m.bytes).lines().map(String::from).collect()));
                            return send(client, &pack(&[0]), vec![]);
                        }
                        let whole = name(&m.bytes);
                        let things = match may.iter().find(|m| m.split(' ').next() == Some(whole)) {
                            Some(m) => self.connect(whole, m[whole.len()..].trim_start(), client),
                            None => Err(error::RIGHT),
                        };
                        send(client, &pack(&[things.as_ref().map_or_else(|e| *e as u64, |_| 0)]), things.unwrap_or_default())
                    });
                    if answered.is_err() {
                        self.clients.retain(|c| c.0.0 != w.handle);
                        self.helpers.retain(|c| c.0.0 != w.handle);
                    }
                    self.clients.extend(new);
                }
            }
        }
    }

    /// A new channel from this client to this driver. Errors `EMPTY` and `GIVEN_UP`: there will be none.
    fn connect(&self, whole: &str, may: &str, client: &Handle) -> Answer<Vec<Handle>> {
        let d = self.drivers.iter().find(|d| d.whole == whole).ok_or(error::EMPTY)?;
        let Some((program, control)) = &d.runs else { return Err(if d.next == NEVER { GIVEN_UP } else { error::CLOSED }) };
        let [here, there] = channel()?;
        let mut who = pack(&[client.0.into()]);
        who.extend(may.as_bytes());
        send(control, &who, vec![there])?;
        let mut all = vec![here];
        if self.open {
            all.push(copy(program)?);
        }
        Ok(all)
    }
}

fn copy(h: &Handle) -> Answer<Handle> {
    // Some things don't have all rights.
    [right::ALL, right::ALL & !right::RUN, right::READ | right::COPY | right::GIVE].into_iter().find_map(|r| h.copy(r).ok()).ok_or(error::RIGHT)
}

/// Sizes and form of the screen from the first message, if there is one.
pub fn form(bytes: &[u8]) -> Option<Form> {
    let all: Vec<u64> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b).into()).collect();
    all.get(1..5)?.try_into().ok().filter(|f: &Form| f[0] > 0)
}

/// What our loader said to the kernel, from the same message.
pub fn options(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes.get(20..).unwrap_or_default()).unwrap_or_default()
}

/// Asks the manager for a driver, and waits while it starts again.
pub fn find(manager: &Handle, whole: &str) -> Answer<Vec<Handle>> {
    // Only one thread asks at a time. Else each could get the answer for another one.
    static ONE: Lock<()> = Lock::new(());
    loop {
        let m = ONE.with(|()| send(manager, whole.as_bytes(), vec![]).and_then(|()| receive(manager)))?;
        match unpack::<1>(&m.bytes).ok_or(error::VALUE)?.0[0] as i64 {
            0 => return Ok(m.handles),
            // It starts again, or so many ask at the same time that its channel is full.
            error::CLOSED | error::FULL => crate::sleep(5_000_000),
            e => return Err(e),
        }
    }
}
