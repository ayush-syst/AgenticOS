//! Listens on this computer only. Every line needs the secret token first.
use crate::agent::Agent;
use crate::protocol::{Hello, Reply, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

const MAX_LINE: u64 = 1_000_000;

pub fn serve() -> Result<(), String> {
    let home = crate::data_folder();
    let vault = storage::Vault::open(&home)?;
    let lock = std::fs::File::create(home.join("service.lock")).map_err(|e| e.to_string())?;
    if lock.try_lock().is_err() {
        return Err("The service is already running.".into());
    }
    let agent = Agent::start(vault.clone(), crate::work_folder())?;

    let mut raw = [0; 32];
    getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
    let token: Arc<str> = raw.iter().map(|b| format!("{b:02x}")).collect::<String>().into();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    vault.save("session", &(port, &*token))?;

    for s in listener.incoming().flatten() {
        let (agent, token, vault) = (agent.clone(), token.clone(), vault.clone());
        std::thread::spawn(move || talk(&agent, &token, &vault, s));
    }
    Ok(())
}

fn talk(agent: &Arc<Agent>, token: &str, vault: &storage::Vault, stream: TcpStream) -> Option<()> {
    let mut r = BufReader::new(stream);
    r.get_ref().set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let hello: Hello = serde_json::from_str(&line(&mut r)?).ok()?;
    let same = hello.token.len() == token.len() && hello.token.bytes().zip(token.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
    if !same {
        return None;
    }
    r.get_ref().set_read_timeout(None).ok()?;
    loop {
        let request = serde_json::from_str::<Request>(&line(&mut r)?);
        let quits = matches!(request, Ok(Request::Shutdown));
        let ends = matches!(request, Ok(Request::Shutdown | Request::DeleteAllData));
        let reply = request.map_or_else(|e| Reply::Error(format!("I did not understand: {e}")), |q| agent.handle(q));
        if quits {
            let _ = vault.save("session", &(0, "")); // see `ended_on_purpose`
        }
        let mut raw = serde_json::to_vec(&reply).ok()?;
        raw.push(b'\n');
        r.get_mut().write_all(&raw).ok()?;
        if ends && !matches!(reply, Reply::Error(_)) {
            std::process::exit(0); // Windows ends the workers and Chrome with us
        }
    }
}

fn line(r: &mut BufReader<TcpStream>) -> Option<String> {
    let mut s = String::new();
    let n = r.by_ref().take(MAX_LINE).read_line(&mut s).ok()?;
    (n > 0 && s.ends_with('\n')).then_some(s)
}
