//! One running task: its steps, its questions to the user, and the only door to the tools.
use crate::agent::{Agent, lock};
use crate::protocol::{Answer, Question, QuestionKind, Status, Step};
use policy_engine::{Action, Approval, Permit, Verdict};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use worker_adapters::Said;

/// Why a task ended early.
#[derive(Debug, PartialEq)]
pub enum Halt {
    Stopped,
    /// The user said no.
    Refused,
    Failed(String),
}

pub type Res<T> = Result<T, Halt>;

impl From<String> for Halt {
    fn from(why: String) -> Halt {
        if why == "stopped" { Halt::Stopped } else { Halt::Failed(why) }
    }
}

pub fn fail<T>(why: impl Into<String>) -> Res<T> {
    Err(Halt::Failed(why.into()))
}

pub const NO_MODEL: &str = "That needs a planning model, and none is connected";

pub struct Task {
    pub agent: Arc<Agent>,
    pub id: u64,
    pub stop: Arc<AtomicBool>,
    pub folder: PathBuf,
    /// The user picked `folder` for this task.
    pub folder_given: bool,
    pub file: Option<PathBuf>,
    /// The request came from the microphone.
    pub spoken: bool,
    /// What the running skill declared. Anything else is refused.
    pub may: Cell<&'static [&'static str]>,
    /// What the user already let the online model see: why, and the exact text.
    shared: RefCell<Vec<(String, String)>>,
}

impl Task {
    pub fn new(agent: Arc<Agent>, id: u64, stop: Arc<AtomicBool>, folder: Option<PathBuf>, file: Option<PathBuf>) -> Task {
        let folder_given = folder.is_some();
        let folder = folder.unwrap_or_else(|| agent.folder.clone());
        Task { agent, id, stop, folder, folder_given, file, spoken: false, may: Cell::new(&[]), shared: RefCell::default() }
    }

    fn alive(&self) -> Res<()> {
        if self.stop.load(Ordering::SeqCst) { Err(Halt::Stopped) } else { Ok(()) }
    }

    /// Starts the next step on the task board. The step before it is done.
    pub fn step(&self, title: impl Into<String>) {
        let title = title.into();
        self.agent.edit(self.id, |v| {
            if let Some(s) = v.steps.last_mut().filter(|s| !s.status.is_over()) {
                s.status = Status::Done;
            }
            v.steps.push(Step { title, status: Status::Running, note: String::new() });
        });
    }

    pub fn note(&self, text: impl Into<String>) {
        let text = text.into();
        self.agent.edit(self.id, |v| {
            if let Some(s) = v.steps.last_mut() {
                s.note = text;
            }
        });
    }

    pub fn log(&self, kind: &str, text: &str) -> Res<()> {
        self.agent.log(self.id, kind, text).map_err(Halt::Failed)
    }

    /// The only way to a tool: skill rights, then policy, then the user if needed, then the log.
    pub fn permit(&self, action: Action) -> Res<Permit> {
        self.alive()?;
        if !self.may.get().contains(&action.kind()) {
            let why = format!("This skill has no right to {}, so I stopped.", action.kind());
            self.log("refused", &why)?;
            return fail(why);
        }
        let verdict = {
            let policy = lock(&self.agent.policy);
            match action {
                Action::ShareData { provider, purpose, text } => {
                    policy.check_share(provider, purpose, text, &self.private_notes())
                }
                // Speech can be misheard, so the "small payments need no question" rule is off.
                a if self.spoken => {
                    let mut strict = policy.clone();
                    strict.limits.ask_above = 0;
                    strict.check(a)
                }
                a => policy.check(a),
            }
        };
        let q = match verdict {
            Verdict::Allow(p) => {
                self.log("used", &describe(p.action()))?;
                return Ok(p);
            }
            Verdict::Deny(why) => {
                self.log("refused", &why)?;
                return fail(why);
            }
            Verdict::Ask(q) => q,
        };
        match self.ask(&q.title, &q.detail, QuestionKind::Approve { always: q.always.clone() })? {
            answer @ (Answer::Allow | Answer::AllowAlways) => {
                self.log("approved", &format!("You said yes. {}\n{}", q.title, q.detail))?;
                if answer == Answer::AllowAlways {
                    lock(&self.agent.policy).remember(&q);
                    self.agent.save_policy(&format!("You chose: {}", q.always.as_deref().unwrap_or("yes")))?;
                }
                let p = q.approve(Approval::from_user());
                self.log("used", &describe(p.action()))?;
                Ok(p)
            }
            _ => {
                self.log("refused", &format!("You said no. {}\n{}", q.title, q.detail))?;
                Err(Halt::Refused)
            }
        }
    }

    /// Shows a question and waits, for as long as it takes, for the answer or a stop.
    fn ask(&self, title: &str, detail: &str, kind: QuestionKind) -> Res<Answer> {
        let (tx, rx) = mpsc::channel();
        self.agent.open_question(self.id, Question { id: 0, title: title.into(), detail: detail.into(), kind }, tx);
        loop {
            self.alive()?;
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(a) => {
                    self.alive()?; // a stop beats a yes
                    return Ok(a);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err(Halt::Stopped),
            }
        }
    }

    pub fn choose(&self, title: &str, detail: &str, options: Vec<String>) -> Res<usize> {
        match self.ask(title, detail, QuestionKind::Choose { options })? {
            Answer::Choice(i) => Ok(i),
            _ => Err(Halt::Refused),
        }
    }

    /// `have` if it is filled in. Otherwise the user writes it.
    pub fn need(&self, have: &str, title: &str, suggestion: &str) -> Res<String> {
        if !have.trim().is_empty() {
            return Ok(have.trim().into());
        }
        match self.ask(title, "", QuestionKind::Write { suggestion: suggestion.into() })? {
            Answer::Text(t) if !t.trim().is_empty() => Ok(t.trim().into()),
            _ => Err(Halt::Refused),
        }
    }

    fn private_notes(&self) -> Vec<String> {
        self.agent.memory(|m| m.iter().filter(|i| i.private).map(|i| i.text.clone()).collect())
    }

    /// Lets the planning model write a text. See `consult`.
    pub fn think(&self, why: &str, rules: &str, mine: &str, other: &str) -> Res<String> {
        let said = self.consult(why, rules, mine, other, &[], &[])?;
        if said.text.is_empty() {
            return fail("The planning model gave an empty answer.");
        }
        let short = if said.cut { "\n\n(The text was too long for the model on this computer. It read only the first part.)" } else { "" };
        Ok(said.text + short)
    }

    /// Asks the planning model. `mine` is the user's own data and is checked before it leaves.
    /// `other` is text of web pages. Secrets and private notes in it are blanked out before it leaves.
    /// With `tools`, the model answers with calls of these. `more` is what came after the question.
    pub fn consult(&self, why: &str, rules: &str, mine: &str, other: &str, tools: &[Value], more: &[Value]) -> Res<Said> {
        self.alive()?;
        let Some(model) = self.agent.model() else { return fail(format!("{NO_MODEL}.")) };
        let mut other = other.to_string();
        if !model.is_local() {
            let this = (why.to_string(), mine.to_string());
            if !self.shared.borrow().contains(&this) {
                let purpose = if other.is_empty() { why.into() } else { format!("{why}. The text of the web pages goes along.") };
                self.permit(Action::ShareData { provider: model.name.clone(), purpose, text: mine.into() })?;
                self.shared.borrow_mut().push(this);
            }
            other = policy_engine::privacy::hide(&other, &self.private_notes());
        }
        self.log("model", &format!("{} was asked. Why: {why}", model.name))?;
        let question = if other.is_empty() { mine.into() } else { format!("{mine}\n\n{other}") };
        let mut talk = vec![json!({"role": "system", "content": rules}), json!({"role": "user", "content": question})];
        talk.extend_from_slice(more);
        Ok(model.ask(&talk, tools, more.is_empty(), &self.stop)?)
    }

    /// Runs something slow that cannot be interrupted, without making "stop" wait for it.
    pub fn wait_for<T: Send + 'static>(&self, slow: impl FnOnce() -> T + Send + 'static) -> Res<T> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(slow()));
        loop {
            self.alive()?;
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(v) => return Ok(v),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return fail("Something inside me broke."),
            }
        }
    }

    /// A full path. An empty name means "this file", and asks if there is none.
    pub fn path(&self, name: &str) -> Res<PathBuf> {
        if name.trim().is_empty()
            && let Some(f) = &self.file
        {
            return Ok(f.clone());
        }
        let name = self.need(name, "Which file? Write its name or full path.", "")?;
        Ok(self.folder.join(name.trim_matches('"')))
    }

    pub fn save(&self, path: PathBuf, text: &str) -> Res<()> {
        let permit = self.permit(Action::WriteFile { path: path.clone(), replace: false })?;
        tool_runtime::files::write(&permit, text)?;
        // Checked by looking, not by trusting that the write worked.
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            return fail(format!("{} is not what I tried to save.", path.display()));
        }
        self.files(vec![format!("new: {}", path.display())])
    }

    pub fn files(&self, list: Vec<String>) -> Res<()> {
        self.log("files", &list.join("\n"))?;
        self.agent.edit(self.id, |v| v.files.extend(list));
        Ok(())
    }

    pub fn link(&self, label: &str, address: impl Into<String>) {
        let link = (label.to_string(), address.into());
        self.agent.edit(self.id, |v| v.links.push(link));
    }
}

/// For the log.
fn describe(a: &Action) -> String {
    let details = serde_json::to_string(a).unwrap_or_default();
    format!("{}: {}", a.kind(), details.chars().take(2000).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_cannot_go_past_its_declared_rights() {
        let home = tempfile::tempdir().unwrap();
        let vault = storage::Vault::open(&home.path().join("data")).unwrap();
        let agent = Agent::start(vault, home.path().join("work")).unwrap();
        let t = Task::new(agent, 1, Arc::new(AtomicBool::new(false)), None, None);
        // Allowed by the policy without a question, but not declared by the skill.
        assert!(matches!(t.permit(Action::SystemInfo), Err(Halt::Failed(_))));
        t.may.set(&["read system info"]);
        assert!(t.permit(Action::SystemInfo).is_ok());
        t.stop.store(true, Ordering::SeqCst);
        assert_eq!(t.permit(Action::SystemInfo).unwrap_err(), Halt::Stopped);
    }
}
