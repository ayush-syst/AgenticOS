use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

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

fn agent(connect: Duration, answer: Duration) -> ureq::Agent {
    let http = ureq::Agent::config_builder().timeout_connect(Some(connect)).timeout_global(Some(answer)).max_redirects(0);
    #[cfg(windows)] // the appliance has no network yet
    let http = http.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build());
    http.build().into()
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
        // No Ollama shows at once, because nothing accepts the call. A busy one gets time to answer.
        let ask = agent(Duration::from_millis(700), Duration::from_secs(5));
        let tags: Value = ask.get(format!("{url}/api/tags")).call().ok()?.body_mut().read_json().ok()?;
        tags["models"].as_array()?.iter().filter(|m| m["remote_host"].is_null() && m["remote_model"].is_null()).find_map(|m| {
            let model = m["name"].as_str()?.to_string();
            let found = ModelConfig { name: format!("{model} on this computer"), url: url.clone(), model, key: None };
            found.is_local().then_some(found)
        })
    }

    /// One question, one answer. `as_json` asks the model for a JSON object.
    pub fn ask(&self, rules: &str, text: &str, as_json: bool, stop: &AtomicBool) -> Result<String, String> {
        self.check()?;
        let mut body = json!({
            "model": self.model,
            "messages": [{"role": "system", "content": rules}, {"role": "user", "content": text}],
            "temperature": 0,
            "stream": false,
        });
        if as_json {
            body["response_format"] = json!({"type": "json_object"});
        }
        let url = format!("{}/v1/chat/completions", self.url.trim_end_matches('/'));
        let key = self.key.clone();
        let (tx, rx) = mpsc::channel();
        // On its own thread, so "stop" does not wait for a slow model.
        std::thread::spawn(move || {
            let limit = Duration::from_secs(180);
            let mut req = agent(limit, limit).post(url);
            if let Some(k) = key {
                req = req.header("Authorization", format!("Bearer {}", k.trim()));
            }
            let answer = req.send_json(body).and_then(|mut r| r.body_mut().read_json::<Value>());
            let _ = tx.send(answer.map_err(|e| e.to_string()));
        });
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err(format!("{} stopped answering.", self.name)),
                Ok(Err(e)) => return Err(format!("{} did not answer: {e}", self.name)),
                Ok(Ok(v)) => {
                    let said = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim();
                    // Some local models think out loud first.
                    let said = said.rsplit("</think>").next().unwrap_or("").trim();
                    return if said.is_empty() { Err(format!("{} gave an empty answer.", self.name)) } else { Ok(said.into()) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
