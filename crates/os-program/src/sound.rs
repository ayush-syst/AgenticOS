//! The driver for the sound card of a virtual machine ("virtio-snd"): one speaker and one microphone.
//! It answers at once, and never waits for the card, so a client that has to wait asks again.
use crate::manager::{Service, serve};
use crate::virtio::{DATA, Virtio};
use crate::{Answer, Handle, now, pack, say, sleep, unpack};
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::error;
use os_core::pages::PAGE;

/// What one can ask. The answer begins with a number: 0, or an error.
/// -> what there is: `SPEAKER` and `MICROPHONE`
pub const INFO: u64 = 0;
/// (end, numbers in a second, channels): from now on it is ours, and a microphone listens. Error `VALUE`:
/// the card can't do this. `FULL`: it is in use, perhaps by the same program. `EMPTY`: there is none.
pub const OPEN: u64 = 1;
/// (end)
pub const CLOSE: u64 = 2;
/// (end, bytes at most) -> bytes, perhaps none
pub const READ: u64 = 3;
/// (end), bytes -> so many it took. Only whole numbers for all sides.
pub const WRITE: u64 = 4;
/// (end) -> bytes that the speaker did not say yet, or that nobody took from the microphone yet
pub const LEFT: u64 = 5;

pub const SPEAKER: u64 = 1;
pub const MICROPHONE: u64 = 2;

/// The lists of orders: for the card itself, its news, sound to play, and sound that it heard.
const LISTS: usize = 4;
const HEARD: usize = 3;
const PLACE: usize = PAGE;
const PLACES: usize = 32;
const TALK: usize = LISTS * DATA;
const BEGIN: usize = TALK + PAGE;
pub const SHARED: usize = BEGIN + 2 * PLACES * PLACE;
/// Before each piece of sound is the number of its stream, and behind it 8 bytes from the card.
const HEAD: usize = 4;
const STATUS: usize = 8;
/// Where the card's answer to an order for itself begins.
const ANSWER: usize = TALK + 512;
/// Of what the microphone heard, we keep so many pieces: 40 seconds, and at most 8 MB. On a busy computer,
/// whoever listens can be some seconds late. The oldest ones go first.
const MOST_HEARD: usize = 2000;

const GOOD: u32 = 0x8000;
const WHAT: u32 = 0x100;
const SET: u32 = 0x101;
const PREPARE: u32 = 0x102;
const RELEASE: u32 = 0x103;
const START: u32 = 0x104;
const STOP: u32 = 0x105;
/// The card's numbers for speeds, and for whole numbers with 16 bits.
const SPEEDS: [(u64, u8); 8] = [(8000, 1), (11025, 2), (16000, 3), (22050, 4), (32000, 5), (44100, 6), (48000, 7), (96000, 10)];
const BITS_16: u8 = 5;

/// The speaker or the microphone.
struct End {
    stream: u32,
    formats: u64,
    speeds: u64,
    channels: [u8; 2],
    /// Who has it.
    owner: Option<u32>,
    /// Bytes in one piece of 20 thousandths of a second.
    piece: usize,
    /// Bytes for all sides at one moment. The card waits for ever for the rest of an unfinished one.
    moment: usize,
    starts: bool,
    /// Places that the card does not have now, and how many bytes are in each one that it has.
    free: Vec<u16>,
    inside: [usize; PLACES],
    heard: VecDeque<Vec<u8>>,
}

struct Sound {
    v: Virtio,
    /// The speaker, and then the microphone.
    ends: [Option<End>; 2],
    places: u16,
}

pub fn run(control: &Handle, given: [Handle; 3], parts: [u64; 5]) -> Answer<()> {
    let v = Virtio::start(given, parts, 0, LISTS as u16)?;
    let places = (v.room / 2).min(PLACES as u16);
    let mut s = Sound { v, ends: [None, None], places };
    for stream in 0..s.v.own::<u32>(4).min(16) {
        s.order(&[WHAT, stream, 1, 32], 32)?;
        let place = usize::from(s.v.shared.get::<u8>(ANSWER + 4 + 24) == 1);
        let all = |at: usize| s.v.shared.get::<[u32; 2]>(ANSWER + 4 + at);
        let all = |at: usize| u64::from(all(at)[0]) | u64::from(all(at)[1]) << 32;
        let (formats, speeds) = (all(8), all(16));
        let channels = [25, 26].map(|at| s.v.shared.get::<u8>(ANSWER + 4 + at));
        let free = (0..places).collect();
        s.ends[place].get_or_insert(End { stream, formats, speeds, channels, owner: None, piece: 0, moment: 1, starts: false, free, inside: [0; PLACES], heard: VecDeque::new() });
    }
    serve(control, &mut s)
}

fn place(end: usize, n: u16) -> usize {
    BEGIN + (end * PLACES + n as usize) * PLACE
}

impl Sound {
    /// Tells the card something, and waits: it answers at once. `more`: bytes behind its answer.
    /// If it does not, nobody knows what it does next, such as listen. So this driver ends, and the next
    /// one begins with a fresh card.
    fn order(&mut self, words: &[u32], more: usize) -> Answer<()> {
        for (n, word) in words.iter().enumerate() {
            self.v.shared.set(TALK + 4 * n, *word);
        }
        self.v.shared.set(ANSWER, 0u32);
        self.v.order_in(0, 0, &[(TALK, 4 * words.len(), false), (ANSWER, 4 + more, true)]);
        let until = now() + 2_000_000_000;
        while self.v.done_in(0).is_none() {
            if now() > until {
                say!("the card does not answer");
                crate::end(3);
            }
            sleep(100_000);
        }
        if self.v.shared.get::<u32>(ANSWER) == GOOD { Ok(()) } else { Err(error::VALUE) }
    }

    /// Takes back what the card is done with.
    fn collect(&mut self) {
        for n in 0..2 {
            while let Some((first, size)) = self.v.done_in(HEARD - 1 + n) {
                let Some(e) = &mut self.ends[n] else { continue };
                let one = first / 2;
                if n == 1 && e.owner.is_some() && size > STATUS {
                    let mut piece = vec![0; (size - STATUS).min(e.piece)];
                    self.v.shared.read(place(1, one) + HEAD, &mut piece);
                    if e.heard.len() >= MOST_HEARD {
                        e.heard.pop_front();
                    }
                    e.heard.push_back(piece);
                }
                e.inside[one as usize] = 0;
                e.free.push(one);
            }
        }
        if self.ends[1].as_ref().is_some_and(|e| e.starts) {
            self.listen();
        }
    }

    /// Gives the card all free places for what it hears.
    fn listen(&mut self) {
        let Some(e) = &mut self.ends[1] else { return };
        for n in core::mem::take(&mut e.free) {
            let at = place(1, n);
            self.v.shared.set(at, e.stream);
            self.v.order_in(HEARD, 2 * n, &[(at, HEAD, false), (at + HEAD, e.piece + STATUS, true)]);
        }
    }

    fn open(&mut self, who: u32, n: usize, speed: u64, channels: u64) -> Answer<()> {
        let e = self.ends[n].as_mut().ok_or(error::EMPTY)?;
        if e.owner.is_some() {
            return Err(error::FULL);
        }
        let number = SPEEDS.iter().find(|s| s.0 == speed && e.speeds >> s.1 & 1 == 1).ok_or(error::VALUE)?.1;
        let piece = (speed / 50) as usize * 2 * channels as usize;
        let fits = (u64::from(e.channels[0])..=u64::from(e.channels[1])).contains(&channels);
        if !fits || e.formats >> BITS_16 & 1 == 0 || piece > PLACE - HEAD - STATUS {
            return Err(error::VALUE);
        }
        let stream = e.stream;
        let kind = u32::from_le_bytes([channels as u8, BITS_16, number, 0]);
        self.order(&[SET, stream, (piece * self.places as usize) as u32, piece as u32, 0, kind], 0)?;
        self.order(&[PREPARE, stream], 0)?;
        let Some(e) = &mut self.ends[n] else { return Err(error::EMPTY) };
        (e.owner, e.piece, e.moment) = (Some(who), piece, 2 * channels as usize);
        if n == 1 {
            self.listen();
            say!("the microphone is on");
            if let Err(e) = self.begin(n) {
                self.close(n)?;
                return Err(e);
            }
        }
        Ok(())
    }

    fn begin(&mut self, n: usize) -> Answer<()> {
        let Some(e) = self.ends[n].as_mut().filter(|e| !e.starts) else { return Ok(()) };
        e.starts = true;
        let stream = e.stream;
        self.order(&[START, stream], 0)
    }

    /// Afterwards the card is silent, or hears nothing, and has no place of ours any more.
    fn close(&mut self, n: usize) -> Answer<()> {
        let Some(e) = self.ends[n].as_mut().filter(|e| e.owner.is_some()) else { return Ok(()) };
        let (stream, runs) = (e.stream, core::mem::take(&mut e.starts));
        e.owner = None;
        if runs {
            self.order(&[STOP, stream], 0)?;
        }
        self.order(&[RELEASE, stream], 0)?;
        let until = now() + 2_000_000_000;
        loop {
            self.collect();
            let Some(e) = &mut self.ends[n] else { return Ok(()) };
            if e.free.len() == self.places as usize {
                e.heard.clear();
                if n == 1 {
                    say!("the microphone is off");
                }
                return Ok(());
            }
            if now() > until {
                say!("the card keeps our memory");
                crate::end(3);
            }
            sleep(100_000);
        }
    }

    fn write(&mut self, from: &[u8]) -> Answer<u64> {
        let mut done = 0;
        let e = self.ends[0].as_mut().ok_or(error::EMPTY)?;
        if !from.len().is_multiple_of(e.moment) {
            return Err(error::VALUE);
        }
        for piece in from.chunks(e.piece) {
            let Some(n) = e.free.pop() else { break };
            let at = place(0, n);
            self.v.shared.set(at, e.stream);
            self.v.shared.write(at + HEAD, piece);
            self.v.order_in(HEARD - 1, 2 * n, &[(at, HEAD + piece.len(), false), (at + PLACE - STATUS, STATUS, true)]);
            e.inside[n as usize] = piece.len();
            done += piece.len();
        }
        if done > 0 {
            self.begin(0)?;
        }
        Ok(done as u64)
    }

    fn ask(&mut self, who: u32, bytes: &[u8]) -> Answer<Vec<u8>> {
        let ([what, end, a, b], data) = unpack::<4>(bytes).ok_or(error::VALUE)?;
        if what == INFO {
            return Ok(pack(&[self.ends.iter().zip([SPEAKER, MICROPHONE]).filter(|e| e.0.is_some()).map(|e| e.1).sum()]));
        }
        let n = [SPEAKER, MICROPHONE].iter().position(|e| *e == end).ok_or(error::VALUE)?;
        if what == OPEN {
            return self.open(who, n, a, b).map(|()| vec![]);
        }
        let e = self.ends[n].as_mut().filter(|e| e.owner == Some(who)).ok_or(error::RIGHT)?;
        match what {
            CLOSE => self.close(n).map(|()| vec![]),
            READ if n == 1 => {
                let a = a.min(crate::files::MOST as u64);
                let mut all = vec![];
                while let Some(piece) = e.heard.front_mut() {
                    let count = piece.len().min(a as usize - all.len());
                    all.extend(piece.drain(..count));
                    if !piece.is_empty() {
                        break;
                    }
                    e.heard.pop_front();
                }
                Ok(all)
            }
            WRITE if n == 0 => self.write(data).map(|n| pack(&[n])),
            LEFT => Ok(pack(&[(e.inside.iter().sum::<usize>() + e.heard.iter().map(Vec::len).sum::<usize>()) as u64])),
            _ => Err(error::VALUE),
        }
    }
}

impl Service for Sound {
    fn event(&self) -> Option<&Handle> {
        Some(&self.v.event)
    }

    fn happened(&mut self, _: &[Handle]) {
        self.v.quiet();
        self.collect();
    }

    fn message(&mut self, who: &Handle, bytes: &[u8], _: Vec<Handle>) -> Option<Vec<u8>> {
        self.collect();
        Some(match self.ask(who.0, bytes) {
            Ok(mut answer) => {
                answer.splice(0..0, [0; 8]);
                answer
            }
            Err(e) => pack(&[e as u64]),
        })
    }

    /// Whoever ends, also by a mistake, leaves no open microphone.
    fn gone(&mut self, who: &Handle) {
        for n in 0..2 {
            if self.ends[n].as_ref().is_some_and(|e| e.owner == Some(who.0)) && self.close(n).is_err() {
                crate::end(3); // the next one of us begins with a fresh card
            }
        }
    }
}
