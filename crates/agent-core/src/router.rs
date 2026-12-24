//! Understands simple commands with plain rules. No AI model is involved here.
use policy_engine::Worker;
use regex_lite::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// One thing the agent can do. Rules make these from the user's words. The planning model can
/// answer only with a list of these, so it cannot ask for anything that is not here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Intent {
    MakeProject { #[serde(default)] worker: Option<Worker>, job: String },
    Research { topic: String },
    Pay { #[serde(default)] item: String, #[serde(default)] merchant: String, #[serde(default)] amount_rupees: Option<f64> },
    OrderPizza,
    DeleteFile { path: String },
    ReadFile { path: String },
    SummariseFile { path: String },
    WriteFile { path: String, content: String },
    ListFiles,
    SendMessage { to: String, text: String },
    Publish { place: String, text: String },
    WebTask { goal: String },
    OpenApp { app: String },
    SystemInfo,
    Remember { text: String },
    Forget { text: String },
    Recall,
    Help,
    Say { text: String },
    /// A question that the planning model answers with what it knows.
    Answer { question: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Stop,
    Freeze(bool),
    Do(Intent),
    /// No rule fits. This needs the planning model.
    Unknown,
}

type Make = fn(&Captures) -> Option<Route>;

fn part(c: &Captures, i: usize) -> String {
    let text = c.get(i).map_or("", |m| m.as_str()).trim();
    // Quotes around all of it only mark the text. Quotes inside belong to it.
    let inside = [('"', '"'), ('\'', '\''), ('“', '”')].iter().find_map(|(open, close)| {
        text.strip_prefix(*open)?.strip_suffix(*close).filter(|t| !t.contains([*open, *close]))
    });
    inside.unwrap_or(text).trim().to_string()
}

fn go(i: Intent) -> Option<Route> {
    Some(Route::Do(i))
}

fn is_web(word: &str) -> bool {
    static SITE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(https?://\S+|([\w-]+\.)+(com|org|net|in|io|gov|edu|dev|app|co|ai|uk|info|me|tv)(/\S*)?)$").unwrap()
    });
    SITE.is_match(word)
}

/// Tried from top to bottom. The first match wins.
static RULES: LazyLock<Vec<(Regex, Make)>> = LazyLock::new(|| {
    let rules: [(&str, Make); 27] = [
        (r"^(stop|cancel|halt|abort)( (it|that|this|now|everything|all|please|the task|working))*$", |_| Some(Route::Stop)),
        (r"^(freeze|lock|block) (the |my )?(wallet|payments?)$|^kill switch( on)?$", |_| Some(Route::Freeze(true))),
        (r"^(unfreeze|unlock|unblock) (the |my )?(wallet|payments?)$|^kill switch off$", |_| Some(Route::Freeze(false))),
        (r"^(?:run|use|start|launch|let|have|get) (claude|codex)(?: code)?\b[,:]?\s*(?:(?:and|to)\s+)?(.*)$", |c| {
            // "start claude" with no job means the app. "run claude" means the worker, and it asks for the job.
            if part(c, 2).is_empty() && ["start", "launch"].iter().any(|w| c[0].to_lowercase().starts_with(w)) {
                return go(Intent::OpenApp { app: part(c, 1).to_lowercase() });
            }
            let worker = if part(c, 1).eq_ignore_ascii_case("codex") { Worker::Codex } else { Worker::Claude };
            go(Intent::MakeProject { worker: Some(worker), job: part(c, 2) })
        }),
        (r"^((?:make|build|create|code|program) (?:me )?(?:a|an|this|the|my) .*\b(?:project|app|website|web ?page|game|program|script)\b.*)$", |c| {
            go(Intent::MakeProject { worker: None, job: part(c, 1) })
        }),
        (r"^(?:do )?research (?:on |about |into )?(.+?)(?:,? and (?:then )?(?:make|write|create|save|give)\b.*)?$", |c| {
            go(Intent::Research { topic: part(c, 1) })
        }),
        (r"^(?:order|get|buy) .*\bpizza\b", |_| go(Intent::OrderPizza)),
        (r"^pay (?:₹|rs\.? ?|inr ?)?([\d,]+(?:\.\d{1,2})?) ?(?:rupees|rs\.?|inr)? to (.+?)(?: for (.+))?$", |c| {
            let amount = part(c, 1).replace(',', "").parse().ok()?;
            go(Intent::Pay { item: part(c, 3), merchant: part(c, 2), amount_rupees: Some(amount) })
        }),
        (r"^(?:pay for|buy|purchase) (.+)$", |c| go(Intent::Pay { item: part(c, 1), merchant: String::new(), amount_rupees: None })),
        (r"^(?:delete|erase|remove|trash) (?:(?:this|the|my|that) )?(?:(?:file|folder)\b ?(?:called |named )?)?(.*)$", |c| {
            go(Intent::DeleteFile { path: part(c, 1) })
        }),
        (r"^(?:write|create|make|save) (?:a |an )?(?:new )?(?:text )?(?:file|note) (?:called|named) (\S+?)(?:: ?| saying | with | that says | containing )(.+)$", |c| {
            go(Intent::WriteFile { path: part(c, 1), content: part(c, 2) })
        }),
        (r"^(?:send|email|mail|message|write) (?:(?:this |a |an |the )?(?:message|e-?mail|mail|text) )?(?:to )?(\S+@\S+?|[^:]+?)(?: ?: ?| saying | that says )(.+)$", |c| {
            go(Intent::SendMessage { to: part(c, 1), text: part(c, 2) })
        }),
        (r"^send (?:this |a |an |the )?(?:message|e-?mail|mail|text)(?: to (.+))?$", |c| go(Intent::SendMessage { to: part(c, 1), text: String::new() })),
        (r"^(?:publish|post|tweet)(?: (?:this|a|the|my))?(?: (?:post|article|message|text|update))?(?: (?:on|to) ([^:]+?))?(?: ?: ?(.+))?$", |c| {
            go(Intent::Publish { place: part(c, 1).trim_end_matches(['.', '!', '?']).into(), text: part(c, 2) })
        }),
        (r"^(?:open|start|launch|use) (?:google )?(?:chrome|edge|(?:the |my )?browser)\b,?(?: (?:and|to|then) )?(.*)$", |c| {
            go(Intent::WebTask { goal: part(c, 1).trim_start_matches(',').trim().into() })
        }),
        (r"^((?:go to|visit|open) (\S+)(?:,? .*)?)$", |c| if is_web(&part(c, 2)) { go(Intent::WebTask { goal: part(c, 1) }) } else { None }),
        // On the page that is open.
        (r"^(click (?:on )?.+)$", |c| go(Intent::WebTask { goal: part(c, 1) })),
        (r"^(?:search(?: the web| the internet| online)?(?: for)?|google) (.+)$", |c| go(Intent::WebTask { goal: format!("search for {}", part(c, 1)) })),
        (r"^(?:summari[sz]e|explain) (?:(?:this|the|my) )?(?:file ?)?(.*)$", |c| {
            let path = part(c, 1);
            if path.is_empty() || (path.contains('.') && !path.contains(' ')) { go(Intent::SummariseFile { path }) } else { None }
        }),
        (r"^open (?:the )?file explorer$", |_| go(Intent::OpenApp { app: "file explorer".into() })),
        (r"^(?:read|show|open)(?: me)? (?:(?:this|the|my) )?file\b ?(?:called |named )?(.*)$", |c| go(Intent::ReadFile { path: part(c, 1) })),
        (r"^(?:read|open) (\S+\.\w{1,5})$", |c| go(Intent::ReadFile { path: part(c, 1) })),
        (r"^(?:list|show)(?: me)?\b.* files\b|^what(?:'s| is) in (?:this|the|my) folder$", |_| go(Intent::ListFiles)),
        (r"^remember (?:that |to )?(.+)$", |c| go(Intent::Remember { text: part(c, 1) })),
        (r"^forget (?:that |about )?(.+)$", |c| go(Intent::Forget { text: part(c, 1) })),
        (r"^what do you (?:remember|know)(?: about me)?$|^show(?: me)? (?:your|my) memory$", |_| go(Intent::Recall)),
        (r"^(?:help|what can you do|hi|hello|hey)$", |_| go(Intent::Help)),
    ];
    rules.into_iter().map(|(re, make)| (Regex::new(&format!("(?is){re}")).expect(re), make)).collect()
});

pub fn route(text: &str) -> Route {
    static POLITE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^((hey |ok |okay )?mascot[, ]+|please |kindly |(can|could|would|will) you (please )?|i want you to |now )+").unwrap()
    });
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").unwrap());
    let raw = POLITE.replace(text.trim(), "");
    let text = SPACES.replace_all(&raw, " ");
    let text = POLITE.replace(&text, "");
    let text = text.trim_end_matches(['.', '!', '?', ' ']);
    let text = text.strip_suffix(" please").unwrap_or(text).trim_end_matches(',');

    for (rule, make) in RULES.iter() {
        if let Some(r) = rule.captures(text).and_then(|c| make(&c)) {
            // The user's own message, post, file or note stays exactly as it was written.
            let own = matches!(&r, Route::Do(Intent::SendMessage { .. } | Intent::Publish { .. } | Intent::WriteFile { .. } | Intent::Remember { .. }));
            return if own { rule.captures(&raw).and_then(|c| make(&c)).unwrap_or(r) } else { r };
        }
    }
    about_system(text).or_else(|| app(text)).map_or(Route::Unknown, Route::Do)
}

fn about_system(text: &str) -> Option<Intent> {
    static ASKS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(how|what|what's|is|am|do|show|check|battery|storage|network|system)\b.*\b(battery|storage|disk|free space|memory|wi-?fi|network|internet|system info|running)\b|^battery$").unwrap()
    });
    (ASKS.is_match(text) && text.split(' ').count() <= 12).then_some(Intent::SystemInfo)
}

fn app(text: &str) -> Option<Intent> {
    static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:open|launch|start) (?:the |my )?([\w +&-]+?)(?: app)?$").unwrap());
    let name = part(&OPEN.captures(text)?, 1).to_lowercase();
    (name.split(' ').count() <= 4 && !name.split(' ').any(|w| w == "and" || w == "then")).then_some(Intent::OpenApp { app: name })
}

/// One move in the browser. The planning model can answer only with one of these too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum WebStep {
    GoTo { url: String },
    Search { query: String },
    Type { text: String, target: String },
    Click { target: String },
    Finish { answer: String },
    Blocked { reason: String },
}

/// Turns "go to x.com, type "a" into Name and click Join" into steps.
/// Also returns the part no rule understands.
pub fn web_steps(goal: &str) -> (Vec<WebStep>, Option<String>) {
    static GO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)^(?:go to|open|visit) (\S+)(.*)$").unwrap());
    static NEXT: &str = r"(?:,|;| and| then|$)";
    static SEARCH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)^search(?: the web| online)?(?: for)? (.+?)((?:,|;| and| then)+ (?:click|press|type|go to|open|visit|tell|find) .*)?$").unwrap());
    static TYPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r#"(?is)^(?:type|enter|write|fill in) ["“]?(.+?)["”]? (?:into|in|as|to) (?:the )?["“]?(.+?)["”]?(?: field| box)?({NEXT}.*)$"#)).unwrap());
    static CLICK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r#"(?is)^(?:click|press|tap)(?: on)? (?:the )?["“]?(.+?)["”]?(?: button| link)?({NEXT}.*)$"#)).unwrap()
    });
    static READ: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:tell me |show me |read (?:me )?|see )?(?:what (?:it|the page|that page|the site) says|what is (?:on it|on the page|there)|it|the page)(?: to me)?$").unwrap()
    });
    let mut steps = vec![];
    let mut rest = goal.trim().to_string();
    loop {
        while let Some(r) = [",", ";", "and ", "then "].iter().find_map(|w| rest.strip_prefix(w)) {
            rest = r.trim().into();
        }
        // The end of every web task shows what the page says.
        if rest.is_empty() || READ.is_match(&rest) {
            return (steps, None);
        }
        let (step, left) = if let Some(c) = GO.captures(&rest) {
            let word = part(&c, 1);
            let url = word.trim_end_matches([',', '.', ';']).to_string();
            if !is_web(&url) {
                return (steps, Some(rest));
            }
            let url = if url.contains("://") { url } else { format!("https://{url}") };
            (WebStep::GoTo { url }, part(&c, 2))
        } else if let Some(c) = SEARCH.captures(&rest) {
            (WebStep::Search { query: part(&c, 1) }, c.get(2).map_or(String::new(), |m| m.as_str().trim().into()))
        } else if let Some(c) = TYPE.captures(&rest) {
            (WebStep::Type { text: part(&c, 1), target: part(&c, 2) }, c[3].trim().to_string())
        } else if let Some(c) = CLICK.captures(&rest) {
            (WebStep::Click { target: part(&c, 1) }, c[2].trim().to_string())
        } else {
            return (steps, Some(rest));
        };
        steps.push(step);
        rest = left;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Intent::*;

    #[test]
    fn simple_commands_are_understood_without_ai() {
        let s = |t: &str| t.to_string();
        let pay = |item: &str, shop: &str, a| Pay { item: s(item), merchant: s(shop), amount_rupees: a };
        for (say, want) in [
            ("Run Claude and make a small game in this folder.", MakeProject { worker: Some(Worker::Claude), job: s("make a small game in this folder") }),
            ("use codex to build a todo app", MakeProject { worker: Some(Worker::Codex), job: s("build a todo app") }),
            ("Please make me a website for my shop", MakeProject { worker: None, job: s("make me a website for my shop") }),
            ("Research solar eclipses and make a summary file.", Research { topic: s("solar eclipses") }),
            ("Click Learn more.", WebTask { goal: s("Click Learn more") }),
            ("Research cats and dogs", Research { topic: s("cats and dogs") }),
            ("Order a pizza for me.", OrderPizza),
            ("Pay ₹1,250.50 to Test Shop for a pen", pay("a pen", "Test Shop", Some(1250.5))),
            ("pay 20 rupees to Test Shop", pay("", "Test Shop", Some(20.0))),
            ("Pay for this test item.", pay("this test item", "", None)),
            ("Delete this file.", DeleteFile { path: s("") }),
            ("delete the file C:\\a b\\c.txt", DeleteFile { path: s("C:\\a b\\c.txt") }),
            ("Send this message to asha@example.org: lunch at one?", SendMessage { to: s("asha@example.org"), text: s("lunch at one?") }),
            ("email Ravi saying I am late", SendMessage { to: s("Ravi"), text: s("I am late") }),
            ("Publish this post on my blog: Hello world", Publish { place: s("my blog"), text: s("Hello world") }),
            ("publish this", Publish { place: s(""), text: s("") }),
            ("Open Chrome", WebTask { goal: s("") }),
            ("Open Chrome and go to example.com", WebTask { goal: s("go to example.com") }),
            ("open wikipedia.org", WebTask { goal: s("open wikipedia.org") }),
            ("search for cheap flights", WebTask { goal: s("search for cheap flights") }),
            ("Hey Mascot, can you please open notepad?", OpenApp { app: s("notepad") }),
            ("open file explorer", OpenApp { app: s("file explorer") }),
            ("open claude", OpenApp { app: s("claude") }),
            ("Launch Claude.", OpenApp { app: s("claude") }),
            ("Open the Claude app", OpenApp { app: s("claude") }),
            ("open claude in chrome", OpenApp { app: s("claude in chrome") }),
            ("Open Gmail", OpenApp { app: s("gmail") }),
            ("open my gmail in Chrome", OpenApp { app: s("gmail in chrome") }),
            ("start claude and make a clock", MakeProject { worker: Some(Worker::Claude), job: s("make a clock") }),
            ("read this file", ReadFile { path: s("") }),
            ("open notes.txt", ReadFile { path: s("notes.txt") }),
            ("Write a file called a.txt saying buy milk", WriteFile { path: s("a.txt"), content: s("buy milk") }),
            ("What's in this folder?", ListFiles),
            ("How much battery is left?", SystemInfo),
            ("Remember that I like tea", Remember { text: s("I like tea") }),
            ("What do you remember?", Recall),
            ("What can you do?", Help),
        ] {
            assert_eq!(route(say), Route::Do(want), "{say}");
        }
        assert_eq!(route("Stop."), Route::Stop);
        assert_eq!(route("stop everything now!"), Route::Stop);
        assert_eq!(route("freeze my wallet"), Route::Freeze(true));
        assert_eq!(route("Unfreeze the wallet"), Route::Freeze(false));
        for hard in ["Could you jot down a poem in a file called p.txt?", "open notepad and delete my notes", "stop the music at nine", "why is the sky blue?"] {
            assert_eq!(route(hard), Route::Unknown, "{hard}");
        }
    }

    #[test]
    fn the_users_own_text_is_never_changed() {
        for text in [
            "Really?!  Two  spaces.", "Line one\nLine two...", "call me please", "He said \"hi\"", "\"Yes\" or \"no\"?", "1 < 2 & so on;", "अच्छा, धन्यवाद!",
        ] {
            let texts = [
                (format!("Send this message to asha@example.org: {text}"), SendMessage { to: "asha@example.org".into(), text: text.into() }),
                (format!("Please publish this post on my blog: {text}"), Publish { place: "my blog".into(), text: text.into() }),
                (format!("Write a file called a.txt saying {text}"), WriteFile { path: "a.txt".into(), content: text.into() }),
                (format!("Remember that {text}"), Remember { text: text.into() }),
            ];
            for (say, want) in texts {
                assert_eq!(route(&say), Route::Do(want), "{say}");
            }
        }
        // Quotes around all of it only mark the text.
        assert_eq!(route("email Ravi saying \"see you\""), Route::Do(SendMessage { to: "Ravi".into(), text: "see you".into() }));
        assert_eq!(route("Publish this post on my blog."), Route::Do(Publish { place: "my blog".into(), text: String::new() }));
    }

    #[test]
    fn web_steps_are_split_and_the_rest_is_handed_back() {
        let s = |t: &str| t.to_string();
        for read in ["and tell me what it says", "and read the page", "then read it to me"] {
            let (steps, left) = web_steps(&format!("go to example.com {read}"));
            assert_eq!((steps.len(), left), (1, None), "{read}");
        }
        let (steps, left) = web_steps("go to http://127.0.0.1:80/, type \"Asha\" into Name and click Join");
        assert_eq!(left, None);
        assert_eq!(steps, [
            WebStep::GoTo { url: s("http://127.0.0.1:80/") },
            WebStep::Type { text: s("Asha"), target: s("Name") },
            WebStep::Click { target: s("Join") },
        ]);
        let (steps, left) = web_steps("go to example.com and sign up for the club");
        assert_eq!((steps.len(), left.as_deref()), (1, Some("sign up for the club")));
        assert_eq!(web_steps("search for cats and dogs").0, [WebStep::Search { query: s("cats and dogs") }]);
        assert_eq!(web_steps("search for cats and click Images").0.len(), 2);
        assert_eq!(web_steps(""), (vec![], None));
    }
}
