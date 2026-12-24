//! Answers requests of programs on this computer, in the same form as Ollama and online models:
//! "GET /api/tags" and "POST /v1/chat/completions" with "stream". The whole answer comes in one
//! piece. Before that, there are signs of life, so that both sides notice when the other one is gone.
use crate::file::Lists;
use crate::model::Model;
use crate::talk::Thinker;
use crate::team::{self, Team};
use crate::words::Words;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

pub const NAME: &str = "lfm3:1.7b";
/// The longest request, in bytes.
const MOST: usize = 1 << 20;

/// Never returns. It answers from the start, and requests wait until the model is ready. When
/// `load` fails, every request gets the reason. `first` is a request of the usual kind.
/// Its threads live only while there is work, because they never sleep (see `team`).
pub fn serve(calls: TcpListener, threads: usize, load: impl FnOnce(&mut Team) -> Result<(Model, Lists), String>, first: &Value) {
    let (to, jobs) = mpsc::channel();
    std::thread::spawn(move || {
        for call in calls.incoming().flatten() {
            let to = to.clone();
            // Without an answer, the other side sees that the line is closed.
            std::thread::spawn(move || take(call, &to));
        }
    });
    let mut ready = team::with(threads, |team| {
        let (model, lists) = load(team)?;
        let mut thinker = Thinker::new(model, Words::new(&lists)?)?;
        thinker.warm_up(team, first).map(|()| thinker)
    });
    match &ready {
        Ok(_) => println!("model: ready"),
        Err(e) => println!("model: {e}"),
    }
    for (mut line, body) in jobs {
        let done = match &mut ready {
            Ok(thinker) => team::with(threads, |team| answer(thinker, team, &mut line, &body)),
            Err(e) => refuse(&mut line, "503 Service Unavailable", e),
        };
        let _ = done; // the other side is gone
    }
}

fn refuse(line: &mut TcpStream, status: &str, why: &str) -> std::io::Result<()> {
    send(line, status, &json!({"error": {"message": why}}))
}

fn send(line: &mut TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    write!(line, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// Reads one request. Only a talk goes on to the model.
fn take(mut line: TcpStream, to: &mpsc::Sender<(TcpStream, Value)>) -> std::io::Result<()> {
    line.set_read_timeout(Some(Duration::from_secs(10)))?;
    line.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut raw = vec![];
    let mut some = [0; 4096];
    let (head, body) = loop {
        let n = line.read(&mut some)?;
        raw.extend(&some[..n]);
        if n == 0 || raw.len() > MOST {
            return refuse(&mut line, "400 Bad Request", "this is no request that I can read");
        }
        let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
        let size = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
        if raw.len() - end - 4 >= size {
            break (head, raw.split_off(end + 4));
        }
    };
    if head.starts_with("get /api/tags ") {
        return send(&mut line, "200 OK", &json!({"models": [{"name": NAME}]}));
    }
    if !head.starts_with("post /v1/chat/completions ") {
        return refuse(&mut line, "404 Not Found", "there is nothing here");
    }
    match serde_json::from_slice(&body) {
        Ok(body) => to.send((line, body)).map_err(std::io::Error::other),
        Err(_) => refuse(&mut line, "400 Bad Request", "the request is no JSON"),
    }
}

fn answer(thinker: &mut Thinker, team: &mut Team, line: &mut TcpStream, body: &Value) -> std::io::Result<()> {
    let talk = match thinker.talk(body) {
        Ok(t) => t,
        Err(e) => return refuse(line, "400 Bad Request", &e),
    };
    line.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")?;
    let Some(done) = thinker.answer(team, body, &talk, &mut || line.write_all(b":\n\n").is_ok()) else { return Ok(()) };
    let piece = match done {
        Ok(a) => {
            let calls: Vec<Value> = a.call.iter().map(|(name, values)| json!({"index": 0, "id": "call_0", "type": "function", "function": {"name": name, "arguments": values.to_string()}})).collect();
            json!({
                "object": "chat.completion.chunk", "model": NAME, "cut": talk.cut,
                "choices": [{"index": 0, "delta": {"role": "assistant", "content": a.text, "tool_calls": calls}, "finish_reason": if calls.is_empty() { "stop" } else { "tool_calls" }}],
                "usage": {"prompt_tokens": a.read, "completion_tokens": a.wrote},
            })
        }
        Err(e) => json!({"error": {"message": e}}),
    };
    write!(line, "data: {piece}\n\ndata: [DONE]\n\n")
}
