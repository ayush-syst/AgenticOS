//! The state of the whole agent, and what the window can ask of it.
use crate::protocol::*;
use crate::router::{Intent, Route, route};
use crate::skills;
use crate::task::{Halt, NO_MODEL, Task};
use policy_engine::{Policy, privacy, resolve, rupees};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use storage::{AuditLog, MemoryItem, MemoryKind, Vault};
use tool_runtime::{browser::Browser, shop};
use wallet_service::Wallet;
use worker_adapters::{ModelConfig, coding};

const KEEP_TASKS: usize = 100;

/// A panic in one task must not lock out the others.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Agent {
    vault: Vault,
    pub folder: PathBuf,
    pub policy: Mutex<Policy>,
    pub wallet: Wallet,
    pub chrome: Mutex<Option<Browser>>,
    log: Mutex<AuditLog>,
    memory: Mutex<Vec<MemoryItem>>,
    /// `None`: the user never chose. `Some(None)`: the user wants none.
    model: Mutex<Option<Option<ModelConfig>>>,
    board: Mutex<Board>,
    changed: Condvar,
    warning: Mutex<Option<String>>,
    workers: Vec<WorkerView>,
}

struct Board {
    /// Goes up with every change, so the window knows when to redraw.
    rev: u64,
    next_id: u64,
    tasks: Vec<Live>,
}

struct Live {
    view: TaskView,
    stop: Arc<AtomicBool>,
    since: Instant,
    answer: Option<mpsc::Sender<Answer>>,
}

impl Agent {
    pub fn start(vault: Vault, folder: PathBuf) -> Result<Arc<Agent>, String> {
        std::fs::create_dir_all(&folder).map_err(|e| format!("I can't create {}: {e}", folder.display()))?;
        let folder = resolve(&folder)?;

        let mut warnings = vec![];
        let mut policy = load(&vault, "policy", &mut warnings).unwrap_or_else(|| Policy {
            folders: [folder.clone()].into(),
            apps: if cfg!(windows) { ["chrome", "notepad", "calculator"].map(String::from).into() } else { BTreeSet::new() },
            limits: policy_engine::Limits {
                merchants: [shop::SHOP, shop::PIZZA].map(str::to_lowercase).into(),
                ..Default::default()
            },
            ..Default::default()
        });
        policy.off_limits = off_limits(vault.dir());
        let (wallet, damaged) = Wallet::open(&vault);
        warnings.extend(damaged);

        let mut old: Vec<TaskView> = load(&vault, "tasks", &mut warnings).unwrap_or_default();
        for t in old.iter_mut().filter(|t| !t.status.is_over()) {
            t.status = Status::Stopped;
            t.question = None;
            t.result = Some("I was closed before this was done.".into());
        }
        let worker = |w: policy_engine::Worker| {
            let ready = coding::find(w).is_some();
            let note = if ready { "Ready for coding jobs" } else { "Not installed" };
            WorkerView { name: w.name().into(), ready, note: note.into() }
        };
        Ok(Arc::new(Agent {
            folder,
            policy: Mutex::new(policy),
            wallet,
            chrome: Mutex::new(None),
            log: Mutex::new(AuditLog::open(&vault)?),
            memory: Mutex::new(load(&vault, "memory", &mut warnings).unwrap_or_default()),
            model: Mutex::new(load(&vault, "model", &mut warnings)),
            board: Mutex::new(Board {
                rev: 1,
                next_id: old.iter().map(|t| t.id + 1).max().unwrap_or(1),
                tasks: old
                    .into_iter()
                    .map(|view| Live { view, stop: Arc::new(AtomicBool::new(true)), since: Instant::now(), answer: None })
                    .collect(),
            }),
            changed: Condvar::new(),
            warning: Mutex::new((!warnings.is_empty()).then(|| warnings.join("\n"))),
            workers: vec![worker(policy_engine::Worker::Claude), worker(policy_engine::Worker::Codex)],
            vault,
        }))
    }

    pub fn handle(self: &Arc<Agent>, r: Request) -> Reply {
        self.answer_request(r).unwrap_or_else(Reply::Error)
    }

    fn answer_request(self: &Arc<Agent>, r: Request) -> Result<Reply, String> {
        match r {
            Request::Ask { text, folder, file, spoken } => return self.ask(&text, folder, file, spoken),
            Request::Snapshot { since } => return Ok(Reply::Snapshot(Box::new(self.snapshot(since)))),
            Request::Answer { question, answer } => self.answer(question, answer)?,
            Request::Stop { task } => self.stop(task),
            Request::FreezeWallet { on } => self.freeze(on)?,
            Request::TopUpTestMoney { paise } => {
                let now = self.wallet.top_up(paise)?;
                self.log(0, "settings", &format!("You added {} test money. Balance: {}", rupees(paise), rupees(now)))?;
            }
            Request::SetLimits { limits } => {
                let all = [limits.per_payment, limits.per_task, limits.per_day, limits.per_merchant_day, limits.ask_above];
                if all.iter().any(|l| *l < 0) {
                    return Err("A limit can't be below zero.".into());
                }
                {
                    // The shops have their own list and their own button.
                    let mut p = lock(&self.policy);
                    let merchants = std::mem::take(&mut p.limits.merchants);
                    p.limits = policy_engine::Limits { merchants, ..limits };
                }
                self.save_policy("You changed the wallet limits.")?;
            }
            Request::ConnectModel { model } => {
                if let Some(m) = &model {
                    m.check()?;
                }
                let text = model.as_ref().map_or("You disconnected the planning model.".into(), |m| format!("You connected {m:?}."));
                self.vault.delete("model"); // the backup too, so an old key does not stay
                self.vault.save("model", &model)?;
                *lock(&self.model) = Some(model);
                self.log(0, "settings", &text)?;
            }
            Request::FindModel => {
                self.vault.delete("model");
                *lock(&self.model) = None;
                let m = self.model().ok_or("I found no model on this computer. Ollama must be running and must have a model.")?;
                self.log(0, "settings", &format!("You connected {m:?}."))?;
            }
            Request::Revoke { what } => {
                let mut p = lock(&self.policy);
                match &what {
                    Allowed::Folder(f) => p.folders.remove(f),
                    Allowed::App(a) => p.apps.remove(a),
                    Allowed::Provider(n) => p.providers.remove(n),
                    Allowed::Merchant(m) => p.limits.merchants.remove(m),
                };
                drop(p);
                self.save_policy(&format!("You took back: {what:?}"))?;
            }
            Request::Remember { item } => self.remember(item)?,
            Request::Forget { id } => {
                self.forget(|m| m.id == id)?;
            }
            Request::Receipts => {
                let (log, log_ok) = lock(&self.log).read();
                return Ok(Reply::Receipts { payments: self.wallet.receipts(), log, log_ok });
            }
            Request::Export { folder } => self.export(&folder)?,
            Request::DeleteAllData => {
                self.stop(None);
                // Tasks may still be ending. From here on they can't open Chrome or write anything:
                // both locks stay closed until this program ends, right after the answer.
                let mut chrome = lock(&self.chrome);
                *chrome = None;
                std::mem::forget(chrome);
                std::mem::forget(lock(&self.log));
                self.vault.seal();
                crate::erase(self.vault.dir())?;
            }
            Request::Shutdown => self.stop(None),
        }
        self.touch();
        Ok(Reply::Ok)
    }

    // ---- Tasks

    fn ask(self: &Arc<Agent>, text: &str, folder: Option<PathBuf>, file: Option<PathBuf>, spoken: bool) -> Result<Reply, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Tell me what to do.".into());
        }
        if text.len() > 20_000 {
            return Err("That is too long for one request.".into());
        }
        if let Some(s) = privacy::find(text, &[]).iter().find(|f| f.secret) {
            return Err(format!("I see a {} in there. I never store or use those, so I threw this request away. Please ask again without it.", s.kind));
        }
        let intent = match route(text) {
            Route::Stop => {
                self.stop(None);
                return Ok(Reply::Said("Stopped.".into()));
            }
            Route::Freeze(on) => {
                self.freeze(on)?;
                self.touch();
                let said = if on { "The wallet is frozen. No payment can go out." } else { "The wallet works again." };
                return Ok(Reply::Said(said.into()));
            }
            Route::Do(i) => Some(i),
            Route::Unknown => None,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let id = {
            let mut b = lock(&self.board);
            let id = b.next_id;
            b.next_id += 1;
            let view = TaskView {
                id,
                request: text.into(),
                status: Status::Running,
                steps: vec![],
                question: None,
                result: None,
                links: vec![],
                files: vec![],
                spent: 0,
                ai_usd: 0.0,
                started: chrono::Local::now(),
                seconds: 0,
            };
            b.tasks.push(Live { view, stop: stop.clone(), since: Instant::now(), answer: None });
            let extra = b.tasks.len().saturating_sub(KEEP_TASKS);
            let mut dropped = 0;
            b.tasks.retain(|t| dropped >= extra || !t.view.status.is_over() || { dropped += 1; false });
            id
        };
        if let Err(e) = self.log(id, "asked", text) {
            self.end(id, Status::Failed, e.clone());
            return Err(e);
        }
        self.save_board();
        self.touch();
        let mut task = Task::new(self.clone(), id, stop, folder, file);
        task.spoken = spoken;
        std::thread::spawn(move || run(task, intent));
        Ok(Reply::Task(id))
    }

    /// Stops one task or all. A task that waits for an answer loses its question at once.
    fn stop(&self, id: Option<u64>) {
        let mut stopped = vec![];
        for t in lock(&self.board).tasks.iter_mut().filter(|t| !t.view.status.is_over() && id.is_none_or(|i| i == t.view.id)) {
            t.stop.store(true, Ordering::SeqCst);
            t.answer = None;
            t.view.question = None;
            stopped.push(t.view.id);
        }
        for id in stopped {
            let _ = self.log(id, "stopped", "You said stop.");
        }
        self.touch();
    }

    fn answer(&self, question: u64, answer: Answer) -> Result<(), String> {
        let mut b = lock(&self.board);
        let t = b.tasks.iter_mut().find(|t| t.view.question.as_ref().is_some_and(|q| q.id == question));
        let t = t.ok_or("That question is not open any more.")?;
        let fits = match (&t.view.question.as_ref().expect("just matched").kind, &answer) {
            (_, Answer::Deny) | (QuestionKind::Approve { .. }, Answer::Allow) | (QuestionKind::Write { .. }, Answer::Text(_)) => true,
            (QuestionKind::Approve { always }, Answer::AllowAlways) => always.is_some(),
            (QuestionKind::Choose { options }, Answer::Choice(i)) => *i < options.len(),
            _ => false,
        };
        if !fits {
            return Err("That is not an answer to this question.".into());
        }
        let sender = t.answer.take().ok_or("That question is not open any more.")?;
        t.view.question = None;
        t.view.status = Status::Running;
        if let Some(s) = t.view.steps.last_mut() {
            s.status = Status::Running;
        }
        sender.send(answer).map_err(|_| "That task has ended.".to_string())
    }

    pub fn open_question(&self, id: u64, mut q: Question, answer: mpsc::Sender<Answer>) {
        let mut b = lock(&self.board);
        q.id = b.next_id; // shares the counter with tasks, so an old id is never used again
        b.next_id += 1;
        if let Some(t) = b.tasks.iter_mut().find(|t| t.view.id == id).filter(|t| !t.stop.load(Ordering::SeqCst)) {
            t.view.status = Status::Waiting;
            if let Some(s) = t.view.steps.last_mut() {
                s.status = Status::Waiting;
            }
            t.view.question = Some(q);
            t.answer = Some(answer);
        }
        drop(b);
        self.save_board();
        self.touch();
    }

    pub fn edit(&self, id: u64, change: impl FnOnce(&mut TaskView)) {
        if let Some(t) = lock(&self.board).tasks.iter_mut().find(|t| t.view.id == id) {
            change(&mut t.view);
        }
        self.touch();
    }

    fn end(&self, id: u64, status: Status, result: String) {
        let _ = self.log(id, "result", &format!("{status:?}: {result}"));
        if let Some(t) = lock(&self.board).tasks.iter_mut().find(|t| t.view.id == id) {
            t.view.seconds = t.since.elapsed().as_secs();
            t.view.status = status;
            t.view.question = None;
            t.view.result = Some(result);
            t.answer = None;
            if let Some(s) = t.view.steps.last_mut() {
                s.status = status;
            }
        }
        self.save_board();
        self.touch();
    }

    fn save_board(&self) {
        let b = lock(&self.board);
        // Saved while locked, so an older picture can't replace a newer one.
        let saved = self.vault.save("tasks", &b.tasks.iter().map(|t| &t.view).collect::<Vec<_>>());
        drop(b);
        self.warn(saved);
    }

    fn touch(&self) {
        lock(&self.board).rev += 1;
        self.changed.notify_all();
    }

    fn snapshot(&self, since: u64) -> Snapshot {
        let b = lock(&self.board);
        let wait = Duration::from_secs(5);
        let (b, _) = self.changed.wait_timeout_while(b, wait, |b| b.rev <= since).unwrap_or_else(|e| e.into_inner());
        let mut tasks: Vec<TaskView> = b.tasks.iter().rev().take(40).map(|t| t.view.clone()).collect();
        for (v, t) in tasks.iter_mut().zip(b.tasks.iter().rev()).filter(|(v, _)| !v.status.is_over()) {
            v.seconds = t.since.elapsed().as_secs();
        }
        let rev = b.rev;
        drop(b);
        let (balance, spent_today, frozen) = self.wallet.summary();
        let policy = lock(&self.policy).clone();
        let list = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>();
        Snapshot {
            rev,
            tasks,
            folders: policy.folders.iter().cloned().collect(),
            apps: list(&policy.apps),
            providers: list(&policy.providers),
            wallet: WalletView { balance, spent_today, frozen, limits: policy.limits },
            home_folder: self.folder.clone(),
            memory: lock(&self.memory).clone(),
            model: lock(&self.model).as_ref().and_then(|m| Some(m.as_ref()?.name.clone())),
            workers: self.workers.clone(),
            warning: lock(&self.warning).clone(),
        }
    }

    // ---- Log, rules, memory, model

    pub fn log(&self, task: u64, kind: &str, text: &str) -> Result<(), String> {
        let done = lock(&self.log).add(task, kind, &privacy::hide_secrets(text));
        self.warn(done.clone());
        done
    }

    fn warn(&self, r: Result<(), String>) {
        if let Err(e) = r {
            *lock(&self.warning) = Some(e);
        }
    }

    pub fn save_policy(&self, why: &str) -> Result<(), String> {
        self.vault.save("policy", &*lock(&self.policy))?;
        self.log(0, "settings", why)
    }

    fn freeze(&self, on: bool) -> Result<(), String> {
        self.wallet.freeze(on)?;
        self.log(0, "settings", if on { "You froze the wallet." } else { "You unfroze the wallet." })
    }

    pub fn memory<T>(&self, read: impl FnOnce(&[MemoryItem]) -> T) -> T {
        read(&lock(&self.memory))
    }

    fn remember(&self, item: MemoryItem) -> Result<(), String> {
        if privacy::find(&item.text, &[]).iter().any(|f| f.secret) {
            return Err("I never store passwords, card numbers or keys.".into());
        }
        let mut m = lock(&self.memory);
        let id = m.iter().map(|i| i.id + 1).max().unwrap_or(1);
        m.push(MemoryItem { id, ..item });
        self.vault.save("memory", &*m)
    }

    /// Sorts a sentence into a kind and decides if it is private.
    pub fn remember_text(&self, text: &str) -> Result<MemoryItem, String> {
        let low = text.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
        let kind = if has(&["address", "i live"]) {
            MemoryKind::Address
        } else if has(&["every day", "every week", "every month", "every monday", "every morning", "daily", "weekly", "monthly"]) {
            MemoryKind::Recurring
        } else if has(&["project"]) {
            MemoryKind::Project
        } else if has(&["friend", "brother", "sister", "mother", "father", "wife", "husband", "boss", "birthday", "'s email", "'s phone"]) {
            MemoryKind::Person
        } else {
            MemoryKind::Preference
        };
        let private = matches!(kind, MemoryKind::Address | MemoryKind::Person)
            || has(&["private", "secret", "health", "salary", "bank"])
            || !privacy::find(text, &[]).is_empty();
        let item = MemoryItem { id: 0, kind, text: text.into(), private, when: chrono::Local::now() };
        self.remember(item.clone())?;
        Ok(item)
    }

    pub fn forget(&self, which: impl Fn(&MemoryItem) -> bool) -> Result<usize, String> {
        let mut m = lock(&self.memory);
        let before = m.len();
        m.retain(|i| !which(i));
        self.vault.save("memory", &*m)?;
        self.vault.save("memory", &*m)?; // twice, so the backup forgets too
        Ok(before - m.len())
    }

    /// The connected model, or one that Ollama has on this computer.
    pub fn model(&self) -> Option<ModelConfig> {
        if let Some(chosen) = &*lock(&self.model) {
            return chosen.clone();
        }
        let found = ModelConfig::find_local()?;
        lock(&self.model).get_or_insert(Some(found)).clone()
    }

    pub fn chrome_folder(&self) -> PathBuf {
        self.vault.dir().join("chrome")
    }

    /// The user picked `folder` in the window, so it needs no permit.
    fn export(&self, folder: &Path) -> Result<(), String> {
        let (log, _) = lock(&self.log).read();
        let all = serde_json::json!({
            "memory": *lock(&self.memory),
            "payments": self.wallet.receipts(),
            "rules": *lock(&self.policy),
            "tasks": self.snapshot(0).tasks,
            "log": log,
        });
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        let file = folder.join("mascot-data.json");
        std::fs::write(&file, text).map_err(|e| format!("I can't save {}: {e}", file.display()))?;
        self.log(0, "settings", &format!("You exported your data to {}", file.display()))
    }
}

fn load<T: serde::de::DeserializeOwned>(vault: &Vault, name: &str, warnings: &mut Vec<String>) -> Option<T> {
    vault.load(name).unwrap_or_else(|e| {
        warnings.push(format!("{e}. I used the last good copy."));
        vault.load_backup(name)
    })
}

/// The system itself, installed programs, other apps' data, keys and logins, and our own data.
fn off_limits(own: &Path) -> Vec<PathBuf> {
    let vars = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "APPDATA", "LOCALAPPDATA"];
    let mut out: Vec<PathBuf> = vars.iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    if let Some(home) = std::env::home_dir() {
        out.extend([".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker", ".claude", ".codex", ".git-credentials"].map(|d| home.join(d)));
    }
    if cfg!(target_os = "linux") {
        out.extend(["/proc", "/sys", "/dev", "/run", "/boot", "/etc", "/usr", "/modules", "/init"].map(PathBuf::from));
    }
    out.push(own.into());
    out.iter().filter_map(|p| resolve(p).ok()).collect()
}

fn run(task: Task, intent: Option<Intent>) {
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let plan = match intent {
            Some(i) => vec![i],
            None => {
                task.step("Plan the steps");
                if task.agent.model().is_none() {
                    return Err(Halt::Failed(format!(
                        "This is not one of my simple commands. {NO_MODEL}. Say \"what can you do\" to see what works right now."
                    )));
                }
                task.may.set(&["share data with an AI"]);
                crate::planner::plan(&task, &request(&task))?
            }
        };
        let names: Vec<_> = plan.iter().map(|i| skills::card(i).name).collect();
        task.log("plan", &names.join(", then "))?;
        let mut said = vec![];
        for i in plan {
            task.may.set(skills::card(&i).may);
            said.push(skills::run(&task, i)?);
        }
        Ok(said.join("\n\n"))
    }));
    let (status, text) = match done {
        Ok(Ok(said)) => (Status::Done, said),
        Ok(Err(Halt::Stopped)) => (Status::Stopped, "Stopped.".into()),
        Ok(Err(Halt::Refused)) => (Status::Stopped, "You said no, so I did not do it.".into()),
        Ok(Err(Halt::Failed(why))) => (Status::Failed, why),
        Err(_) => (Status::Failed, "Something inside me broke. Nothing more will happen in this task.".into()),
    };
    task.agent.end(task.id, status, text);
}

fn request(task: &Task) -> String {
    let b = lock(&task.agent.board);
    b.tasks.iter().find(|t| t.view.id == task.id).map(|t| t.view.request.clone()).unwrap_or_default()
}
