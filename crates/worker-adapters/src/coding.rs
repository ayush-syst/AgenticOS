//! Coding workers, and our own check of what they made.
use crate::process::{self, End};
use policy_engine::{Action, Permit, Worker};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};
use storage::{Label, set_label};

const WORK_LIMIT: Duration = Duration::from_secs(20 * 60);
const TEST_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Not the project's own work: tools can make these again.
const SKIP: [&str; 7] = [".git", "node_modules", "target", "__pycache__", ".venv", "venv", ".next"];
const MAX_COPY: u64 = 300_000_000;

const RULES: &str = "Work only in the current folder. You have no shell and no internet. \
Also write automated tests. The manager runs them, not you, with exactly one of these from the top folder, without installing anything: \
`npm test` (use only node:test), `python -m unittest`, or `cargo test`. Keep it small and working. \
End with two short sentences for a person who is not a programmer: what you made, and how to open it. Do not write there whether it was run or tested: the manager checks and reports that.";

/// Where the worker's program is, if it is installed.
pub fn find(worker: Worker) -> Option<PathBuf> {
    let (var, name) = match worker {
        Worker::Claude => ("MASCOT_CLAUDE", "claude"),
        Worker::Codex => ("MASCOT_CODEX", "codex"),
    };
    if let Some(p) = std::env::var_os(var) {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let home = std::env::home_dir().unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let known = [home.join(".local/bin"), home.join("AppData/Roaming/npm")];
    std::env::split_paths(&path)
        .chain(known)
        .filter(|d| d.is_absolute())
        .flat_map(|d| [d.join(format!("{name}.exe")), d.join(format!("{name}.cmd"))])
        .find(|p| p.is_file())
}

pub struct Work {
    pub said: String,
    /// List price, when the worker reports it.
    pub usd: f64,
    pub end: End,
}

/// Lets the worker change files in the permitted folder. `note` adds to the permitted job,
/// for example the output of failed tests.
pub fn work(permit: &Permit, note: &str, stop: &AtomicBool, mut progress: impl FnMut(String)) -> Result<Work, String> {
    let Action::RunWorker { worker, folder, job } = permit.action() else {
        return Err("This permit is not for a coding worker.".into());
    };
    let exe = find(*worker).ok_or_else(|| format!("{} is not installed on this computer.", worker.name()))?;
    let mut cmd = Command::new(exe);
    match worker {
        // File tools only. No shell, no web, none of the user's own settings or connectors.
        Worker::Claude => cmd.args([
            "-p", "--output-format", "stream-json", "--verbose", "--restricted", "--strict-mcp-config",
            "--permission-mode", "acceptEdits", "--permission-prompts", "none", "--tools", "Read,Edit,Write,Glob,Grep",
            "--no-session-persistence",
        ]),
        Worker::Codex => cmd.args(["exec", "--json", "--sandbox", "workspace-write", "--skip-git-repo-check", "-"]),
    };
    cmd.current_dir(folder);
    process::clean_env(&mut cmd, false);

    let mut out = Work { said: String::new(), usd: 0.0, end: End::Stopped };
    let mut failed = false;
    let prompt = format!("{job}\n\n{note}\n\n{RULES}");
    let (end, text) = process::run(cmd, &prompt, stop, WORK_LIMIT, |line| {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        for part in v["message"]["content"].as_array().into_iter().flatten() {
            if let Some(f) = part["input"]["file_path"].as_str() {
                let name = Path::new(f).file_name().unwrap_or_default().to_string_lossy();
                progress(format!("{}: {name}", part["name"].as_str().unwrap_or("File")));
            }
        }
        if v["type"] == "result" {
            out.said = v["result"].as_str().unwrap_or("").into();
            out.usd = v["total_cost_usd"].as_f64().unwrap_or(0.0);
            failed = v["is_error"] == true;
        }
        if v["item"]["type"] == "agent_message" {
            out.said = v["item"]["text"].as_str().unwrap_or("").into(); // Codex
        }
    })?;
    out.end = end;
    if failed || matches!(end, End::Exit(c) if c != 0) {
        let tail: String = if out.said.is_empty() { text } else { out.said };
        return Err(format!("{} stopped with a problem: {}", worker.name(), last_lines(&tail, 6)));
    }
    Ok(out)
}

pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Size and time of every project file.
pub type Files = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

pub fn look(folder: &Path) -> Files {
    fn walk(top: &Path, dir: &Path, out: &mut Files) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() && !SKIP.contains(&&*e.file_name().to_string_lossy()) {
                walk(top, &path, out);
            } else if kind.is_file()
                && let Ok(m) = e.metadata()
            {
                out.insert(path.strip_prefix(top).unwrap_or(&path).into(), (m.len(), m.modified().ok()));
            }
        }
    }
    let mut out = Files::new();
    walk(folder, folder, &mut out);
    out
}

/// "new: a.py", "changed: b.py", "removed: c.py". Seen by us, not told by the worker.
pub fn changes(before: &Files, after: &Files) -> Vec<String> {
    let made = after.iter().filter_map(|(p, v)| match before.get(p) {
        None => Some(format!("new: {}", p.display())),
        Some(old) if old != v => Some(format!("changed: {}", p.display())),
        _ => None,
    });
    made.chain(before.keys().filter(|p| !after.contains_key(*p)).map(|p| format!("removed: {}", p.display()))).collect()
}

/// The project's own test command.
fn test_command(folder: &Path, files: &Files) -> Option<Vec<&'static str>> {
    if folder.join("Cargo.toml").exists() {
        return Some(vec!["cargo", "test"]);
    }
    if let Ok(text) = fs::read_to_string(folder.join("package.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&text)
        && v["scripts"]["test"].as_str().is_some_and(|t| !t.contains("no test specified"))
    {
        return Some(vec!["cmd", "/c", "npm", "test"]);
    }
    let is_test = |p: &PathBuf| {
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        n.ends_with(".py") && n.starts_with("test")
    };
    files.keys().any(is_test).then(|| {
        if files.keys().any(|p| is_test(p) && p.components().count() == 1) {
            vec!["python", "-m", "unittest", "discover"]
        } else {
            vec!["python", "-m", "unittest", "discover", "-s", "tests", "-t", "."]
        }
    })
}

pub struct Tests {
    pub command: String,
    pub passed: bool,
    pub end: End,
    pub output: String,
}

/// Runs the project's tests on a copy, boxed in. `helper` is mascotd, for its `run-low` command.
/// `None` when the project has no tests.
pub fn test(permit: &Permit, helper: &Path, stop: &AtomicBool) -> Result<Option<Tests>, String> {
    let Action::RunWorker { folder, .. } = permit.action() else {
        return Err("This permit is not for running project tests.".into());
    };
    let files = look(folder);
    let Some(command) = test_command(folder, &files) else { return Ok(None) };
    if files.values().map(|f| f.0).sum::<u64>() > MAX_COPY {
        return Err("The project is too big to test in a safe copy.".into());
    }
    let room = Room::new()?;
    let copy = || {
        for f in files.keys() {
            let to = room.0.join(f);
            fs::create_dir_all(to.parent().unwrap_or(&room.0))?;
            fs::copy(folder.join(f), to)?;
        }
        fs::create_dir_all(room.0.join(".tmp"))
    };
    copy().map_err(|e: std::io::Error| format!("I could not copy the project for a safe test: {e}"))?;

    let mut cmd = Command::new(helper);
    cmd.arg("run-low").args(command.iter().map(OsString::from)).current_dir(&room.0);
    process::clean_env(&mut cmd, true);
    for v in ["TEMP", "TMP", "npm_config_cache", "CARGO_HOME"] {
        cmd.env(v, room.0.join(".tmp"));
    }
    cmd.env("PYTHONDONTWRITEBYTECODE", "1").env("npm_config_update_notifier", "false").env("CI", "1");
    let (end, output) = process::run(cmd, "", stop, TEST_LIMIT, |_| {})?;
    // Python says 0 tests with a good exit code on old versions.
    let passed = end == End::Exit(0) && !output.contains("Ran 0 tests");
    let command = command.join(" ").replace("cmd /c ", "");
    Ok(Some(Tests { command, passed, end, output }))
}

/// A throwaway folder that boxed-in code may write to.
struct Room(PathBuf);

impl Room {
    fn new() -> Result<Room, String> {
        let nano = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("mascot-test-{}-{nano}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| format!("I could not make a safe test folder: {e}"))?;
        let room = Room(dir);
        set_label(&room.0, Label::Box)?;
        Ok(room)
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_what_changed_and_which_tests_to_run() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        fs::write(d.join("a.txt"), "1").unwrap();
        fs::write(d.join("b.txt"), "1").unwrap();
        let before = look(d);
        fs::write(d.join("a.txt"), "22").unwrap();
        fs::remove_file(d.join("b.txt")).unwrap();
        fs::create_dir_all(d.join("node_modules/x")).unwrap();
        fs::write(d.join("node_modules/x/y.js"), "").unwrap();
        fs::write(d.join("test_c.py"), "").unwrap();
        let after = look(d);
        assert_eq!(changes(&before, &after), ["changed: a.txt", "new: test_c.py", "removed: b.txt"]);

        assert_eq!(test_command(d, &after).unwrap()[0], "python");
        assert_eq!(test_command(d, &before), None);
        fs::write(d.join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        assert_eq!(test_command(d, &after).unwrap()[0], "python");
        fs::write(d.join("package.json"), r#"{"scripts":{"test":"node --test"}}"#).unwrap();
        assert_eq!(test_command(d, &after).unwrap()[3], "test");
    }
}
