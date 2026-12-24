//! Tidies what the ears heard.
use regex_lite::Regex;
use std::sync::LazyLock;

pub fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Puts back names that sound like common words, only where a command would have the name. The
/// user sees the result before it runs.
pub fn fix_names(text: &str) -> String {
    static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        let hey = r"^((?:hey[, ]+mascot, )?)";
        let next = r"([.,!?]*$|,? (?:and|to|in|code|app)\b)";
        [
            (r"^(?:hey|hi|a)[,. ]+(?:mascot|musket|mesket|mascott|maskot|muscat|mascots|basket)\b[,.!]* *".to_string(), "Hey Mascot, "),
            (format!(r"{hey}(open|run|use|start|launch|ask)(?:ed)? (?:claude|cloud|claud|klaud|clawed|clod|clog|clot|cloth|plot|plod|plug|plonk|laud|lord|clyde){next}"), "$1$2 Claude$3"),
            (format!(r"{hey}(open|run|use|start|launch|ask)(?:ed)? (?:codex|codecs|kodex|kodaks|cortex|code ?x|code ex){next}"), "$1$2 Codex$3"),
            (r"\blum(?:o|i|e|a|u)ra\b".into(), "Lumora"),
            (r"\blane?[ -]?(?:warden|wardens|wordon|worden)\b".into(), "LaneWarden"),
            (r"\b(?:g[ -]mail|gee mail|jimail)\b".into(), "Gmail"),
        ]
        .into_iter()
        .map(|(re, to)| (Regex::new(&format!("(?i){re}")).expect("a good rule"), to))
        .collect()
    });
    let mut text = tidy(text);
    for (rule, to) in RULES.iter() {
        text = rule.replace_all(&text, *to).into_owned();
    }
    let mut c = text.trim().chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}
