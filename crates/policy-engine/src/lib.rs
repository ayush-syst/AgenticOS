//! Decides what the agent may do. No AI has a say in here.
//!
//! Every tool takes a [`Permit`], and only this crate can make one. So a tool cannot run
//! unless the rules allowed that exact action, or the user said yes to that exact action.
//!
//! ```compile_fail
//! // Making a permit by hand does not compile.
//! let forged = policy_engine::Permit(policy_engine::Action::SystemInfo, true);
//! ```
mod paths;
pub mod privacy;
mod spend;

pub use paths::resolve;
pub use spend::{Limits, Payment, Spent, check_spend, rupees};

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Coding workers. They write code and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Worker {
    Claude,
    Codex,
}

impl Worker {
    pub fn name(self) -> &'static str {
        match self {
            Worker::Claude => "Claude Code",
            Worker::Codex => "Codex",
        }
    }
    /// The company that receives the text.
    pub fn company(self) -> &'static str {
        match self {
            Worker::Claude => "Anthropic",
            Worker::Codex => "OpenAI",
        }
    }
}

/// Who picked a web address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickedBy {
    User,
    /// It is a link on the open page, or a page of the same website.
    Page,
    /// An AI wrote it. A hostile page may have told it to.
    Model,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    ReadFile { path: PathBuf },
    ListFolder { path: PathBuf },
    /// `replace` is filled in by the policy: true only after the user agreed to lose the old file.
    WriteFile { path: PathBuf, replace: bool },
    DeleteFile { path: PathBuf },
    /// An AI worker changes files in `folder`, and the project's own tests then run.
    RunWorker { worker: Worker, folder: PathBuf, job: String },
    OpenApp { app: String },
    ReadWeb { url: String, from: PickedBy },
    /// Sends `query` to a public search service.
    Search { site: String, query: String },
    TypeInPage { site: String, field: String, text: String },
    /// Pressing a button that may send something.
    PressButton { site: String, label: String, filled: Vec<String> },
    ShareData { provider: String, purpose: String, text: String },
    SendMessage { to: String, text: String },
    Publish { place: String, text: String },
    Pay(Payment),
    SystemInfo,
}

impl Action {
    /// The name skills use to declare what they need.
    pub fn kind(&self) -> &'static str {
        match self {
            Action::ReadFile { .. } | Action::ListFolder { .. } => "read files",
            Action::WriteFile { .. } => "write files",
            Action::DeleteFile { .. } => "delete files",
            Action::RunWorker { .. } => "run a coding worker",
            Action::OpenApp { .. } => "open apps",
            Action::ReadWeb { .. } | Action::Search { .. } => "read web pages",
            Action::TypeInPage { .. } | Action::PressButton { .. } => "use web pages",
            Action::ShareData { .. } => "share data with an AI",
            Action::SendMessage { .. } => "send messages",
            Action::Publish { .. } => "publish",
            Action::Pay(_) => "pay",
            Action::SystemInfo => "read system info",
        }
    }
}

/// Proof that one exact action was allowed. Tools read what to do from here.
#[derive(Debug)]
pub struct Permit(Action, bool);

impl Permit {
    pub fn action(&self) -> &Action {
        &self.0
    }

    /// True after a question to the user, false when the rules were enough.
    pub fn was_asked(&self) -> bool {
        self.1
    }
}

/// Stands for the user's own "yes". Make one only where that answer arrives.
pub struct Approval(());

impl Approval {
    pub fn from_user() -> Approval {
        Approval(())
    }
}

/// What "always allow" would add to the rules.
#[derive(Debug, Clone, PartialEq)]
enum Remember {
    Folder(PathBuf),
    App(String),
    Provider(String),
    Merchant(String),
}

/// A question for the user. Turning it into a [`Permit`] uses it up.
#[derive(Debug)]
pub struct Ask {
    pub title: String,
    pub detail: String,
    /// Label of the "always" button. `None` for anything dangerous.
    pub always: Option<String>,
    remember: Option<Remember>,
    action: Action,
}

impl Ask {
    pub fn approve(self, _yes: Approval) -> Permit {
        Permit(self.action, true)
    }
}

#[derive(Debug)]
pub enum Verdict {
    Allow(Permit),
    Ask(Ask),
    Deny(String),
}

/// The user's rules. Only the user's own clicks change them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Policy {
    pub folders: BTreeSet<PathBuf>,
    pub apps: BTreeSet<String>,
    /// AI services that may see the text of a task.
    pub providers: BTreeSet<String>,
    pub limits: Limits,
    /// Places the agent must never touch. Set at start, not saved.
    #[serde(skip)]
    pub off_limits: Vec<PathBuf>,
}

impl Policy {
    pub fn check(&self, action: Action) -> Verdict {
        match action {
            Action::ReadFile { path } => {
                self.in_folder(path, "Read a file outside your approved folders?", |path| Action::ReadFile { path })
            }
            Action::ListFolder { path } => {
                self.in_folder(path, "Look inside a folder that is not approved yet?", |path| Action::ListFolder { path })
            }
            Action::WriteFile { path, .. } => match self.place(&path) {
                Ok((path, _)) if path.is_dir() => Verdict::Deny(format!("{} is a folder, not a file.", path.display())),
                Ok((path, _)) if path.exists() => {
                    let detail = format!("{}\nThe old content will be lost.", path.display());
                    ask("Replace this file?", detail, None, Action::WriteFile { path, replace: true })
                }
                _ => self.in_folder(path, "Save a file outside your approved folders?", |path| Action::WriteFile { path, replace: false }),
            },
            Action::DeleteFile { path } => match self.place(&path) {
                Err(why) => Verdict::Deny(why),
                Ok((path, _)) if self.folders.iter().any(|f| f.starts_with(&path)) => {
                    Verdict::Deny(format!("{} is one of your approved folders. I will not delete a whole approved folder.", path.display()))
                }
                Ok((path, _)) if self.off_limits.iter().any(|o| o.starts_with(&path)) => {
                    Verdict::Deny(format!("{} holds things that belong to the system, to another program or to me. I will not delete it.", path.display()))
                }
                Ok((path, _)) => {
                    let what = if path.is_dir() { "Delete this whole folder?" } else { "Delete this file?" };
                    ask(what, format!("{}\nIt goes to the Recycle Bin.", path.display()), None, Action::DeleteFile { path })
                }
            },
            Action::RunWorker { worker, folder, job } => {
                let found = privacy::find(&job, &[]);
                if let Some(s) = found.iter().find(|f| f.secret) {
                    return Verdict::Deny(format!("This contains a {}. I never send that to {}.", s.kind, worker.name()));
                }
                let folder = match self.place(&folder) {
                    Err(why) => return Verdict::Deny(why),
                    Ok((f, _)) if !self.can_approve(&f) => {
                        return Verdict::Deny(format!("{} is too big a place for a coding worker. Pick a smaller folder.", f.display()));
                    }
                    Ok((f, _)) => f,
                };
                let (name, company) = (worker.name(), worker.company());
                let private = if found.is_empty() { String::new() } else { format!(" They include private data: {}.", privacy::list(&found)) };
                let detail = format!(
                    "Folder: {}\nJob: {job}\n\n{name} can read, make and change files in this folder. \
                     Your words and those files go to {company}.{private}\n\
                     Then the project's own tests run on this computer. That is new code nobody has checked. \
                     It runs on a copy and cannot change your files, but it can read them and use the internet.",
                    folder.display()
                );
                ask(&format!("Let {name} work in this folder?"), detail, None, Action::RunWorker { worker, folder, job })
            }
            Action::OpenApp { app } => {
                let app = app.trim().to_lowercase();
                if self.apps.contains(&app) {
                    return allow(Action::OpenApp { app });
                }
                let always = Some(Remember::App(app.clone()));
                ask(&format!("Open {app}?"), "I have not opened this app before.".into(), always, Action::OpenApp { app })
            }
            Action::ReadWeb { url, from } => match web_place(&url) {
                Err(why) => Verdict::Deny(why),
                // An address can carry data out, for example "evil.com/?mail=...".
                Ok(false) if from != PickedBy::User && !privacy::find(&url.replace("%40", "@").replace("%20", " "), &[]).is_empty() => {
                    Verdict::Deny(format!("{url} has private data inside the address, and you did not ask for it."))
                }
                Ok(false) if from == PickedBy::Model => ask(
                    "Open an address that the AI wrote?",
                    format!("{url}\nIt leads to another website. Say no if the address holds something private."),
                    None,
                    Action::ReadWeb { url, from },
                ),
                Ok(false) => allow(Action::ReadWeb { url, from }),
                Ok(true) if from == PickedBy::User => ask(
                    "Open a page on this computer or your home network?",
                    format!("{url}\nThis is not a normal website."),
                    None,
                    Action::ReadWeb { url, from },
                ),
                Ok(true) => Verdict::Deny(format!("{url} is on this computer or your home network, and you did not ask for it.")),
            },
            Action::Search { site, query } => {
                let found = privacy::find(&query, &[]);
                if let Some(s) = found.iter().find(|f| f.secret) {
                    return Verdict::Deny(format!("This contains a {}. I never send that to a website.", s.kind));
                }
                if found.is_empty() {
                    return allow(Action::Search { site, query });
                }
                let detail = format!("I found: {}.\nIt leaves this computer and goes to {site}:\n\n{query}", privacy::list(&found));
                ask(&format!("Send private data to {site}?"), detail, None, Action::Search { site, query })
            }
            Action::TypeInPage { site, field, text } => {
                let found = privacy::find(&text, &[]);
                if let Some(s) = found.iter().find(|f| f.secret) {
                    return Verdict::Deny(format!("I will not type a {} into a web page.", s.kind));
                }
                let a = Action::TypeInPage { site: site.clone(), field: field.clone(), text: text.clone() };
                if found.is_empty() {
                    return allow(a);
                }
                let kinds = privacy::list(&found);
                ask(&format!("Type your {kinds} into {site}?"), format!("Field: {field}\nText: {text}"), None, a)
            }
            Action::PressButton { site, label, filled } => {
                let mut detail = format!("Website: {site}\nButton: {label}");
                if !filled.is_empty() {
                    detail += &format!("\nFilled in: {}", filled.join(", "));
                }
                detail += "\nThis may send something. It may not be possible to undo it.";
                ask(&format!("Press \"{label}\" on {site}?"), detail, None, Action::PressButton { site, label, filled })
            }
            // The caller knows the user's private notes, so it uses `check_share`.
            Action::ShareData { provider, purpose, text } => self.check_share(provider, purpose, text, &[]),
            Action::SendMessage { to, text } => {
                ask(&format!("Send this message to {to}?"), text.clone(), None, Action::SendMessage { to, text })
            }
            Action::Publish { place, text } => ask(
                &format!("Publish this on {place}?"),
                format!("{text}\n\nOther people will be able to see it."),
                None,
                Action::Publish { place, text },
            ),
            Action::Pay(p) => {
                let known = self.limits.merchants.contains(&p.merchant.to_lowercase());
                if known && p.amount <= self.limits.ask_above {
                    return allow(Action::Pay(p));
                }
                let mut detail = format!("Shop: {}\nItem: {}\nWhy: {}\nTEST money only.", p.merchant, p.item, p.why);
                if !known {
                    detail += "\nYou have not paid this shop before.";
                }
                let always = (!known).then(|| Remember::Merchant(p.merchant.to_lowercase()));
                ask(&format!("Pay {} to {}?", rupees(p.amount), p.merchant), detail, always, Action::Pay(p))
            }
            Action::SystemInfo => allow(Action::SystemInfo),
        }
    }

    /// `private` is what the user marked private in memory.
    pub fn check_share(&self, provider: String, purpose: String, text: String, private: &[String]) -> Verdict {
        let found = privacy::find(&text, private);
        if let Some(s) = found.iter().find(|f| f.secret) {
            return Verdict::Deny(format!("This contains a {}. I never send that to an AI.", s.kind));
        }
        let known = self.providers.contains(&provider);
        let a = Action::ShareData { provider: provider.clone(), purpose: purpose.clone(), text: text.clone() };
        if found.is_empty() && known {
            return allow(a);
        }
        if found.is_empty() {
            return ask(
                &format!("Let {provider} see this?"),
                format!("Why: {purpose}\nIt leaves this computer and goes to {provider}:\n\n{text}"),
                Some(Remember::Provider(provider)),
                a,
            );
        }
        let kinds = privacy::list(&found);
        ask(
            &format!("Send private data to {provider}?"),
            format!("I found: {kinds}.\nWhy: {purpose}\nIt leaves this computer and goes to {provider}:\n\n{text}"),
            None,
            a,
        )
    }

    /// Adds what the user just chose to always allow.
    pub fn remember(&mut self, q: &Ask) {
        match q.remember.clone() {
            Some(Remember::Folder(f)) => drop(self.folders.insert(f)),
            Some(Remember::App(a)) => drop(self.apps.insert(a)),
            Some(Remember::Provider(p)) => drop(self.providers.insert(p)),
            Some(Remember::Merchant(m)) => drop(self.limits.merchants.insert(m)),
            None => {}
        }
    }

    fn in_folder(&self, path: PathBuf, title: &str, make: impl Fn(PathBuf) -> Action) -> Verdict {
        match self.place(&path) {
            Err(why) => Verdict::Deny(why),
            Ok((path, true)) => allow(make(path)),
            Ok((path, false)) => {
                let folder = if path.is_dir() { path.clone() } else { path.parent().unwrap_or(&path).to_path_buf() };
                let always = self.can_approve(&folder).then_some(Remember::Folder(folder));
                ask(title, path.display().to_string(), always, make(path))
            }
        }
    }

    /// The real location, and whether it is in an approved folder.
    fn place(&self, path: &Path) -> Result<(PathBuf, bool), String> {
        let path = resolve(path)?;
        let depth = |roots: &mut dyn Iterator<Item = &PathBuf>| {
            roots.filter(|r| path.starts_with(r)).map(|r| r.components().count()).max()
        };
        let approved = depth(&mut self.folders.iter());
        let blocked = depth(&mut self.off_limits.iter());
        // The closest rule wins, so a work folder can sit inside a protected one.
        if blocked > approved {
            return Err(format!("{} belongs to the system, to another program or to me. I never touch files there.", path.display()));
        }
        Ok((path, approved.is_some()))
    }

    /// False for places that are too wide, like a whole drive or the user's whole profile.
    fn can_approve(&self, folder: &Path) -> bool {
        folder.parent().is_some_and(|p| p.parent().is_some()) && !self.off_limits.iter().any(|o| o.starts_with(folder))
    }
}

fn allow(action: Action) -> Verdict {
    Verdict::Allow(Permit(action, false))
}

fn ask(title: &str, detail: String, remember: Option<Remember>, action: Action) -> Verdict {
    let always = remember.as_ref().map(|r| match r {
        Remember::Folder(f) => format!("Always allow the folder {}", f.display()),
        Remember::App(a) => format!("Always allow {a}"),
        Remember::Provider(p) => format!("Always allow {p} for normal tasks"),
        Remember::Merchant(m) => format!("Yes, and remember {m}"),
    });
    Verdict::Ask(Ask { title: title.into(), detail, always, remember, action })
}

/// Ok(true) means this computer or the local network.
pub fn web_place(url: &str) -> Result<bool, String> {
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|s| url.get(..s.len()).filter(|p| p.eq_ignore_ascii_case(s)).map(|_| &url[s.len()..]))
        .ok_or_else(|| format!("I only open http and https pages, not \"{url}\"."))?;
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if host.contains('@') {
        return Err(format!("\"{url}\" hides its real address, so I will not open it."));
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    if name.is_empty() {
        return Err(format!("\"{url}\" is not a full web address."));
    }
    Ok(is_local_host(name))
}

/// Also true for names without a dot and for number forms such as 2130706433.
pub fn is_local_host(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_lowercase();
    match name.parse::<std::net::IpAddr>() {
        Ok(ip) => is_local_ip(ip),
        Err(_) => {
            let last = name.rsplit('.').next().unwrap_or("");
            !name.contains('.')
                || last.starts_with(|c: char| c.is_ascii_digit())
                || ["localhost", "local", "internal", "lan", "home"].contains(&last)
        }
    }
}

pub fn is_local_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_multicast() || v.is_broadcast()
                || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        std::net::IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => is_local_ip(v4.into()),
            None => v.is_loopback() || v.is_unspecified() || v.is_multicast() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig() -> (tempfile::TempDir, PathBuf, Policy) {
        let t = tempfile::tempdir().unwrap();
        let root = resolve(t.path()).unwrap();
        for d in ["work", "other", "system/deep"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let mut p = Policy { off_limits: vec![root.join("system")], ..Default::default() };
        p.folders.insert(root.join("work"));
        (t, root, p)
    }

    fn allowed(v: Verdict) -> bool {
        matches!(v, Verdict::Allow(_))
    }
    fn asks(v: Verdict) -> Ask {
        match v {
            Verdict::Ask(q) => q,
            v => panic!("expected a question, got {v:?}"),
        }
    }
    fn denied(v: Verdict) -> bool {
        matches!(v, Verdict::Deny(_))
    }

    #[test]
    fn files() {
        let (_t, root, mut p) = rig();
        let write = |f: &str| Action::WriteFile { path: root.join(f), replace: false };
        assert!(allowed(p.check(write("work/new.txt"))));
        assert!(allowed(p.check(write("work/sub/new.txt"))));
        assert!(denied(p.check(write("system/x"))));
        assert!(denied(p.check(write("work/../system/x"))), "must not climb out");
        assert!(denied(p.check(write("work/new.txt:hidden"))), "no hidden streams");

        std::fs::write(root.join("work/old.txt"), "").unwrap();
        let q = asks(p.check(write("work/old.txt")));
        assert!(q.always.is_none(), "replacing always asks");
        assert!(matches!(q.approve(Approval::from_user()).action(), Action::WriteFile { replace: true, .. }));
        std::fs::write(root.join("other/old.txt"), "").unwrap();
        assert!(asks(p.check(write("other/old.txt"))).always.is_none());

        let q = asks(p.check(write("other/new.txt")));
        assert!(q.always.is_some());
        p.remember(&q);
        assert!(allowed(p.check(write("other/new.txt"))));
        // Case does not matter on Windows. Elsewhere it is another folder.
        let capitals = p.check(Action::ReadFile { path: root.join("WORK/OLD.TXT") });
        assert!(if cfg!(windows) { allowed(capitals) } else { asks(capitals).always.is_some() });
        // A neighbour with a similar name is a different folder.
        std::fs::create_dir(root.join("work2")).unwrap();
        asks(p.check(write("work2/x.txt")));
    }

    #[test]
    fn links_do_not_lead_out_of_a_folder() {
        let (_t, root, p) = rig();
        let (door, to) = (root.join("work").join("door"), root.join("system"));
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(door).arg(to).output().unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, door).unwrap();
        assert!(denied(p.check(Action::ReadFile { path: root.join("work/door/deep") })));
        assert!(denied(p.check(Action::WriteFile { path: root.join("work/door/new.txt"), replace: false })));
    }

    #[test]
    fn deleting() {
        let (_t, root, p) = rig();
        std::fs::write(root.join("work/a.txt"), "").unwrap();
        let q = asks(p.check(Action::DeleteFile { path: root.join("work/a.txt") }));
        assert!(q.always.is_none());
        assert_eq!(q.approve(Approval::from_user()).action(), &Action::DeleteFile { path: root.join("work/a.txt") });
        assert!(denied(p.check(Action::DeleteFile { path: root.join("work") })));
        assert!(denied(p.check(Action::DeleteFile { path: root.clone() })));
        assert!(denied(p.check(Action::DeleteFile { path: root.join("system/deep") })));
        let p = Policy { folders: Default::default(), ..p };
        assert!(denied(p.check(Action::DeleteFile { path: root.clone() })), "it holds an off-limits folder");
    }

    #[test]
    fn wide_places_are_never_remembered() {
        let (_t, root, p) = rig();
        let top = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(asks(p.check(Action::ListFolder { path: top.into() })).always.is_none());
        assert!(asks(p.check(Action::ListFolder { path: root })).always.is_none(), "it contains an off-limits folder");
        assert!(denied(p.check(Action::RunWorker { worker: Worker::Claude, folder: top.into(), job: "x".into() })));
    }

    #[test]
    fn coding_workers() {
        let (_t, root, p) = rig();
        let run = |dir: PathBuf, job: &str| p.check(Action::RunWorker { worker: Worker::Claude, folder: dir, job: job.into() });
        let q = asks(run(root.join("work"), "make a game for a@b.co"));
        assert!(q.always.is_none() && q.detail.contains("Anthropic") && q.detail.contains("email address"));
        assert!(denied(run(root.join("system"), "make a game")));
        assert!(denied(run(root.join("work"), "use password: hunter2")));
    }

    #[test]
    fn web() {
        let p = Policy::default();
        let web = |url: &str, from| p.check(Action::ReadWeb { url: url.into(), from });
        use PickedBy::{Model, Page, User};
        assert!(allowed(web("https://example.com/a", Page)) && allowed(web("https://example.com/a", User)));
        assert!(asks(web("https://example.com/a", Model)).always.is_none());
        for local in ["http://127.0.0.1:80/", "http://localhost/", "http://192.168.1.1/", "http://[::1]/", "http://router/", "http://2130706433/", "http://0x7f.1/", "HTTP://10.0.0.1"] {
            asks(web(local, User));
            assert!(denied(web(local, Page)) && denied(web(local, Model)), "{local}");
        }
        assert!(denied(web("https://example.com/?m=a%40b.co", Model)), "data hidden in an address");
        for bad in ["file:///C:/x", "javascript:alert(1)", "example.com", "https://good.com@evil.com/", "https://"] {
            assert!(denied(web(bad, User)), "{bad}");
        }
    }

    #[test]
    fn sharing() {
        let mut p = Policy::default();
        let share = |p: &Policy, t: &str| p.check_share("Claude".into(), "plan".into(), t.into(), &["7 Test Street".into()]);
        let q = asks(share(&p, "make a list"));
        assert!(q.always.is_some());
        p.remember(&q);
        assert!(allowed(share(&p, "make a list")));
        assert!(asks(share(&p, "write to a@b.co")).always.is_none(), "private data asks every time");
        assert!(asks(share(&p, "deliver to 7 test street")).detail.contains("private note"));
        assert!(denied(share(&p, "my card is 4111 1111 1111 1111")));
        let long = "word ".repeat(900) + "call +91 98765 43210";
        assert!(asks(share(&p, &long)).detail.contains(&long), "the user must see all that is sent");

        let search = |q: &str| p.check(Action::Search { site: "Wikipedia".into(), query: q.into() });
        assert!(allowed(search("solar eclipse")));
        asks(search("tax for a@b.co"));
        assert!(denied(search("card 4111 1111 1111 1111")));
    }

    #[test]
    fn paying() {
        let mut p = Policy::default();
        p.limits.merchants.insert("test shop".into());
        let pay = |m: &str, amount| Action::Pay(Payment { merchant: m.into(), item: "x".into(), why: "y".into(), amount, task: 1 });
        asks(p.check(pay("Test Shop", 100)));
        p.limits.ask_above = 5000;
        assert!(allowed(p.check(pay("Test Shop", 5000))));
        asks(p.check(pay("Test Shop", 5001)));
        asks(p.check(pay("New Shop", 100)));
    }

    #[test]
    fn dangerous_things_always_ask() {
        let p = Policy::default();
        for a in [
            Action::SendMessage { to: "a".into(), text: "b".into() },
            Action::Publish { place: "a".into(), text: "b".into() },
            Action::PressButton { site: "a".into(), label: "Buy".into(), filled: vec![] },
        ] {
            assert!(asks(p.check(a)).always.is_none());
        }
        asks(p.check(Action::TypeInPage { site: "a".into(), field: "Mail".into(), text: "a@b.co".into() }));
        assert!(denied(p.check(Action::TypeInPage { site: "a".into(), field: "Card".into(), text: "4111111111111111".into() })));
    }
}
