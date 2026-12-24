//! Finds sources through Wikipedia's public interface.
use crate::WRONG_PERMIT;
use policy_engine::{Action, Permit};
use serde_json::Value;
use std::time::Duration;

pub const SITE: &str = "Wikipedia";

#[derive(Debug, Clone)]
pub struct Source {
    pub title: String,
    pub url: String,
    /// The opening part of the article.
    pub text: String,
}

/// Best matches first.
pub fn search(permit: &Permit) -> Result<Vec<Source>, String> {
    let query = match permit.action() {
        Action::Search { site, query } if site == SITE => query,
        _ => return Err(WRONG_PERMIT.into()),
    };
    let http = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("MascotPrototype/0.1")
        .http_status_as_error(false);
    #[cfg(windows)] // the appliance has no network yet
    let http = http.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build());
    let http: ureq::Agent = http.build().into();
    let address = std::env::var("MASCOT_WIKI").unwrap_or_else(|_| "https://en.wikipedia.org/w/api.php".into());
    let ask = || {
        http.get(&address)
            .query_pairs([
                ("action", "query"), ("format", "json"), ("generator", "search"), ("gsrlimit", "4"), ("gsrsearch", query),
                ("prop", "extracts|info"), ("inprop", "url"), ("exintro", "1"), ("explaintext", "1"), ("exlimit", "max"),
            ])
            .call()
            .map_err(|e| format!("I could not reach Wikipedia: {e}"))
    };
    let mut reply = ask()?;
    for _ in 0..3 {
        if !matches!(reply.status().as_u16(), 429 | 503) {
            break;
        }
        // Wikipedia is busy and says how long to wait.
        let wait = reply.headers().get("retry-after").and_then(|w| w.to_str().ok()?.parse().ok()).unwrap_or(4);
        std::thread::sleep(Duration::from_secs(wait.min(15)));
        reply = ask()?;
    }
    match reply.status().as_u16() {
        200 => {}
        429 | 503 => return Err("Wikipedia is busy and asked me to wait. Please try again in a minute.".into()),
        code => return Err(format!("Wikipedia said no (code {code}).")),
    }
    let v: Value = reply.body_mut().read_json().map_err(|e| format!("Wikipedia sent something I can't read: {e}"))?;
    let mut pages: Vec<&Value> = v["query"]["pages"].as_object().into_iter().flat_map(|p| p.values()).collect();
    pages.sort_by_key(|p| p["index"].as_i64());
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let sources = pages.iter().map(|p| Source { title: text(&p["title"]), url: text(&p["fullurl"]), text: text(&p["extract"]) });
    Ok(sources.filter(|s| !s.text.is_empty() && s.url.starts_with("https://")).collect())
}
