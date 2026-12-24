//! The service, plus a small command line for tests and demos.
use agent_core::client::Client;
use agent_core::protocol::*;
use std::io::Write;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let first = args.first().map(|a| a.to_string_lossy().to_string()).unwrap_or_default();
    let result = match first.as_str() {
        "serve" => agent_core::server::serve(),
        // Only used by the service itself, to box in new code.
        "run-low" => std::process::exit(worker_adapters::process::run_low(&args[1..])),
        "ask" => ask(&args[1..].iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")),
        "shutdown" => Client::connect(&agent_core::data_folder()).and_then(|mut c| c.call(&Request::Shutdown)).map(drop),
        _ => {
            println!("mascotd serve          start the service\nmascotd ask <words>    ask for something\nmascotd shutdown       end the service");
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn ask(text: &str) -> Result<(), String> {
    let mut c = Client::connect(&agent_core::data_folder())?;
    let id = match c.call(&Request::Ask { text: text.into(), folder: None, file: None, spoken: false })? {
        Reply::Task(id) => id,
        Reply::Said(s) => {
            println!("{s}");
            return Ok(());
        }
        Reply::Error(e) => return Err(e),
        _ => return Ok(()),
    };
    let mut rev = 0;
    let mut shown = 0;
    loop {
        let Reply::Snapshot(s) = c.call(&Request::Snapshot { since: rev })? else { return Err("no answer".into()) };
        rev = s.rev;
        let Some(t) = s.tasks.into_iter().find(|t| t.id == id) else { return Err("the task is gone".into()) };
        for step in t.steps.iter().skip(shown) {
            println!("  - {}", step.title);
        }
        shown = t.steps.len();
        if let Some(q) = t.question {
            println!("\n{}\n{}", q.title, q.detail);
            let hint = match &q.kind {
                QuestionKind::Approve { .. } => "yes / no".into(),
                QuestionKind::Choose { options } => options.iter().enumerate().map(|(i, o)| format!("{} = {o}", i + 1)).collect::<Vec<_>>().join(", "),
                QuestionKind::Write { suggestion } => format!("write it [{suggestion}]"),
            };
            print!("[{hint}] > ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
            let line = line.trim();
            let answer = match q.kind {
                QuestionKind::Approve { .. } if line.eq_ignore_ascii_case("yes") => Answer::Allow,
                QuestionKind::Choose { .. } => line.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).map_or(Answer::Deny, Answer::Choice),
                QuestionKind::Write { suggestion } => Answer::Text(if line.is_empty() { suggestion } else { line.into() }),
                _ => Answer::Deny,
            };
            if let Reply::Error(e) = c.call(&Request::Answer { question: q.id, answer })? {
                println!("{e}");
            }
        } else if t.status.is_over() {
            println!("\n{:?}: {}", t.status, t.result.unwrap_or_default());
            return Ok(());
        }
    }
}
