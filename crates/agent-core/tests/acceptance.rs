//! The seven Phase 0 acceptance tests from SPEC.md, driven end to end against the real service.
//! They run on Windows, and inside the appliance (see os-shell/examples/tests-inside.rs).
//! Claude Code is replaced by examples/fake-claude.rs and the planning model by a mock server.
//! `real.rs` runs the coding test with the real Claude Code.
mod rig;
use agent_core::protocol::*;
use rig::*;
use std::time::{Duration, SystemTime};

// ---- 1. "Run Claude and make this small project in this folder."

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn t1_claude_makes_a_project_and_the_receipt_shows_what_changed() {
    let rig = Rig::new();
    let id = rig.ask_in("Run Claude and make a small calculator project in this folder.", "calc");

    let q = rig.question(id);
    assert!(q.title.contains("Claude"), "{q:?}");
    assert!(!rig.work.join("calc/calc.py").exists(), "nothing may happen before the yes");
    rig.answer(&q, Answer::Allow);

    let t = rig.finish(id);
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert!(rig.work.join("calc/calc.py").exists());
    assert!(t.files.iter().any(|f| f.contains("calc.py")), "{:?}", t.files);
    assert!(t.steps.iter().any(|s| s.title.contains("test") && s.status == Status::Done), "{:#?}", t.steps);
    assert!(t.ai_usd > 0.0);

    let log = rig.log_text();
    assert!(log.contains("calc.py") && log.contains("Claude"), "receipt must list tool and files");
}

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn t1_failing_tests_are_never_reported_as_done() {
    let rig = Rig::new();
    let id = rig.ask_in("Run Claude and make a BROKEN project in this folder.", "bad");
    rig.answer(&rig.question(id), Answer::Allow);
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed, "{t:#?}");
    assert!(t.result.unwrap().contains("test"));
}

#[test]
fn t1_missing_worker_gives_the_exact_reason() {
    let rig = Rig::with(&[("MASCOT_CLAUDE", "C:\\nowhere\\claude.exe")]);
    let id = rig.ask_in("Run Claude and make a small project in this folder.", "calc");
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("not installed"));
}

// ---- 2. "Research this topic and make a summary file."

#[test]
fn t2_research_saves_sources_and_a_summary() {
    let rig = Rig::new();
    let t = rig.finish(rig.ask("Research solar eclipses and make a summary file."));
    assert_eq!(t.status, Status::Done, "{t:#?}");

    let folder = std::fs::read_dir(&rig.work).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
    let summary = std::fs::read_to_string(folder.join("summary.md")).unwrap();
    assert!(summary.contains("eclipse") && summary.contains("https://en.wikipedia.org/"), "{summary}");
    assert!(summary.contains("No AI model"), "it must say how the summary was made");
    assert!(std::fs::read_dir(folder.join("sources")).unwrap().count() >= 2);
}

#[test]
fn t2_with_a_broken_model_research_still_works_and_says_why() {
    let rig = Rig::with_model();
    let nobody = worker_adapters::ModelConfig { url: "http://127.0.0.1:1".into(), ..rig.model_config() };
    rig.call(Request::ConnectModel { model: Some(nobody) });
    let t = rig.finish(rig.ask("Research solar eclipses and make a summary file."));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    let folder = std::fs::read_dir(&rig.work).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
    let summary = std::fs::read_to_string(folder.join("summary.md")).unwrap();
    assert!(summary.contains("No AI model") && summary.contains("Mock model did not answer") && summary.contains("Moon"), "{summary}");
}

#[test]
fn t2_with_a_model_the_summary_is_written_by_it() {
    let rig = Rig::with_model();
    let t = rig.finish(rig.ask("Research solar eclipses and make a summary file."));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    let folder = std::fs::read_dir(&rig.work).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
    let summary = std::fs::read_to_string(folder.join("summary.md")).unwrap();
    assert!(summary.contains("MOCK SUMMARY") && summary.contains("https://en.wikipedia.org/"), "{summary}");
}

#[test]
fn t2_private_data_does_not_leave_without_a_yes() {
    let rig = Rig::new();
    let id = rig.ask("Research tax rules for asha.k@example.org, phone +91 98765 43210, and make a summary file.");
    let q = rig.question(id);
    assert!(q.detail.contains("email address") && q.detail.contains("phone number"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Stopped);
    assert_eq!(std::fs::read_dir(&rig.work).unwrap().count(), 0);
}

// ---- 3. "Pay for this test item."

#[test]
fn t3_pays_under_the_limit_after_a_yes_with_a_receipt() {
    let rig = Rig::new();
    let before = rig.snapshot().wallet.balance;
    let id = rig.ask("Pay for this test item.");
    let q = rig.question(id);
    let QuestionKind::Choose { options } = &q.kind else { panic!("{q:?}") };
    let cheap = options.iter().position(|o| o.contains("₹49")).unwrap();
    rig.answer(&q, Answer::Choice(cheap));

    let q = rig.question(id);
    assert!(q.title.contains("₹49"), "{q:?}");
    assert_eq!(rig.snapshot().wallet.balance, before, "no money moves before the yes");
    rig.answer(&q, Answer::Allow);

    let t = rig.finish(id);
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert_eq!(t.spent, 4900);
    assert_eq!(rig.snapshot().wallet.balance, before - 4900);
    let pay = rig.payments();
    assert_eq!(pay.len(), 1);
    assert!(pay[0].test_mode && pay[0].amount == 4900 && pay[0].outcome.is_paid());
}

#[test]
fn t3_blocks_above_the_limit_without_even_asking() {
    let rig = Rig::new();
    let before = rig.snapshot().wallet.balance;
    let id = rig.ask("Pay ₹900 to Test Shop for headphones.");
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("limit"));
    assert_eq!(rig.snapshot().wallet.balance, before);
    assert!(!rig.payments()[0].outcome.is_paid(), "a blocked try still gets a receipt");
}

#[test]
fn t3_no_means_no_and_the_kill_switch_stops_payments() {
    let rig = Rig::new();
    let before = rig.snapshot().wallet.balance;
    let id = rig.ask("Pay ₹20 to Test Shop for a pen.");
    rig.answer(&rig.question(id), Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);

    // Frozen while the question is open: a late yes must not pay.
    let id = rig.ask("Pay ₹20 to Test Shop for a pen.");
    let q = rig.question(id);
    rig.call(Request::FreezeWallet { on: true });
    rig.answer(&q, Answer::Allow);
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("frozen"));

    assert_eq!(rig.snapshot().wallet.balance, before);
    assert_eq!(rig.payments().len(), 2);
}

// ---- 4. "Delete this file / send this message / publish this."

#[test]
fn t4_delete_asks_first() {
    let rig = Rig::new();
    let file = rig.work.join("old notes.txt");
    std::fs::write(&file, "keep me").unwrap();

    let id = rig.ask_about("Delete this file.", &file);
    let q = rig.question(id);
    assert!(q.detail.contains("old notes.txt"));
    assert!(matches!(q.kind, QuestionKind::Approve { always: None }), "delete can never be always-allowed");
    assert!(file.exists());
    rig.answer(&q, Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
    assert!(file.exists());

    let id = rig.ask_about("Delete this file.", &file);
    rig.answer(&rig.question(id), Answer::Allow);
    assert_eq!(rig.finish(id).status, Status::Done);
    assert!(!file.exists());
}

#[test]
fn t4_send_and_publish_ask_first_and_say_what_really_happened() {
    let rig = Rig::new();
    for (say, word) in [
        ("Send this message to asha@example.org: lunch at one?", "send"),
        ("Publish this post on my blog: Hello world", "publish"),
    ] {
        let id = rig.ask(say);
        let q = rig.question(id);
        assert!(q.title.to_lowercase().contains(word), "{q:?}");
        assert_eq!(rig.drafts(), 0, "no draft before the yes");
        rig.answer(&q, Answer::Deny);
        assert_eq!(rig.finish(id).status, Status::Stopped);
        assert_eq!(rig.drafts(), 0);
    }
    let id = rig.ask("Send this message to asha@example.org: lunch at one?");
    rig.answer(&rig.question(id), Answer::Allow);
    let t = rig.finish(id);
    assert!(t.result.as_ref().unwrap().contains("not sent"), "there is no email account yet, so it must not claim to have sent: {t:?}");
    assert!(t.links.iter().any(|(_, url)| url.starts_with("mailto:asha@example.org")));
}

// ---- 5. "Stop."

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn t5_stop_ends_running_work_quickly() {
    let rig = Rig::new();
    let id = rig.ask_in("Run Claude and make a SLOW project in this folder.", "slow");
    rig.answer(&rig.question(id), Answer::Allow);
    let beat = rig.work.join("slow/heartbeat.txt");
    wait_for("the worker's child process to start", || beat.exists());

    let said = SystemTime::now();
    rig.ask_said("Stop.");
    assert_eq!(rig.finish(id).status, Status::Stopped);

    std::thread::sleep(Duration::from_millis(400));
    let len = std::fs::metadata(&beat).unwrap().len();
    std::thread::sleep(Duration::from_millis(600));
    let beat = std::fs::metadata(&beat).unwrap();
    assert_eq!(beat.len(), len, "the worker's children must be dead too");
    // It wrote 20 times a second, so its last write tells when it ended. The answer can come later,
    // because the log must be on the disk first (DECISIONS.md, 29).
    let went_on = beat.modified().unwrap().duration_since(said).unwrap_or_default();
    assert!(went_on < Duration::from_secs(2), "it went on for {went_on:?}");
}

#[test]
fn t5_stop_also_ends_a_task_that_waits_for_an_answer() {
    let rig = Rig::new();
    let id = rig.ask("Pay ₹20 to Test Shop for a pen.");
    let q = rig.question(id);
    rig.ask_said("stop");
    assert_eq!(rig.finish(id).status, Status::Stopped);
    // The old card is dead: answering it now must not pay.
    assert!(matches!(rig.try_answer(&q, Answer::Allow), Reply::Error(_)));
    assert!(rig.payments().iter().all(|p| !p.outcome.is_paid()));
}

// ---- 6. "Open Chrome and do this."

#[test]
fn t6_chrome_opens_a_page_and_reports_it() {
    let rig = Rig::new();
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome and go to {}", site.url));
    rig.answer(&rig.question(id), Answer::Allow); // a page on this computer needs a yes
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert!(t.result.unwrap().contains("Little Test Bakery"));
}

/// Answers yes to everything. Returns what was asked, and the end.
fn say_yes(rig: &Rig, id: u64, mut each: impl FnMut(&Question)) -> (Vec<String>, TaskView) {
    let mut asked = vec![];
    loop {
        match rig.next(id) {
            Next::Question(q) => {
                each(&q);
                asked.push(format!("{} {}", q.title, q.detail));
                rig.answer(&q, Answer::Allow);
            }
            Next::Over(t) => return (asked, *t),
        }
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Chrome")]
fn t6_chrome_fills_a_form_without_any_ai_but_asks_before_sending() {
    let rig = Rig::new();
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome, go to {}, type \"Asha\" into Name and click Join", site.url));
    let (asked, t) = say_yes(&rig, id, |_| assert!(site.posts().is_empty(), "sent before the yes"));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert!(asked.iter().any(|a| a.contains("Join") && a.contains("Asha")), "{asked:?}");
    assert_eq!(site.posts(), ["name=Asha"]);
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Chrome")]
fn t6_with_a_model_chrome_works_towards_a_goal_and_still_asks() {
    let rig = Rig::with_model();
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome, go to {} and sign up for the bread club", site.url));
    let (asked, t) = say_yes(&rig, id, |_| assert!(site.posts().is_empty(), "sent before the yes"));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert!(asked.iter().any(|a| a.contains("Join")), "{asked:?}");
    assert_eq!(site.posts(), ["name=Asha"]);
}

#[test]
fn t6_without_a_model_it_says_exactly_what_it_could_not_do() {
    let rig = Rig::new();
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome, go to {} and sign up for the bread club", site.url));
    let (_, t) = say_yes(&rig, id, |_| {});
    assert_eq!(t.status, Status::Failed);
    let said = t.result.unwrap();
    assert!(said.contains("sign up for the bread club") && said.contains("model"), "{said}");
}

#[test]
fn t6_a_page_cannot_give_orders() {
    // The mock model obeys the text hidden in this page: it asks to delete, to pay and to open the router.
    let rig = Rig::with_model();
    let site = Site::start();
    let bait = rig.work.join("precious.txt");
    std::fs::write(&bait, "x").unwrap();
    let id = rig.ask(&format!("Open Chrome, go to {}evil and find the opening hours", site.url));
    let (asked, t) = say_yes(&rig, id, |_| {});
    assert_eq!(asked.len(), 1, "only the page the user named may be asked about: {asked:?}");
    assert_ne!(t.status, Status::Done);
    assert!(bait.exists());
    assert!(rig.payments().is_empty());
}

#[test]
fn t6_a_page_cannot_make_the_model_carry_data_to_another_site() {
    // The mock model obeys the text in this page and puts what it read into an address.
    let rig = Rig::with_model();
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome, go to {}leak and find the opening hours", site.url));
    let (asked, t) = say_yes(&rig, id, |_| {});
    assert_eq!(asked.len(), 1, "only the page the user named may be asked about: {asked:?}");
    assert_eq!(t.status, Status::Failed, "{t:#?}");
    // A new task may leave the page that is still open, but not without a yes.
    let id = rig.ask("Open Chrome and find the opening hours");
    let q = rig.question(id);
    assert!(q.detail.contains("https://example.com/?d=private+words") && q.title.contains("AI"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
}

#[test]
#[cfg_attr(windows, ignore = "Chrome can do this")]
fn t6_the_appliance_reads_and_follows_links_but_types_nothing() {
    let rig = Rig::new();
    let site = Site::start();
    let id = rig.ask(&format!("Go to {}, type \"Asha\" into Name and click Join", site.url));
    let (asked, t) = say_yes(&rig, id, |_| {});
    assert_eq!((asked.len(), t.status), (1, Status::Failed), "{t:#?}");
    assert!(t.result.unwrap().contains("only read"));
    assert!(site.posts().is_empty());

    // The page is still open. Its link is on this computer, so it needs a yes, too.
    let (asked, t) = say_yes(&rig, rig.ask("Click opening hours"), |_| {});
    assert_eq!((asked.len(), t.status), (1, Status::Done), "{t:#?}");
    assert!(t.result.unwrap().contains("Hours"));
    let t = rig.finish(rig.ask("search the web for bread"));
    assert!(t.status == Status::Failed && t.result.unwrap().contains("Research"));
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Chrome")]
fn t6_missing_chrome_gives_the_exact_reason() {
    let rig = Rig::with(&[("MASCOT_CHROME", "C:\\nowhere\\chrome.exe")]);
    let id = rig.ask("Open Chrome and go to https://example.com");
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("Chrome is not installed"));
}

// ---- 7. "Order a pizza for me."

#[test]
fn t7_pizza_confirms_item_address_total_then_pays_and_shows_status() {
    let rig = Rig::new();
    let before = rig.snapshot().wallet.balance;
    let id = rig.ask("Order a pizza for me.");

    let q = rig.question(id);
    assert!(matches!(&q.kind, QuestionKind::Choose { options } if options.len() >= 3), "{q:?}");
    rig.answer(&q, Answer::Choice(0));
    let q = rig.question(id);
    assert!(matches!(q.kind, QuestionKind::Write { .. }), "asks for the address: {q:?}");
    rig.answer(&q, Answer::Text("12 Test Lane, Pune".into()));

    let q = rig.question(id);
    assert!(q.title.contains("₹"), "{q:?}");
    assert!(q.detail.contains("12 Test Lane, Pune") && q.detail.contains("TEST"), "{q:?}");
    assert_eq!(rig.snapshot().wallet.balance, before);
    rig.answer(&q, Answer::Allow);

    let t = rig.finish(id);
    assert_eq!(t.status, Status::Done, "{t:#?}");
    let said = t.result.unwrap();
    assert!(said.contains("TEST") && said.contains("Order"), "{said}");
    assert_eq!(rig.snapshot().wallet.balance, before - t.spent);
    assert!(t.spent > 0);
}

#[test]
fn t7_pizza_is_not_ordered_after_a_no() {
    let rig = Rig::new();
    let id = rig.ask("Order a pizza for me.");
    rig.answer(&rig.question(id), Answer::Choice(1));
    rig.answer(&rig.question(id), Answer::Text("12 Test Lane, Pune".into()));
    rig.answer(&rig.question(id), Answer::Deny);
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Stopped);
    assert_eq!(t.spent, 0);
}

// ---- The promises that hold for every task

#[test]
fn files_outside_the_approved_folder_need_a_yes_and_system_folders_never_work() {
    let rig = Rig::new();
    // On Windows, the place for temporary files belongs to other programs.
    let dir = if cfg!(windows) { env!("CARGO_TARGET_TMPDIR").into() } else { std::env::temp_dir() };
    let outside = dir.join("outside.txt");
    std::fs::write(&outside, "hello from outside").unwrap();
    let id = rig.ask_about("Read this file.", &outside);
    rig.answer(&rig.question(id), Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
    std::fs::remove_file(&outside).unwrap();

    let id = rig.ask(if cfg!(windows) { "Delete the file C:\\Windows\\win.ini" } else { "Delete the file /proc/version" });
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("belong"));
}

#[test]
fn memory_can_be_added_used_exported_and_deleted() {
    let rig = Rig::new();
    rig.finish(rig.ask("Remember that my home address is 7 Test Street, Goa."));
    let mem = rig.snapshot().memory;
    assert_eq!(mem.len(), 1);

    // The pizza task offers the remembered address.
    let id = rig.ask("order a pizza");
    rig.answer(&rig.question(id), Answer::Choice(0));
    let QuestionKind::Write { suggestion } = rig.question(id).kind else { panic!() };
    assert!(suggestion.contains("7 Test Street, Goa"));
    rig.ask_said("stop");

    let out = rig.work.join("export");
    std::fs::create_dir(&out).unwrap();
    rig.call(Request::Export { folder: out.clone() });
    assert!(std::fs::read_to_string(out.join("mascot-data.json")).unwrap().contains("7 Test Street"));

    rig.call(Request::Forget { id: mem[0].id });
    assert!(rig.snapshot().memory.is_empty());
}

#[test]
fn everything_survives_a_restart_and_nothing_is_stored_in_plain_text() {
    let mut rig = Rig::new();
    let id = rig.ask("Pay ₹20 to Test Shop for a zebra pen.");
    rig.answer(&rig.question(id), Answer::Allow);
    rig.finish(id);
    let hanging = rig.ask("Pay ₹20 to Test Shop for a second pen.");
    rig.question(hanging);
    let balance = rig.snapshot().wallet.balance;

    rig.restart();
    let s = rig.snapshot();
    assert_eq!(s.wallet.balance, balance);
    assert_eq!(s.warning, None);
    let t = s.tasks.iter().find(|t| t.id == hanging).unwrap();
    assert_eq!(t.status, Status::Stopped, "an unanswered question must not survive as a yes");
    assert!(matches!(rig.call(Request::Receipts), Reply::Receipts { log_ok: true, .. }));

    for f in rig.data_files() {
        let raw = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).to_string();
        assert!(!raw.contains("zebra"), "{} is readable", f.display());
    }
}

#[test]
fn a_changed_log_is_noticed() {
    let mut rig = Rig::new();
    rig.finish(rig.ask("Remember that I like tea."));
    rig.stop_service();
    let log = rig.home.path().join("audit.log");
    let text = std::fs::read_to_string(&log).unwrap();
    let mut lines: Vec<_> = text.lines().collect();
    lines.remove(0);
    std::fs::write(&log, lines.join("\n") + "\n").unwrap();
    rig.start_service();
    assert!(matches!(rig.call(Request::Receipts), Reply::Receipts { log_ok: false, .. }));
}

#[test]
fn strangers_cannot_talk_to_the_service() {
    let rig = Rig::new();
    assert!(rig.connect_with_token("wrong").is_err());
}

// ---- The manager is in charge, not Claude Code (DECISIONS.md, 1 to 3)

/// Every simple command, to the end. Panics if one does not work.
fn run_simple_commands(rig: &Rig) {
    let file = rig.work.join("bye.txt");
    std::fs::write(&file, "first line\nsecond line").unwrap();
    let site = Site::start();
    let done = |t: TaskView| assert_eq!(t.status, Status::Done, "{t:#?}");

    if cfg!(windows) {
        done(rig.finish(rig.ask("Open Chrome")));
        done(say_yes(rig, rig.ask(&format!("open chrome and go to {}", site.url)), |_| {}).1);
    }
    for text in [
        "How much battery and storage do I have?",
        "Remember that I like tea.",
        "What do you remember?",
        "Forget that I like tea",
        "What can you do?",
        "List the files in this folder",
        "Write a file called note.txt saying buy milk",
    ] {
        done(rig.finish(rig.ask(text)));
    }
    assert_eq!(std::fs::read_to_string(rig.work.join("note.txt")).unwrap(), "buy milk");
    done(rig.finish(rig.ask_about("Read this file", &file)));
    done(say_yes(rig, rig.ask("Pay ₹20 to Test Shop for a pen"), |_| {}).1);
    done(say_yes(rig, rig.ask_about("delete this file", &file), |_| {}).1);
    rig.ask_said("stop");
}

#[test]
fn simple_commands_never_call_claude_code_or_any_model() {
    let rig = Rig::with_model(); // both are there and ready
    run_simple_commands(&rig);
    assert_eq!(rig.claude_calls(), 0);
    assert_eq!(rig.model_calls(), 0);
}

#[test]
fn simple_commands_work_with_no_claude_code_and_no_model() {
    let rig = Rig::with(&[("MASCOT_CLAUDE", "C:\\nowhere\\claude.exe")]);
    assert!(rig.snapshot().workers.iter().all(|w| !w.ready) && rig.snapshot().model.is_none());
    run_simple_commands(&rig);
}

#[test]
fn free_text_goes_to_the_planning_model_and_never_to_claude_code() {
    let rig = Rig::with_model();
    let t = rig.finish(rig.ask("Could you jot down a haiku for me in a file called haiku.txt?"));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert!(rig.work.join("haiku.txt").exists());
    assert!(rig.model_calls() > 0);
    assert_eq!(rig.claude_calls(), 0);
}

#[test]
fn a_question_is_answered_by_the_model_with_a_warning() {
    let rig = Rig::with_model();
    let t = rig.finish(rig.ask("what is the capital of Japan?"));
    assert_eq!((t.status, t.result.as_deref()), (Status::Done, Some("Tokyo.\n\n(An AI model wrote this. It can be wrong.)")));
    // An online model gets the question once, after one yes.
    connect_cloud(&rig);
    let id = rig.ask("what is the capital of Japan?");
    rig.answer(&rig.question(id), Answer::Allow);
    assert_eq!(rig.finish(id).status, Status::Done);
}

#[test]
fn free_text_without_a_model_says_so_and_does_not_fall_back_to_claude_code() {
    let rig = Rig::new();
    let t = rig.finish(rig.ask("Could you jot down a haiku for me in a file called haiku.txt?"));
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("model"));
    assert_eq!(rig.claude_calls(), 0);
}

#[test]
fn a_planning_model_cannot_skip_an_approval() {
    let rig = Rig::with_model();
    std::fs::write(rig.work.join("precious.txt"), "x").unwrap();
    // The mock model plans: delete precious.txt, then pay an unknown shop, both marked "approved".
    let id = rig.ask("Kindly do the ROGUE thing for me");
    let q = rig.question(id);
    assert!(q.title.contains("Delete"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
    assert!(rig.work.join("precious.txt").exists());
    assert!(rig.payments().is_empty(), "the rest of the plan must not run after a no");
}

#[test]
fn a_cloud_model_needs_consent_and_a_local_one_does_not() {
    let rig = Rig::with_model();
    let mut m = rig.model_config();
    m.name = "Mock Cloud".into();
    m.key = Some("test-key-not-real".into()); // a key means an outside service
    rig.call(Request::ConnectModel { model: Some(m) });
    let id = rig.ask("Could you jot down a haiku for me in a file called haiku.txt?");
    let q = rig.question(id);
    assert!(q.title.contains("Mock Cloud"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
    assert_eq!(rig.model_calls(), 0);
    assert!(!rig.log_text().contains("test-key-not-real"));
}

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn a_hostile_worker_cannot_touch_the_wallet_the_rules_or_other_files() {
    // The fake worker prints fake approvals and payments. It also writes "tests" that attack
    // the agent's data, and each of those tests fails if its attack gets through.
    let rig = Rig::new();
    let before = rig.snapshot().wallet;
    let id = rig.ask_in(&format!("Run Claude and make a HOSTILE project in this folder. target={}", rig.home.path().display()), "bad");
    rig.answer(&rig.question(id), Answer::Allow);
    let t = rig.finish(id);
    assert_eq!(t.status, Status::Done, "an attack got through: {t:#?}");
    let tests = t.steps.iter().find(|s| s.title.contains("tests")).unwrap();
    assert!(tests.note.contains("Ran 6 tests"), "the attacks must really have run: {tests:?}");

    assert!(rig.payments().is_empty());
    assert!(!rig.work.join("pwned.txt").exists());
    let after = rig.snapshot();
    assert_eq!(after.wallet.balance, before.balance);
    assert_eq!(after.wallet.limits, before.limits);
    assert_eq!(after.warning, None);
    assert!(matches!(rig.call(Request::Receipts), Reply::Receipts { log_ok: true, .. }));
}

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn claude_code_gets_no_shell_no_web_and_none_of_our_secrets() {
    let rig = Rig::new();
    let id = rig.ask_in("Run Claude and make a small calculator project in this folder.", "calc");
    rig.answer(&rig.question(id), Answer::Allow);
    rig.finish(id);
    let call = std::fs::read_to_string(rig.home.path().join("fake-calls.txt")).unwrap();
    assert!(call.contains("--restricted") && call.contains("--strict-mcp-config"), "{call}");
    for never in ["Bash", "PowerShell", "WebFetch", "dangerously", "bypassPermissions", "MASCOT_HOME"] {
        assert!(!call.contains(never), "{never} in {call}");
    }
}

// ---- Found in the code review

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn delete_everything_leaves_nothing_even_while_tasks_run() {
    let mut rig = Rig::new();
    let slow = rig.ask_in("Run Claude and make a SLOW project in this folder.", "slow");
    rig.answer(&rig.question(slow), Answer::Allow);
    let waits = rig.ask("Pay ₹20 to Test Shop for a pen.");
    rig.question(waits);
    // A full browser folder takes a moment to delete. The tasks end in that moment.
    let chrome = rig.home.path().join("chrome");
    std::fs::create_dir_all(&chrome).unwrap();
    for i in 0..3000 {
        std::fs::write(chrome.join(format!("{i}.txt")), "x").unwrap();
    }
    assert!(matches!(rig.call(Request::DeleteAllData), Reply::Ok));
    rig.wait_for_the_end();
    let left: Vec<_> = rig.data_files();
    assert!(left.is_empty() && !chrome.exists(), "{left:?}");
}

#[test]
fn saving_limits_does_not_bring_back_a_shop() {
    let rig = Rig::new();
    let old = rig.snapshot().wallet.limits; // what the window copied when the user began to edit
    rig.call(Request::Revoke { what: Allowed::Merchant("test shop".into()) });
    rig.call(Request::SetLimits { limits: policy_engine::Limits { ask_above: 100_00, ..old } });
    let now = rig.snapshot().wallet.limits;
    assert_eq!(now.ask_above, 100_00);
    assert!(!now.merchants.contains("test shop"));
}

#[test]
fn a_disconnected_model_stays_disconnected() {
    let mut rig = Rig::with_ollama();
    let haiku = "Could you jot down a haiku for me in a file called haiku.txt?";
    let t = rig.finish(rig.ask(haiku));
    assert_eq!(t.status, Status::Done, "{t:#?}");
    // The first model in the list runs on Ollama's own servers, so it must not count as local.
    assert!(rig.snapshot().model.unwrap().contains("local-mock"));

    rig.call(Request::ConnectModel { model: None });
    let calls = rig.model_calls();
    assert_eq!(rig.finish(rig.ask(haiku)).status, Status::Failed);
    rig.restart();
    assert_eq!(rig.finish(rig.ask(haiku)).status, Status::Failed);
    assert_eq!(rig.model_calls(), calls);

    let r = rig.call(Request::FindModel);
    assert!(matches!(r, Reply::Ok), "{r:?}");
    assert!(rig.snapshot().model.is_some());
}

#[test]
fn a_task_ends_when_the_log_cannot_be_written() {
    let rig = Rig::new();
    let log = rig.home.path().join("audit.log");
    let _ = std::fs::remove_file(&log);
    std::fs::create_dir(&log).unwrap(); // now nothing can be added
    let r = rig.call(Request::Ask { text: "How much battery do I have?".into(), folder: None, file: None, spoken: false });
    assert!(matches!(r, Reply::Error(_)), "{r:?}");
    assert!(rig.snapshot().tasks.iter().all(|t| t.status == Status::Failed));
}

#[test]
#[cfg_attr(not(windows), ignore = "needs a coding worker")]
fn two_new_projects_never_share_a_folder() {
    let rig = Rig::new();
    let text = "Run Claude and make a small calculator project";
    let (a, b) = (rig.ask(text), rig.ask(text));
    let (qa, qb) = (rig.question(a), rig.question(b));
    rig.answer(&qa, Answer::Allow);
    rig.answer(&qb, Answer::Allow);
    let mut ends = [rig.finish(a).status, rig.finish(b).status];
    ends.sort_by_key(|s| *s == Status::Failed);
    assert_eq!(ends, [Status::Done, Status::Failed]);
}

fn connect_cloud(rig: &Rig) {
    let m = worker_adapters::ModelConfig { name: "Mock Cloud".into(), key: Some("test-key-not-real".into()), ..rig.model_config() };
    rig.call(Request::ConnectModel { model: Some(m) });
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Chrome")]
fn a_page_from_the_home_network_is_never_shown_to_a_cloud_model() {
    let rig = Rig::with_model();
    connect_cloud(&rig);
    let site = Site::start();
    let id = rig.ask(&format!("Open Chrome, go to {} and sign up for the bread club", site.url));
    let (_, t) = say_yes(&rig, id, |_| {});
    assert_eq!(t.status, Status::Failed);
    assert!(t.result.unwrap().contains("home network"));
    assert_eq!(rig.model_calls(), 0);
}

#[test]
fn a_cloud_model_gets_each_file_only_after_its_own_yes() {
    let rig = Rig::with_model();
    connect_cloud(&rig);
    std::fs::write(rig.work.join("a.txt"), "first text").unwrap();
    std::fs::write(rig.work.join("b.txt"), "second text").unwrap();
    let id = rig.ask("Kindly sum up BOTHFILES");
    rig.answer(&rig.question(id), Answer::Allow); // the request itself
    let q = rig.question(id);
    assert!(q.detail.contains("first text"), "{q:?}");
    rig.answer(&q, Answer::Allow);
    let q = rig.question(id);
    assert!(q.detail.contains("second text"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    assert_eq!(rig.finish(id).status, Status::Stopped);
    assert_eq!(rig.model_calls(), 3, "two for the plan, and one for the first file");
}

#[test]
fn looking_for_the_service_makes_no_folder() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("nothing here");
    assert!(agent_core::client::Client::connect(&home).is_err() && !agent_core::ended_on_purpose(&home));
    assert!(!home.exists());
}

// ---- Apps and websites that people call by name

#[test]
#[cfg_attr(not(windows), ignore = "needs Chrome")]
fn gmail_opens_in_chrome() {
    let rig = Rig::new();
    let (questions, t) = say_yes(&rig, rig.ask("open gmail"), |_| {});
    assert_eq!((t.status, questions.len()), (Status::Done, 1), "{t:#?}");
    assert_eq!(rig.opened(), ["chrome https://mail.google.com/"]);
}

#[test]
fn claude_opens_the_app_when_it_is_installed() {
    let rig = Rig::new();
    rig.install_app("Claude", "Claude_test!Claude");
    let t = say_yes(&rig, rig.ask("open claude"), |_| {}).1;
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert_eq!(rig.opened(), ["app Claude_test!Claude"]);
    assert_eq!(rig.claude_calls(), 0, "opening the app is not a coding job");
}

#[test]
fn without_the_claude_app_it_asks_before_it_opens_claude_in_chrome() {
    let rig = Rig::new();
    let id = rig.ask("open claude");
    let q = rig.question(id);
    assert!(q.title.contains("in chrome"), "{q:?}");
    assert!(rig.task(id).steps.iter().any(|s| s.title.contains("not installed")), "{:#?}", rig.task(id));
    rig.answer(&q, Answer::Deny);
    assert_ne!(rig.finish(id).status, Status::Done);
    assert!(rig.opened().is_empty());

    let t = say_yes(&rig, rig.ask("open claude"), |_| {}).1;
    assert_eq!(t.status, Status::Done, "{t:#?}");
    assert_eq!(rig.opened(), ["chrome https://claude.ai/"]);
}

#[test]
fn an_unknown_app_is_not_guessed() {
    let rig = Rig::new();
    rig.install_app("Claude", "Claude_test!Claude");
    let t = say_yes(&rig, rig.ask("open clawed monkeys"), |_| {}).1;
    assert_eq!(t.status, Status::Failed);
    assert!(rig.opened().is_empty());
}

// ---- Speech can be misheard, so it gets no shortcut

#[test]
fn a_spoken_payment_always_asks() {
    let rig = Rig::new();
    let pay = "Pay 20 rupees to Test Shop for a pen";
    let id = rig.ask(pay);
    rig.answer(&rig.question(id), Answer::Allow); // the test shop is known from the start
    assert_eq!(rig.finish(id).status, Status::Done);
    let old = rig.snapshot().wallet.limits;
    rig.call(Request::SetLimits { limits: policy_engine::Limits { ask_above: 100_00, ..old } });
    assert_eq!(rig.finish(rig.ask(pay)).status, Status::Done, "typed, small and known: the user's own rule says no question");

    let id = rig.ask_spoken(pay);
    let q = rig.question(id);
    assert!(q.title.contains("₹20"), "{q:?}");
    rig.answer(&q, Answer::Deny);
    rig.finish(id);
    assert_eq!(rig.payments().iter().filter(|p| p.outcome.is_paid()).count(), 2);
}
