//! Drives a Chrome window of the agent's own. It has a separate profile, so the user's own
//! tabs, logins and history are not in reach. Chrome is controlled over a private pipe, not a
//! network port, so other programs cannot take it over.
use crate::WRONG_PERMIT;
use policy_engine::{Action, Permit, web_place};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use storage::{Label, set_label};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use worker_adapters::process::{Job, SPAWN};

/// Chrome, or Edge, which works the same way.
pub fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MASCOT_CHROME") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let roots: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).collect();
    ["Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe"]
        .iter()
        .flat_map(|exe| roots.iter().map(move |r| Path::new(r).join(exe)))
        .find(|p| p.is_file())
}

/// Finds things on a page by the words people see.
const HELPERS: &str = r##"
const vis = e => { const r = e.getBoundingClientRect(), s = getComputedStyle(e); return r.width > 0 && r.height > 0 && s.visibility !== 'hidden'; };
const clean = t => (t || '').replace(/\s+/g, ' ').trim();
const isField = e => e.matches('textarea, select, [contenteditable=""], [contenteditable=true], input:not([type=submit]):not([type=button]):not([type=image]):not([type=reset]):not([type=checkbox]):not([type=radio])');
const label = e => clean(e.getAttribute('aria-label') || e.labels?.[0]?.innerText || e.placeholder || (isField(e) ? '' : e.innerText || e.value) || e.title || e.alt || e.name || e.id).slice(0, 80);
const all = [...document.querySelectorAll('a[href], button, input:not([type=hidden]), textarea, select, [role=button], [role=link], [contenteditable=""], [contenteditable=true], summary')].filter(vis);
const find = (want, field) => {
  const w = clean(want).toLowerCase(), c = all.filter(e => isField(e) === field);
  return c.find(e => label(e).toLowerCase() === w) || c.find(e => label(e).toLowerCase().includes(w));
};
const link = e => e.tagName === 'A' && /^https?:/.test(e.href) && e.href.split('#')[0] !== location.href.split('#')[0] ? e.href : null;
const value = e => e.type === 'password' ? (e.value ? '(hidden)' : '') : clean(e.isContentEditable ? e.innerText : e.value);
const fields = all.filter(isField);
"##;

/// What a target on the page is.
#[derive(Debug, Deserialize)]
pub struct Target {
    pub label: String,
    /// Set for a plain link to another page.
    pub link: Option<String>,
    pub password: bool,
    /// Payment card fields, which the agent never fills.
    pub card: bool,
    /// Set for the button of a one-box search form.
    pub search: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Page {
    pub title: String,
    pub url: String,
    pub text: String,
    /// Label and content.
    pub fields: Vec<(String, String)>,
    pub buttons: Vec<String>,
    pub links: Vec<String>,
    /// A "prove you are human" check is on the page.
    pub robot_check: bool,
}

/// "https://a.com/b" gives "a.com".
pub fn site(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |r| r.1);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_lowercase()
}

impl Page {
    pub fn site(&self) -> String {
        site(&self.url)
    }

    /// For the planning model. An online one gets `known`, what the user already shared, and then
    /// field values that are not in there stay hidden.
    pub fn describe(&self, known: Option<&str>) -> String {
        let quote = |v: &[String]| v.iter().map(|b| format!("\"{b}\"")).collect::<Vec<_>>().join(", ");
        let field = |(l, v): &(String, String)| match known {
            _ if v.is_empty() => format!("\"{l}\" is empty"),
            Some(k) if !k.contains(v) => format!("\"{l}\" is filled in"),
            _ => format!("\"{l}\" holds \"{v}\""),
        };
        format!(
            "Title: {}\nAddress: {}\nFields: {}\nButtons: {}\nLinks: {}\nText: {}",
            self.title,
            self.url,
            self.fields.iter().map(field).collect::<Vec<_>>().join(", "),
            quote(&self.buttons),
            quote(&self.links),
            self.text
        )
    }

    pub fn filled(&self) -> Vec<String> {
        self.fields.iter().filter(|(_, v)| !v.is_empty()).map(|(l, v)| format!("{l}: {v}")).collect()
    }
}

pub struct Chrome {
    to: PipeWriter,
    from: mpsc::Receiver<Value>,
    next: u64,
    session: Option<String>,
    /// The user agreed to a page on this computer or network.
    local_ok: bool,
    _job: Job, // closes Chrome when the agent ends
}

impl Chrome {
    pub fn open(profile: &Path, headless: bool, stop: &AtomicBool) -> Result<Chrome, String> {
        let exe = find().ok_or("Chrome is not installed on this computer.")?;
        std::fs::create_dir_all(profile).map_err(|e| format!("I can't make Chrome's folder: {e}"))?;
        set_label(profile, Label::Normal)?; // Chrome's own boxed-in parts must be able to read it
        let job = Job::new()?;
        let (to, from) = {
            let _one_at_a_time = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
            let pipes = || Ok((std::io::pipe()?, std::io::pipe()?));
            let ((chrome_reads, to), (from, chrome_writes)) = pipes().map_err(|e: std::io::Error| e.to_string())?;
            for h in [chrome_reads.as_raw_handle(), chrome_writes.as_raw_handle()] {
                // SAFETY: the handle is open.
                unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
            }
            let handles = format!("{},{}", chrome_reads.as_raw_handle() as usize, chrome_writes.as_raw_handle() as usize);
            let mut cmd = Command::new(exe);
            cmd.arg("--remote-debugging-pipe").arg(format!("--remote-debugging-io-pipes={handles}"));
            cmd.arg(format!("--user-data-dir={}", profile.display()));
            cmd.args(["--no-first-run", "--no-default-browser-check", "--disable-sync"]);
            if headless {
                cmd.arg("--headless=new");
            }
            cmd.arg("about:blank").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let child = cmd.spawn().map_err(|e| format!("Chrome did not start: {e}"))?;
            job.add(&child)?;
            (to, from)
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(from);
            let mut raw = vec![];
            while matches!(r.read_until(0, &mut raw), Ok(n) if n > 0) {
                raw.pop();
                if let Ok(v) = serde_json::from_slice(&raw)
                    && tx.send(v).is_err()
                {
                    break;
                }
                raw.clear();
            }
        });
        let mut c = Chrome { to, from: rx, next: 0, session: None, local_ok: false, _job: job };
        let t0 = Instant::now();
        let id = loop {
            let all = c.call("Target.getTargets", json!({}), stop)?;
            let page = all["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page").map(|t| t["targetId"].clone());
            if let Some(id) = page {
                break id;
            }
            if t0.elapsed() > Duration::from_secs(20) {
                return Err("Chrome started but did not open a window.".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let s = c.call("Target.attachToTarget", json!({"targetId": id, "flatten": true}), stop)?;
        c.session = s["sessionId"].as_str().map(Into::into);
        c.call("Page.enable", json!({}), stop)?;
        Ok(c)
    }

    fn send(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.next += 1;
        let mut m = json!({"id": self.next, "method": method, "params": params});
        if let Some(s) = &self.session {
            m["sessionId"] = json!(s);
        }
        let mut raw = m.to_string().into_bytes();
        raw.push(0);
        self.to.write_all(&raw).map_err(|_| "The Chrome window was closed.")?;
        Ok(self.next)
    }

    fn call(&mut self, method: &str, params: Value, stop: &AtomicBool) -> Result<Value, String> {
        let id = self.send(method, params)?;
        let t0 = Instant::now();
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            if t0.elapsed() > Duration::from_secs(40) {
                return Err("Chrome did not answer for 40 seconds.".into());
            }
            match self.from.recv_timeout(Duration::from_millis(40)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("The Chrome window was closed.".into()),
                Ok(v) if v["id"] == id => {
                    return match v["error"]["message"].as_str() {
                        Some(e) => Err(format!("Chrome: {e}")),
                        None => Ok(v["result"].clone()),
                    };
                }
                // A page's pop-up question would block everything. The answer is always "cancel".
                Ok(v) if v["method"] == "Page.javascriptDialogOpening" => {
                    self.send("Page.handleJavaScriptDialog", json!({"accept": false}))?;
                }
                Ok(_) => {}
            }
        }
    }

    /// Runs our own script beside the page, where the page's scripts cannot change it.
    fn script(&mut self, code: &str, stop: &AtomicBool) -> Result<Value, String> {
        let tree = self.call("Page.getFrameTree", json!({}), stop)?;
        let frame = &tree["frameTree"]["frame"]["id"];
        let world = self.call("Page.createIsolatedWorld", json!({"frameId": frame, "worldName": "mascot"}), stop)?;
        let code = format!("(() => {{ {HELPERS} {code} }})()");
        let args = json!({"expression": code, "contextId": world["executionContextId"], "returnByValue": true});
        let r = self.call("Runtime.evaluate", args, stop)?;
        if r["exceptionDetails"].is_object() {
            return Err(format!("The page did not let me look at it: {}", r["exceptionDetails"]["exception"]["description"]));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Waits until the page is ready, then checks where we really are.
    fn settle(&mut self, stop: &AtomicBool) -> Result<(), String> {
        let t0 = Instant::now();
        loop {
            // Errors are normal while one page replaces another.
            let state = self.script("return document.readyState;", stop);
            if matches!(&state, Ok(s) if s == "complete") || t0.elapsed() > Duration::from_secs(20) {
                break;
            }
            if matches!(&state, Err(e) if e == "stopped" || e.contains("closed")) {
                state?;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        let url = self.script("return location.href;", stop)?.as_str().unwrap_or("").to_string();
        if !self.local_ok && web_place(&url) == Ok(true) {
            self.call("Page.navigate", json!({"url": "about:blank"}), stop)?;
            return Err(format!("The page sent me to {url}, which is on this computer or your home network. I left."));
        }
        Ok(())
    }

    pub fn go(&mut self, permit: &Permit, stop: &AtomicBool) -> Result<(), String> {
        let url = match permit.action() {
            Action::ReadWeb { url, .. } => url.clone(),
            Action::Search { site, query } if site == "DuckDuckGo" => format!("https://duckduckgo.com/?q={}", encode(query)),
            _ => return Err(WRONG_PERMIT.into()),
        };
        self.local_ok = web_place(&url) == Ok(true);
        let r = self.call("Page.navigate", json!({"url": url}), stop)?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(format!("Chrome could not open {url}: {e}"));
        }
        self.settle(stop)
    }

    pub fn page(&mut self, stop: &AtomicBool) -> Result<Page, String> {
        let v = self.script(
            r#"const names = a => [...new Set(a.map(label).filter(Boolean))];
            const human = [...document.querySelectorAll('iframe')].filter(vis).some(f => /recaptcha\/api2\/bframe|hcaptcha\.com|challenges\.cloudflare\.com/.test(f.src));
            return {
              title: document.title, url: location.href, text: clean(document.body?.innerText).slice(0, 6000),
              fields: fields.map(e => [label(e), value(e)]).filter(f => f[0]).slice(0, 40),
              buttons: names(all.filter(e => !isField(e) && !link(e))).slice(0, 60),
              links: names(all.filter(e => !isField(e) && link(e))).slice(0, 80),
              robot_check: human || /^just a moment/i.test(document.title),
            };"#,
            stop,
        )?;
        serde_json::from_value(v).map_err(|e| format!("I can't read this page: {e}"))
    }

    /// `field` picks between text boxes and things to press.
    pub fn look_up(&mut self, target: &str, field: bool, stop: &AtomicBool) -> Result<Target, String> {
        let v = self.script(
            &format!(
                r#"const e = find({}, {field}); if (!e) return null;
                const boxes = e.form ? [...e.form.elements].filter(isField) : [];
                return {{
                  label: label(e), link: link(e), password: e.type === 'password',
                  card: /^cc-/.test(e.autocomplete || '') || /card.?(number|no)|cvv|cvc/i.test(label(e) + ' ' + e.name),
                  search: !{field} && e.form?.method === 'get' && boxes.length === 1 ? value(boxes[0]) : null,
                }};"#,
                json!(target)
            ),
            stop,
        )?;
        if v.is_null() {
            let what = if field { "text box" } else { "button or link" };
            return Err(format!("I can't find a {what} called \"{target}\" on this page."));
        }
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    pub fn type_in(&mut self, permit: &Permit, stop: &AtomicBool) -> Result<(), String> {
        let Action::TypeInPage { field, text, .. } = permit.action() else { return Err(WRONG_PERMIT.into()) };
        let t = self.look_up(field, true, stop)?;
        if t.password || t.card {
            return Err(format!("\"{}\" wants a password or card number. I never type those. Please do it yourself in the Chrome window.", t.label));
        }
        let ok = self.script(
            &format!(
                r#"const e = find({}, true), text = {}; if (!e || e.type === 'password') return false;
                e.focus();
                if (e.tagName === 'SELECT') {{
                  const o = [...e.options].find(o => clean(o.text).toLowerCase() === text.toLowerCase()); if (!o) return false; e.value = o.value;
                }} else if (e.isContentEditable) e.innerText = text; else e.value = text;
                e.dispatchEvent(new Event('input', {{bubbles: true}})); e.dispatchEvent(new Event('change', {{bubbles: true}}));
                return true;"#,
                json!(field),
                json!(text)
            ),
            stop,
        )?;
        if ok == true { Ok(()) } else { Err(format!("\"{field}\" does not take \"{text}\".")) }
    }

    /// Presses the button the user agreed to, or a search button.
    pub fn press(&mut self, permit: &Permit, target: &str, stop: &AtomicBool) -> Result<(), String> {
        let label = match permit.action() {
            Action::PressButton { label, .. } => label.clone(),
            Action::Search { .. } => self.look_up(target, false, stop)?.label,
            _ => return Err(WRONG_PERMIT.into()),
        };
        // The page may have changed since the user looked, so the label must still match exactly.
        let pressed = self.script(
            &format!(
                r#"const e = all.find(e => !isField(e) && label(e) === {}); if (!e) return false;
                if (e.form) e.form.target = '_self'; if (e.target) e.target = '_self'; e.click(); return true;"#,
                json!(label)
            ),
            stop,
        )?;
        if pressed != true {
            return Err(format!("The button \"{label}\" is gone. The page changed."));
        }
        std::thread::sleep(Duration::from_millis(400));
        self.settle(stop)
    }
}

/// For the search address.
fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_online_model_sees_only_field_values_the_user_already_shared() {
        let page = Page {
            title: "T".into(),
            url: "https://example.com".into(),
            text: String::new(),
            fields: vec![("Name".into(), "Asha".into()), ("Address".into(), "7 Test Street".into())],
            buttons: vec![],
            links: vec![],
            robot_check: false,
        };
        assert!(page.describe(None).contains("7 Test Street"));
        let shown = page.describe(Some("Goal: sign up as Asha"));
        assert!(shown.contains("\"Name\" holds \"Asha\"") && shown.contains("\"Address\" is filled in"), "{shown}");
        assert!(!shown.contains("7 Test"));
    }
}
