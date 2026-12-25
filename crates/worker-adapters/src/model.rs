use crate::web;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A model that needs longer for one answer is of no use.
const LIMIT: Duration = Duration::from_secs(180);

/// A cheap or local model that speaks the common "chat completions" format.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelConfig {
    /// Shown to the user, for example "DeepSeek".
    pub name: String,
    /// Without the `/v1/...` part.
    pub url: String,
    pub model: String,
    /// Only outside services have one.
    pub key: Option<String>,
}

impl std::fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} at {})", self.name, self.model, self.url) // never the key
    }
}

/// Tests put another address here. Empty means "do not look".
fn ollama() -> String {
    std::env::var("MASCOT_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into())
}

fn agent(connect: Duration, answer: Duration) -> Result<ureq::Agent, String> {
    web::agent(ureq::Agent::config_builder().timeout_connect(Some(connect)).timeout_global(Some(answer)).max_redirects(0))
}

impl ModelConfig {
    /// True when nothing leaves this computer.
    pub fn is_local(&self) -> bool {
        // Ollama passes models with such names on to its own servers.
        self.key.is_none() && !self.model.ends_with("-cloud") && !self.model.ends_with(":cloud")
    }

    pub fn check(&self) -> Result<(), String> {
        let here = ["http://127.0.0.1", "http://localhost"].iter().any(|h| {
            self.url.strip_prefix(h).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        });
        if self.url.contains('@') {
            return Err("This address hides where it really goes.".into());
        }
        if here || (self.url.starts_with("https://") && self.key.as_ref().is_some_and(|k| !k.trim().is_empty())) {
            return Ok(());
        }
        Err("An outside model needs an https address and a key. A model on this computer needs a 127.0.0.1 address.".into())
    }

    /// A model that Ollama already has on this computer.
    pub fn find_local() -> Option<ModelConfig> {
        let url = ollama();
        // No Ollama shows at once, because nothing accepts the call. A busy one, or a busy computer,
        // gets time to answer. Otherwise the user would read that there is no model.
        let ask = agent(Duration::from_millis(700), Duration::from_secs(60)).ok()?;
        let tags: Value = ask.get(format!("{url}/api/tags")).call().ok()?.body_mut().read_json().ok()?;
        tags["models"].as_array()?.iter().filter(|m| m["remote_host"].is_null() && m["remote_model"].is_null()).find_map(|m| {
            let model = m["name"].as_str()?.to_string();
            let found = ModelConfig { name: format!("{model} on this computer"), url: url.clone(), model, key: None };
            found.is_local().then_some(found)
        })
    }

    /// One question, one answer. `messages` and `tools` are in the usual form of such models.
    /// `must`: the answer has to be a call of one of the functions.
    pub fn ask(&self, messages: &[Value], tools: &[Value], must: bool, stop: &AtomicBool) -> Result<Said, String> {
        self.ask_within(LIMIT, messages, tools, must, stop)
    }

    fn ask_within(&self, limit: Duration, messages: &[Value], tools: &[Value], must: bool, stop: &AtomicBool) -> Result<Said, String> {
        self.check()?;
        let mut body = json!({"model": self.model, "messages": messages, "temperature": 0, "stream": true});
        if self.is_local() {
            // To think out loud first takes a small model 5 to 40 seconds, and makes it no better here.
            body["reasoning_effort"] = "none".into();
        }
        if !tools.is_empty() {
            body["tools"] = tools.into();
            body["tool_choice"] = if must { "required" } else { "auto" }.into();
        }
        let url = format!("{}/v1/chat/completions", self.url.trim_end_matches('/'));
        let key = self.key.clone();
        // The loop below ends first, and says it better.
        let http = agent(LIMIT, LIMIT + Duration::from_secs(10))?;
        let (tx, rx) = mpsc::channel();
        // On its own thread, so "stop" does not wait for a slow model.
        std::thread::spawn(move || {
            let mut req = http.post(url);
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {}", k.trim()));
            }
            // When nobody waits any more, this ends, the line is closed, and the model stops working.
            if let Some(said) = listen(req, body, || tx.send(None).is_ok()) {
                let _ = tx.send(Some(said));
            }
        });
        let start = Instant::now();
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            if start.elapsed() > limit {
                return Err(format!("{} needed more than {} minutes, so I stopped it.", self.name, LIMIT.as_secs() / 60));
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(None) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err(format!("{} stopped answering.", self.name)),
                Ok(Some(Err(e))) => return Err(format!("{} did not answer: {e}", self.name)),
                Ok(Some(Ok(said))) => return Ok(said),
            }
        }
    }
}

/// What a model said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub text: String,
    /// The functions that it calls, with their values.
    pub calls: Vec<(String, Value)>,
    /// The question was too long, and the model read only its beginning.
    pub cut: bool,
}

/// Sends a question and collects the pieces of the answer. `None`: `go_on` said no.
fn listen(req: ureq::RequestBuilder<ureq::typestate::WithBody>, body: Value, go_on: impl Fn() -> bool) -> Option<Result<Said, String>> {
    let mut answer = match req.config().http_status_as_error(false).build().send_json(body) {
        Ok(a) => a,
        Err(e) => return Some(Err(e.to_string())),
    };
    let status = answer.status();
    let in_pieces = answer.headers().get("content-type").is_some_and(|t| t.as_bytes().starts_with(b"text/event-stream"));
    let mut said = Said::default();
    // The values of a call come as a text, sometimes in many pieces.
    let mut calls: Vec<(String, String)> = vec![];
    let mut add = |piece: &Value| {
        if let Some(why) = piece["error"]["message"].as_str().or(piece["error"].as_str()) {
            return Err(why.to_string());
        }
        said.cut |= piece["cut"] == true;
        let part = if in_pieces { &piece["choices"][0]["delta"] } else { &piece["choices"][0]["message"] };
        said.text += part["content"].as_str().unwrap_or_default();
        for (n, c) in part["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let n = c["index"].as_u64().map_or(n, |n| n as usize).min(calls.len());
            if n == calls.len() {
                calls.push(Default::default());
            }
            calls[n].0 += c["function"]["name"].as_str().unwrap_or_default();
            match &c["function"]["arguments"] {
                Value::String(t) => calls[n].1 += t,
                Value::Null => {}
                other => calls[n].1 += &other.to_string(),
            }
        }
        Ok(())
    };
    let mut lines = BufReader::new(answer.body_mut().as_reader().take(10 << 20)).lines();
    let mut all = String::new();
    let mut whole = !in_pieces;
    let mut read = || {
        while let Some(line) = lines.next().transpose().map_err(|e| e.to_string())? {
            if !go_on() {
                return Ok(false);
            }
            if !in_pieces {
                all += &line;
            } else if let Some(piece) = line.strip_prefix("data:").map(str::trim) {
                if piece == "[DONE]" {
                    whole = true;
                    break;
                }
                add(&serde_json::from_str(piece).map_err(|e| e.to_string())?)?;
            }
        }
        if !in_pieces {
            add(&serde_json::from_str(&all).map_err(|_| format!("the answer is unreadable ({status})"))?)?;
        }
        if !status.is_success() {
            return Err(status.to_string());
        }
        // Half an answer could look like a whole one, for example a plan without its last step.
        if whole { Ok(true) } else { Err("it broke off in the middle".into()) }
    };
    match read() {
        Ok(true) => {}
        Ok(false) => return None,
        Err(e) => return Some(Err(e)),
    }
    // Some local models think out loud first.
    said.text = said.text.rsplit("</think>").next().unwrap_or_default().trim().into();
    said.calls = calls.into_iter().map(|(name, values)| (name, if values.trim().is_empty() { json!({}) } else { serde_json::from_str(&values).unwrap_or_default() })).collect();
    Some(Ok(said))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model that gives this answer to the first call. Then it waits until the line is closed.
    fn mock(answer: String) -> (ModelConfig, mpsc::Receiver<()>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let (tx, closed) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut some = [0; 4096];
            assert!(s.read(&mut some).unwrap() > 0);
            std::io::Write::write_all(&mut s, answer.as_bytes()).unwrap();
            // Signs of life, as our own server gives them. They fail when the other side is gone.
            while std::io::Write::write_all(&mut s, b":\n\n").is_ok() {
                std::thread::sleep(Duration::from_millis(5));
            }
            tx.send(()).unwrap();
        });
        (ModelConfig { name: "Mock".into(), url, model: "m".into(), key: None }, closed)
    }

    const PIECES: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";

    #[test]
    fn a_model_that_is_too_slow_or_not_needed_any_more_is_stopped() {
        let (m, closed) = mock(PIECES.into());
        let e = m.ask_within(Duration::ZERO, &[], &[], false, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(e, "Mock needed more than 3 minutes, so I stopped it.");
        closed.recv().unwrap(); // the model sees that nobody waits
        let (m, closed) = mock(PIECES.into());
        assert_eq!(m.ask(&[], &[], false, &AtomicBool::new(true)).unwrap_err(), "stopped");
        closed.recv().unwrap();
    }

    #[test]
    fn an_answer_comes_in_pieces_or_in_one() {
        let ask = |answer: String| mock(answer).0.ask(&[], &[], false, &AtomicBool::new(false));
        let whole = |status: &str, body: &str| ask(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len()));
        let text = |t: &str| Ok(Said { text: t.into(), ..Said::default() });
        assert_eq!(whole("200 OK", "{\"choices\":[{\"message\":{\"content\":\"<think>x</think>A\"}}]}"), text("A"));
        let calls = concat!(
            ": wait\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"pay\",\"arguments\":\"{\\\"item\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"tea\\\"}\"}}]}}]}\n\n",
            "data: {\"cut\":true,\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"name\":\"list_files\",\"arguments\":\"\"}}]}}]}\n\ndata: [DONE]\n\n",
        );
        let said = Said { text: String::new(), calls: vec![("pay".into(), json!({"item": "tea"})), ("list_files".into(), json!({}))], cut: true };
        assert_eq!(ask(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{calls}", calls.len())), Ok(said));
        assert_eq!(whole("503 Service Unavailable", "{\"error\":{\"message\":\"it is damaged\"}}"), Err("Mock did not answer: it is damaged".into()));
        for part in ["", "data: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\n\n"] {
            let broken = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{part}", part.len());
            assert_eq!(ask(broken), Err("Mock did not answer: it broke off in the middle".into()));
        }
        assert!(whole("500 Oh", "no").unwrap_err().contains("500"));
    }

    #[test]
    fn only_safe_addresses_and_no_key_in_logs() {
        let m = |url: &str, key: Option<&str>| ModelConfig { name: "M".into(), url: url.into(), model: "m".into(), key: key.map(Into::into) };
        assert!(m("http://127.0.0.1:11434", None).check().is_ok());
        assert!(m("https://api.example.com", Some("k")).check().is_ok());
        for (url, key) in [
            ("https://api.example.com", None),
            ("https://api.example.com", Some(" ")),
            ("http://api.example.com", Some("k")),
            ("http://127.0.0.1.evil.com", None),
            ("http://localhost@evil.com", None),
            ("http://127.0.0.1:80@evil.com", None),
        ] {
            assert!(m(url, key).check().is_err(), "{url}");
        }
        let named = |model: &str| ModelConfig { model: model.into(), ..m("http://127.0.0.1:11434", None) };
        assert!(named("llama3.2:3b").is_local());
        assert!(!named("gpt-oss:120b-cloud").is_local() && !named("glm-4.6:cloud").is_local(), "these run on Ollama's servers");
        assert!(!format!("{:?}", m("https://a", Some("hush"))).contains("hush"));
    }
}
