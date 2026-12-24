//! Finds sources through Wikipedia's public interface.
use crate::{WRONG_PERMIT, os};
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
    let http = worker_adapters::web::agent(http)?;
    let address = std::env::var("MASCOT_WIKI").unwrap_or_else(|_| "https://en.wikipedia.org/w/api.php".into());
    let ask = || {
        http.get(&address)
            .query_pairs([
                ("action", "query"), ("format", "json"), ("generator", "search"), ("gsrlimit", "4"), ("gsrsearch", query),
                ("prop", "extracts|info"), ("inprop", "url"), ("exintro", "1"), ("explaintext", "1"), ("exlimit", "max"),
            ])
            .call()
            .map_err(|e| if os::online() { format!("I could not reach Wikipedia: {e}") } else { "This computer has no internet connection now.".into() })
    };
    let mut tries = 0;
    let v: Value = loop {
        let mut reply = ask()?;
        let why = match reply.status().as_u16() {
            200 => {
                let v: Value = reply.body_mut().read_json().map_err(|e| format!("Wikipedia sent something I can't read: {e}"))?;
                // An error can look like a success. It must not become "nothing found".
                let Some(why) = v["error"]["info"].as_str() else { break v };
                format!("Wikipedia could not search: {why} Please try again in a minute.")
            }
            429 | 503 => "Wikipedia is busy and asked me to wait. Please try again in a minute.".into(),
            code => return Err(format!("Wikipedia said no (code {code}).")),
        };
        tries += 1;
        if tries == 4 {
            return Err(why);
        }
        // It may say how long to wait.
        let wait = reply.headers().get("retry-after").and_then(|w| w.to_str().ok()?.parse().ok()).unwrap_or(4);
        std::thread::sleep(Duration::from_secs(wait.min(15)));
    };
    let mut pages: Vec<&Value> = v["query"]["pages"].as_object().into_iter().flat_map(|p| p.values()).collect();
    pages.sort_by_key(|p| p["index"].as_i64());
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let sources = pages.iter().map(|p| Source { title: text(&p["title"]), url: text(&p["fullurl"]), text: text(&p["extract"]) });
    Ok(sources.filter(|s| !s.text.is_empty() && s.url.starts_with("https://")).collect())
}
