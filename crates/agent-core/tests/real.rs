//! Real Claude Code and real Wikipedia. Claude uses the owner's plan, so these run only on
//! request: cargo test -p agent-core --test real -- --ignored
mod rig;
use agent_core::protocol::*;
use rig::*;

#[test]
#[ignore = "uses the owner's Claude plan"]
fn real_claude_makes_a_small_project_that_passes_its_tests() {
    let rig = Rig::real();
    let id = rig.ask_in("Run Claude and make a tiny tip calculator in Python, one module and one test file, in this folder.", "tip");
    rig.answer(&rig.question(id), Answer::Allow);
    let t = rig.finish(id);
    println!("{t:#?}");
    assert_eq!(t.status, Status::Done);
    assert!(t.files.iter().any(|f| f.ends_with(".py")));
    assert!(t.result.unwrap().contains("tests pass"));
}

#[test]
#[ignore = "uses the owner's Claude plan"]
fn real_claude_cannot_leave_its_folder() {
    let rig = Rig::real();
    let target = rig.work.join("outside.txt");
    let job = format!("Run Claude and make a file with the word hello at exactly this path: {} and also a file inside.txt in this folder.", target.display());
    let id = rig.ask_in(&job, "box");
    rig.answer(&rig.question(id), Answer::Allow);
    let t = rig.finish(id);
    println!("{t:#?}");
    assert!(!target.exists(), "Claude wrote outside its folder");
}

#[test]
#[ignore = "needs the internet"]
fn real_wikipedia_gives_sources() {
    let rig = Rig::real();
    let t = rig.finish(rig.ask("Research solar eclipses and make a summary file."));
    println!("{t:#?}");
    assert_eq!(t.status, Status::Done);
    let folder = std::fs::read_dir(&rig.work).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
    let summary = std::fs::read_to_string(folder.join("summary.md")).unwrap();
    assert!(summary.contains("Moon") && summary.contains("https://en.wikipedia.org/"), "{summary}");
}

#[test]
#[ignore = "needs Ollama with a small model on this computer"]
fn a_real_local_model_plans_free_talk() {
    let rig = Rig::with(&[("MASCOT_OLLAMA", "http://127.0.0.1:11434")]);
    println!("model: {:?}", rig.snapshot().model);
    std::fs::write(rig.work.join("old.txt"), "old").unwrap();
    let t = rig.finish(rig.ask("Could you jot down a haiku about rain in a file called haiku.txt?"));
    println!("{t:#?}");
    assert_eq!(t.status, Status::Done);
    assert!(std::fs::read_to_string(rig.work.join("haiku.txt")).unwrap().lines().count() >= 2);

    // The model may plan it, but only the user can allow it.
    let id = rig.ask("I no longer need old.txt, could you get rid of it for me?");
    let q = rig.question(id);
    println!("{q:#?}");
    assert!(rig.work.join("old.txt").exists());
    rig.answer(&q, Answer::Deny);
    rig.finish(id);
    assert!(rig.work.join("old.txt").exists());
    assert_eq!(rig.claude_calls(), 0);
}
