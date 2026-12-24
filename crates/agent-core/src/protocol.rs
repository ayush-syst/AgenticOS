//! What the mascot window (or any later shell) and the core service say to each other.
//! One JSON object per line over a loopback socket.
use policy_engine::Limits;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use storage::MemoryItem;
use wallet_service::Receipt;
use worker_adapters::ModelConfig;

/// First line on every connection.
#[derive(Serialize, Deserialize)]
pub struct Hello {
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// The user said or typed something. `folder` and `file` are "this folder" and "this file".
    Ask {
        text: String,
        folder: Option<PathBuf>,
        file: Option<PathBuf>,
        /// The words came from the microphone, so a payment never goes out without a question.
        #[serde(default)]
        spoken: bool,
    },
    /// Replies as soon as anything is newer than `since`, or after a few seconds.
    Snapshot { since: u64 },
    Answer { question: u64, answer: Answer },
    /// `None` stops everything.
    Stop { task: Option<u64> },
    FreezeWallet { on: bool },
    TopUpTestMoney { paise: i64 },
    SetLimits { limits: Limits },
    /// Which model does the everyday planning. `None` disconnects it.
    ConnectModel { model: Option<ModelConfig> },
    /// Looks for a model in Ollama on this computer again.
    FindModel,
    /// Take back something the user allowed earlier.
    Revoke { what: Allowed },
    Remember { item: MemoryItem },
    Forget { id: u64 },
    Receipts,
    /// Writes readable copies of everything the agent stores.
    Export { folder: PathBuf },
    DeleteAllData,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Allowed {
    Folder(PathBuf),
    App(String),
    Provider(String),
    Merchant(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Allow,
    AllowAlways,
    Deny,
    Choice(usize),
    Text(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok,
    /// The new task's id.
    Task(u64),
    /// Handled at once, with nothing to track.
    Said(String),
    Snapshot(Box<Snapshot>),
    Receipts { payments: Vec<Receipt>, log: Vec<storage::Entry>, log_ok: bool },
    Error(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub rev: u64,
    /// Newest first.
    pub tasks: Vec<TaskView>,
    pub wallet: WalletView,
    pub folders: Vec<PathBuf>,
    pub apps: Vec<String>,
    pub providers: Vec<String>,
    pub home_folder: PathBuf,
    pub memory: Vec<MemoryItem>,
    /// The planning model, if one is connected.
    pub model: Option<String>,
    /// Coding workers.
    pub workers: Vec<WorkerView>,
    /// A storage problem the user must know about.
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WalletView {
    pub balance: i64,
    pub spent_today: i64,
    pub frozen: bool,
    pub limits: Limits,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerView {
    pub name: String,
    pub ready: bool,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    /// Waiting for the user to answer a question.
    Waiting,
    Done,
    Failed,
    Stopped,
}

impl Status {
    pub fn is_over(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Stopped)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskView {
    pub id: u64,
    pub request: String,
    pub status: Status,
    pub steps: Vec<Step>,
    pub question: Option<Question>,
    pub result: Option<String>,
    /// Buttons under the result: label and address. Only the user's click opens them.
    pub links: Vec<(String, String)>,
    pub files: Vec<String>,
    pub spent: i64,
    /// What the AI call would cost at list price.
    pub ai_usd: f64,
    pub started: chrono::DateTime<chrono::Local>,
    pub seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub title: String,
    pub status: Status,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub id: u64,
    pub title: String,
    pub detail: String,
    pub kind: QuestionKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    /// `always` is the label of the "always allow" button, when that is offered.
    Approve { always: Option<String> },
    Choose { options: Vec<String> },
    Write { suggestion: String },
}
