//! Pipes, sockets, and the lines to the keyboard and the mouse. Each is a channel
//! of our kernel.
use super::online::{self, Mail, Place};
use super::{Answer, linux, no};
use crate::manager::{GIVEN_UP, find};
use crate::{Handle, Lock, channel, look, now, pack, receive, send, talk, unpack, wait};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use os_core::abi::{NEVER, Wait, error, news};

/// So many bytes in one message.
const PART: usize = 32 << 10;

/// What `poll` wants to know, and says.
pub const IN: i16 = 1;
pub const OUT: i16 = 4;
pub const WRONG: i16 = 8;
pub const GONE: i16 = 16;

#[derive(Default)]
struct Rest {
    bytes: Vec<u8>,
    /// So much of it was read.
    at: usize,
    /// Nothing more will come.
    ended: bool,
}

/// One side of a pipe or a call.
pub struct Stream {
    to: Handle,
    reads: bool,
    writes: bool,
    /// The keyboard, the mouse or the power button, by its number in `DEVICES`.
    pub device: Option<usize>,
    /// The addresses and ports of both sides.
    pub places: [Place; 2],
    /// Only for calls to the outside: what became of it. 0: nobody has answered yet.
    begin: Option<AtomicI64>,
    rest: Lock<Rest>,
    /// We said that nothing more comes from us.
    silent: AtomicBool,
    /// There was no room to say it. It is said as soon as there is, while the program reads or waits.
    owed: AtomicBool,
}

pub fn sleep_for(h: &Handle, want: u32, until: u64) -> Answer<()> {
    match wait(&mut [Wait { handle: h.0, want, got: 0 }], until) {
        Ok(_) => Ok(()),
        Err(error::TIME) => Err(no::AGAIN),
        Err(_) => Err(no::BROKEN),
    }
}

/// What is true of it now.
pub fn state(h: &Handle, want: u32) -> u32 {
    let mut one = [Wait { handle: h.0, want, got: 0 }];
    let _ = wait(&mut one, 0);
    one[0].got
}

/// What our drivers say, as Linux says it: the time (nobody here needs it), kind, code and value.
fn as_events(bytes: &[u8]) -> Vec<u8> {
    let (mut all, mut rest) = (vec![], bytes);
    while let Some(([kind, code, value], more)) = unpack::<3>(rest) {
        all.extend([0; 16]);
        all.extend((kind as u16).to_le_bytes());
        all.extend((code as u16).to_le_bytes());
        all.extend((value as u32).to_le_bytes());
        rest = more;
    }
    all
}

impl Stream {
    pub fn new(to: Handle, reads: bool, writes: bool) -> Stream {
        Stream { to, reads, writes, device: None, places: Default::default(), begin: None, rest: Lock::default(), silent: AtomicBool::new(false), owed: AtomicBool::new(false) }
    }

    /// The line to one of `DEVICES`.
    pub fn device(to: Handle, n: usize) -> Stream {
        Stream { device: Some(n), ..Stream::new(to, true, false) }
    }

    /// A call to somebody outside. It has only begun.
    pub fn outside(to: Handle, places: [Place; 2]) -> Stream {
        Stream { places, begin: Some(AtomicI64::new(0)), ..Stream::new(to, true, true) }
    }

    /// What became of a call to the outside. `None`: we don't know yet.
    pub fn answered(&self) -> Option<Answer<()>> {
        const GOOD: i64 = -1;
        let Some(begin) = &self.begin else { return Some(Ok(())) };
        // One thread at a time takes the answer.
        self.rest.with(|_| {
            if begin.load(Ordering::Acquire) == 0 {
                let code = online::answered(&self.to)?.map_or_else(|e| e, |()| GOOD);
                begin.store(code, Ordering::Release);
            }
            match begin.load(Ordering::Acquire) {
                GOOD => Some(Ok(())),
                e => Some(Err(e)),
            }
        })
    }

    pub fn wait_for_answer(&self, until: u64) -> Answer<()> {
        loop {
            match self.answered() {
                Some(answer) => return answer,
                None => sleep_for(&self.to, news::MESSAGE, until)?,
            }
        }
    }

    /// `peek`: what is read stays there.
    pub fn read(&self, to: &mut [u8], peek: bool, until: u64) -> Answer {
        if !self.reads {
            return Err(no::BAD_NUMBER);
        }
        self.wait_for_answer(until)?;
        if to.is_empty() {
            return Ok(0);
        }
        loop {
            let got = self.rest.with(|r| {
                loop {
                    if r.at < r.bytes.len() {
                        let n = to.len().min(r.bytes.len() - r.at);
                        to[..n].copy_from_slice(&r.bytes[r.at..r.at + n]);
                        if !peek {
                            r.at += n;
                        }
                        return Some(Ok(n as u64));
                    }
                    if r.ended {
                        return Some(Ok(0));
                    }
                    match look(&self.to) {
                        Ok(m) => {
                            // An empty message says that this was all.
                            r.ended = m.bytes.is_empty();
                            r.bytes = if self.device.is_some() { as_events(&m.bytes) } else { m.bytes };
                            r.at = 0;
                        }
                        Err(error::EMPTY) => return None,
                        // Somebody outside says it when all was said.
                        Err(error::CLOSED) if self.begin.is_some() => return Some(Err(no::BROKEN_OFF)),
                        Err(error::CLOSED) => r.ended = true,
                        Err(_) => return Some(Err(no::BROKEN)),
                    }
                }
            });
            match got {
                Some(answer) => return answer,
                None => sleep_for(&self.to, news::MESSAGE | self.owes(), until)?,
            }
        }
    }

    fn send(&self, part: &[u8], until: u64) -> Answer<()> {
        loop {
            match send(&self.to, part, vec![]) {
                Ok(()) => return Ok(()),
                Err(error::FULL) => sleep_for(&self.to, news::ROOM, until)?,
                Err(error::CLOSED) => return Err(no::NOBODY_READS),
                Err(error::MEMORY) => return Err(no::MEMORY),
                Err(_) => return Err(no::BROKEN),
            }
        }
    }

    pub fn write(&self, from: &[u8], until: u64) -> Answer {
        if !self.writes {
            return Err(no::BAD_NUMBER);
        }
        self.wait_for_answer(until)?;
        if self.silent.load(Ordering::Acquire) {
            return Err(no::NOBODY_READS);
        }
        let mut done = 0;
        for part in from.chunks(PART) {
            match self.send(part, until) {
                Err(e) if done == 0 => return Err(e),
                Err(_) => break,
                Ok(()) => done += part.len() as u64,
            }
        }
        Ok(done)
    }

    /// `how`: 0 for reading, 1 for writing, 2 for both.
    fn end(&self, how: u64, until: u64) -> Answer {
        if how != 1 {
            self.rest.with(|r| *r = Rest { ended: true, ..Rest::default() });
        }
        if how != 0 && !self.silent.swap(true, Ordering::AcqRel) {
            // If the other side is gone, it does not need to know.
            self.owed.store(self.send(b"", until) == Err(no::AGAIN), Ordering::Release);
        }
        Ok(0)
    }

    /// Says that nothing more comes, if we still have to. -> what to wait for if there is no room yet
    fn owes(&self) -> u32 {
        if self.owed.load(Ordering::Acquire) {
            if send(&self.to, b"", vec![]) == Err(error::FULL) {
                return news::ROOM;
            }
            self.owed.store(false, Ordering::Release);
        }
        0
    }

    /// What is ready now. If it is nothing, `sleep` gets what to wait for.
    fn ready(&self, want: i16, sleep: &mut Vec<Wait>) -> i16 {
        match self.answered() {
            Some(Ok(())) => {}
            Some(Err(_)) => return want & (IN | OUT) | WRONG | GONE,
            None => {
                sleep.push(Wait { handle: self.to.0, want: news::MESSAGE, got: 0 });
                return 0;
            }
        }
        let there = self.reads && self.rest.with(|r| r.ended || r.at < r.bytes.len());
        let ask = if self.reads && want & IN != 0 { news::MESSAGE } else { 0 } | if self.writes && want & OUT != 0 { news::ROOM } else { 0 };
        let got = state(&self.to, ask);
        let mut all = 0;
        if there || got & news::MESSAGE != 0 || self.reads && got & news::CLOSED != 0 {
            all |= want & IN;
        }
        if got & (news::ROOM | news::CLOSED) != 0 && self.writes {
            all |= want & OUT;
        }
        if got & news::CLOSED != 0 {
            all |= GONE;
        }
        if all == 0 {
            sleep.push(Wait { handle: self.to.0, want: ask | self.owes(), got: 0 });
        }
        all
    }
}

/// Waits for calls.
pub struct Listener {
    port: u16,
    calls: Lock<Arc<Handle>>,
}

impl Listener {
    fn new(port: u16) -> Answer<Listener> {
        let (port, calls) = connect(talk::LISTEN, port)?;
        Ok(Listener { port, calls: Lock::new(Arc::new(calls)) })
    }

    fn accept(&self, until: u64) -> Answer<Stream> {
        loop {
            let calls = self.calls.with(|c| c.clone());
            match look(&calls) {
                Ok(mut m) => {
                    let (Some(to), Some(([port], _))) = (m.handles.pop(), unpack::<1>(&m.bytes)) else { continue };
                    return Ok(Stream { places: [(HOME, self.port), (HOME, port as u16)], ..Stream::new(to, true, true) });
                }
                Err(error::EMPTY) => sleep_for(&calls, news::MESSAGE, until)?,
                // The one who connects us has ended. The next one has to know that we are here.
                Err(_) => {
                    let new = Arc::new(connect(talk::LISTEN, self.port)?.1);
                    self.calls.with(|c| *c = new);
                }
            }
        }
    }
}

/// Asks the program that brings others together. Gives our port and our side of the new channel.
fn connect(what: u64, port: u16) -> Answer<(u16, Handle)> {
    let l = linux();
    l.talk.with(|line| {
        loop {
            if line.is_none() {
                *line = match find(&l.manager, "talk0") {
                    Ok(all) => all.into_iter().next(),
                    Err(error::EMPTY | GIVEN_UP) => return Err(no::NO_WAY),
                    Err(_) => return Err(no::ACCESS),
                };
            }
            let to = line.as_ref().ok_or(no::ACCESS)?;
            let [here, there] = channel().map_err(|_| no::MEMORY)?;
            match send(to, &pack(&[what, port.into()]), vec![there]).and_then(|()| receive(to)) {
                Ok(m) => {
                    let ([code], rest) = unpack::<1>(&m.bytes).ok_or(no::BROKEN)?;
                    return match code as i64 {
                        0 => Ok((unpack::<1>(rest).ok_or(no::BROKEN)?.0[0] as u16, here)),
                        error::EMPTY => Err(no::REFUSED),
                        error::FULL => Err(no::IN_USE),
                        _ => Err(no::ACCESS),
                    };
                }
                Err(error::CLOSED) => *line = None,
                Err(_) => return Err(no::BROKEN),
            }
        }
    })
}

/// This computer.
pub const HOME: [u8; 4] = [127, 0, 0, 1];

enum State {
    /// With the port that it wants.
    New(u16),
    /// For single packets. Before the first one, there is nothing.
    Mail(Option<Arc<Mail>>),
    Listens(Arc<Listener>),
    Goes(Arc<Stream>),
}

pub struct Talk {
    state: Lock<State>,
    /// It never waits.
    pub quick: AtomicBool,
    /// So long it waits when it reads and when it writes. 0: for ever.
    pub limits: [AtomicU64; 2],
}

impl Talk {
    fn with(state: State) -> Talk {
        Talk { state: Lock::new(state), quick: AtomicBool::new(false), limits: Default::default() }
    }

    pub fn socket() -> Talk {
        Talk::with(State::New(0))
    }

    pub fn mail() -> Talk {
        Talk::with(State::Mail(None))
    }

    /// If this is for single packets: its place there.
    pub fn post(&self) -> Option<Answer<Arc<Mail>>> {
        self.state.with(|s| match s {
            State::Mail(m) => Some(match m {
                Some(m) => Ok(m.clone()),
                None => Mail::new().map(|new| m.insert(Arc::new(new)).clone()),
            }),
            _ => None,
        })
    }

    pub fn of(s: Stream) -> Talk {
        Talk::with(State::Goes(Arc::new(s)))
    }

    /// Two that belong together. `both`: each reads and writes. Else the first one only reads.
    pub fn pair(both: bool) -> Answer<[Talk; 2]> {
        let [a, b] = channel().map_err(|_| no::MEMORY)?;
        Ok([Talk::of(Stream::new(a, true, both)), Talk::of(Stream::new(b, both, true))])
    }

    pub fn stream(&self) -> Answer<Arc<Stream>> {
        self.state.with(|s| if let State::Goes(s) = s { Ok(s.clone()) } else { Err(no::NOT_CONNECTED) })
    }

    /// Until when a call may take.
    pub fn patience(&self, limit: Option<usize>) -> u64 {
        let most = limit.map_or(0, |n| self.limits[n].load(Ordering::Relaxed));
        match most {
            _ if self.quick.load(Ordering::Relaxed) => 0,
            0 => NEVER,
            most => now().saturating_add(most),
        }
    }

    pub fn read(&self, to: &mut [u8], peek: bool) -> Answer {
        self.stream()?.read(to, peek, self.patience(Some(0)))
    }

    pub fn write(&self, from: &[u8]) -> Answer {
        self.stream()?.write(from, self.patience(Some(1)))
    }

    pub fn end(&self, how: u64) -> Answer {
        if how > 2 { Err(no::WRONG) } else { self.stream()?.end(how, self.patience(Some(1))) }
    }

    pub fn bind(&self, port: u16) -> Answer {
        self.state.with(|s| match s {
            State::New(p) => {
                *p = port;
                Ok(0)
            }
            _ => Err(no::WRONG),
        })
    }

    pub fn listen(&self) -> Answer {
        self.state.with(|s| {
            if let State::New(port) = s {
                *s = State::Listens(Arc::new(Listener::new(*port)?));
            }
            if let State::Listens(_) = s { Ok(0) } else { Err(no::WRONG) }
        })
    }

    pub fn call(&self, (at, port): Place) -> Answer {
        if let Some(m) = self.post() {
            m?.connect((at, port));
            return Ok(0);
        }
        let outside = self.state.with(|s| -> Answer<Option<(Arc<Stream>, bool)>> {
            match s {
                State::New(_) if at[0] != 127 && at != [0; 4] => {
                    let new = Arc::new(online::call((at, port))?);
                    *s = State::Goes(new.clone());
                    Ok(Some((new, true)))
                }
                State::Goes(s) if s.begin.is_some() => Ok(Some((s.clone(), false))),
                _ => Ok(None),
            }
        })?;
        if let Some((s, new)) = outside {
            return match s.answered() {
                None if self.quick.load(Ordering::Relaxed) => Err(if new { no::BEGINS } else { no::ALREADY }),
                Some(Ok(())) if !new => Err(no::CONNECTED),
                _ => s.wait_for_answer(self.patience(Some(1))).map(|()| 0).map_err(|e| if e == no::AGAIN { no::BEGINS } else { e }),
            };
        }
        self.state.with(|s| match s {
            State::New(_) => {
                let (mine, to) = connect(talk::CALL, port)?;
                *s = State::Goes(Arc::new(Stream { places: [(HOME, mine), (HOME, port)], ..Stream::new(to, true, true) }));
                Ok(0)
            }
            State::Listens(_) | State::Mail(_) => Err(no::WRONG),
            State::Goes(_) => Err(no::CONNECTED),
        })
    }

    pub fn accept(&self) -> Answer<Stream> {
        let l = self.state.with(|s| if let State::Listens(l) = s { Ok(l.clone()) } else { Err(no::WRONG) })?;
        l.accept(self.patience(None))
    }

    /// Our place, and the one of the other side.
    pub fn places(&self) -> (Place, Option<Place>) {
        self.state.with(|s| match s {
            State::New(p) => ((HOME, *p), None),
            State::Mail(m) => m.as_ref().map_or_else(Default::default, |m| (m.mine, m.partner())),
            State::Listens(l) => ((HOME, l.port), None),
            State::Goes(s) => (s.places[0], Some(s.places[1])),
        })
    }

    /// What went wrong with a call to the outside, or 0.
    pub fn trouble(&self) -> i64 {
        self.stream().ok().and_then(|s| s.answered()?.err()).unwrap_or(0)
    }

    /// See `Stream::ready`. The handles stay open as long as `keep`.
    pub fn ready(&self, want: i16, sleep: &mut Vec<Wait>, keep: &mut Vec<Arc<Handle>>) -> i16 {
        match self.post() {
            Some(Ok(m)) => return m.ready(want, sleep),
            Some(Err(_)) => return WRONG,
            None => {}
        }
        let l = match self.state.with(|s| match s {
            State::New(_) | State::Mail(_) => None,
            State::Listens(l) => Some(Err(l.clone())),
            State::Goes(s) => Some(Ok(s.clone())),
        }) {
            None => return GONE,
            Some(Ok(s)) => return s.ready(want, sleep),
            Some(Err(l)) => l.calls.with(|c| c.clone()),
        };
        // After a mistake of the one who connects us, `accept` has work, too.
        let got = state(&l, news::MESSAGE) != 0;
        if !got {
            sleep.push(Wait { handle: l.0, want: news::MESSAGE, got: 0 });
        }
        keep.push(l);
        if got { want & IN } else { 0 }
    }
}
