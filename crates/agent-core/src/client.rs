use crate::protocol::{Hello, Reply, Request};
use serde::Serialize;
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

/// A line to the running service. Only this user can read the token it needs.
pub struct Client {
    stream: BufReader<TcpStream>,
}

impl Client {
    pub fn connect(home: &Path) -> Result<Client, String> {
        Client::connect_with(home, None)
    }

    pub fn connect_with(home: &Path, token: Option<&str>) -> Result<Client, String> {
        let (port, saved) = crate::session::load(home)?.ok_or("The service is not running.")?;
        let stream = with_a_free_port(|| TcpStream::connect(("127.0.0.1", port))).map_err(|e| e.to_string())?;
        // Longer than the service holds back a snapshot.
        stream.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
        let mut c = Client { stream: BufReader::new(stream) };
        c.send(&Hello { token: token.unwrap_or(&saved).into() })?;
        Ok(c)
    }

    fn send(&mut self, v: &impl Serialize) -> Result<(), String> {
        let mut line = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.stream.get_mut().write_all(&line).map_err(|e| e.to_string())
    }

    pub fn call(&mut self, r: &Request) -> Result<Reply, String> {
        self.send(r)?;
        let mut line = String::new();
        match self.stream.read_line(&mut line) {
            Ok(0) => Err("The service closed the line.".into()),
            Ok(_) => serde_json::from_str(&line).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Now and then Windows picks a port that is still blocked by an earlier connection to the same
/// service, and refuses (DECISIONS.md, 28). Nothing was sent, so it is safe to ask for another port.
fn with_a_free_port<T>(mut connect: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..9 {
        match connect() {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {}
            other => return other,
        }
    }
    connect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_port_is_not_the_end() {
        let run = |answers: &[Option<io::ErrorKind>]| {
            let mut tries = 0;
            let end = with_a_free_port(|| {
                tries += 1;
                answers[tries.min(answers.len()) - 1].map_or(Ok(()), |e| Err(e.into()))
            });
            (end.map_err(|e| e.kind()), tries)
        };
        let (blocked, refused) = (io::ErrorKind::AddrInUse, io::ErrorKind::ConnectionRefused);
        assert_eq!(run(&[None]), (Ok(()), 1));
        assert_eq!(run(&[Some(blocked), Some(blocked), None]), (Ok(()), 3));
        // Nobody is there: asking again is not the client's job.
        assert_eq!(run(&[Some(refused)]), (Err(refused), 1));
        // It does not ask for ever.
        assert_eq!(run(&[Some(blocked)]), (Err(blocked), 10));
    }
}
