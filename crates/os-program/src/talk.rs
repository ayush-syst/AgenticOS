//! Brings programs together that want to talk, as with the address 127.0.0.1 on Linux. After that they
//! have a channel of their own, and nothing goes through this program.
use crate::manager::{Service, serve};
use crate::{Answer, Handle, now, pack, send, unpack, wait};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{Wait, error};

/// (port, or 0 for any), with a channel: from now on, all who call come over it, each as (their port)
/// and a channel. -> the port
pub const LISTEN: u64 = 0;
/// (port), with a channel: the other side of it goes to whoever listens there. -> our own port
pub const CALL: u64 = 1;

/// Ports that nobody asked for by number begin here.
const ANY: u16 = 32768;
/// So many ports one program can listen on.
const MOST: usize = 64;

struct Talk {
    /// Port, the channel of the one who asked, and where the calls go.
    ports: Vec<(u16, u32, Handle)>,
    /// Who may also listen. With a port, that is all that it may.
    listen: Vec<(u32, Option<u16>)>,
    next: u16,
}

pub fn run(control: &Handle) -> Answer<()> {
    // Not the same numbers after each start.
    serve(control, &mut Talk { ports: vec![], listen: vec![], next: (now() >> 10) as u16 })
}

/// Nobody is at the other end any more.
fn is_gone(h: &Handle) -> bool {
    wait(&mut [Wait { handle: h.0, want: 0, got: 0 }], 0).is_ok()
}

impl Talk {
    fn some_port(&mut self) -> u16 {
        loop {
            self.next = self.next.wrapping_add(1) | ANY;
            if !self.ports.iter().any(|p| p.0 == self.next) {
                return self.next;
            }
        }
    }

    fn ask(&mut self, who: &Handle, bytes: &[u8], mut given: Vec<Handle>) -> Answer {
        let ([what, port], _) = unpack::<2>(bytes).ok_or(error::VALUE)?;
        let port = u16::try_from(port).map_err(|_| error::VALUE)?;
        let line = given.pop().ok_or(error::VALUE)?;
        self.ports.retain(|p| !is_gone(&p.2));
        let may = self.listen.iter().find(|l| l.0 == who.0).map(|l| l.1);
        if let Some(Some(only)) = may
            && (what, port) != (LISTEN, only)
        {
            return Err(error::RIGHT);
        }
        match what {
            LISTEN => {
                if may.is_none() || self.ports.iter().filter(|p| p.1 == who.0).count() >= MOST {
                    return Err(error::RIGHT);
                }
                if self.ports.iter().any(|p| p.0 == port) {
                    return Err(error::FULL);
                }
                let port = if port == 0 { self.some_port() } else { port };
                self.ports.push((port, who.0, line));
                Ok(port.into())
            }
            CALL => {
                let mine = self.some_port().into();
                let to = self.ports.iter().find(|p| p.0 == port).ok_or(error::EMPTY)?;
                // Too many are waiting there already: that is the same as nobody.
                send(&to.2, &pack(&[mine]), vec![line]).map_err(|_| error::EMPTY)?;
                Ok(mine)
            }
            _ => Err(error::VALUE),
        }
    }
}

impl Service for Talk {
    fn comes(&mut self, who: &Handle, may: &str) {
        if let Some(only) = may.strip_prefix("listen") {
            self.listen.push((who.0, only.strip_prefix('=').and_then(|n| n.parse().ok())));
        }
    }

    fn gone(&mut self, who: &Handle) {
        self.listen.retain(|l| l.0 != who.0);
        self.ports.retain(|p| p.1 != who.0);
    }

    fn message(&mut self, who: &Handle, bytes: &[u8], given: Vec<Handle>) -> Option<Vec<u8>> {
        Some(match self.ask(who, bytes, given) {
            Ok(port) => pack(&[0, port]),
            Err(e) => pack(&[e as u64]),
        })
    }
}
