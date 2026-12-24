use crate::protocol::{Hello, Reply, Request};
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;
use storage::Vault;

/// A line to the running service. Only this Windows user can read the token it needs.
pub struct Client {
    stream: BufReader<TcpStream>,
}

impl Client {
    pub fn connect(home: &Path) -> Result<Client, String> {
        Client::connect_with(home, None)
    }

    pub fn connect_with(home: &Path, token: Option<&str>) -> Result<Client, String> {
        let (port, saved): (u16, String) = Vault::open(home)?.load("session")?.ok_or("The service is not running.")?;
        let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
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
