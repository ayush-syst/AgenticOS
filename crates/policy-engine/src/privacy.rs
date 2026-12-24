//! Finds private data in text before it leaves the computer or reaches a log.
use regex_lite::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub kind: &'static str,
    /// Secrets are refused, not asked about.
    pub secret: bool,
    span: std::ops::Range<usize>,
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+(\.[\w-]+)+").unwrap());
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+?\d(?:[ -]?\d){8,18}").unwrap());
static TAX_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{5}\d{4}[A-Z]\b").unwrap());
static KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(sk-[\w-]{16,}|sk_live_\w{10,}|gh[pousr]_\w{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|xox[abprs]-[\w-]{10,}|AIza[\w-]{30,})|-----BEGIN [A-Z ]*PRIVATE KEY-----",
    )
    .unwrap()
});
static PASSWORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(password|passcode|pin|otp|cvv)\s*(is|[:=])\s*\S+").unwrap());

/// `notes` are texts the user marked private.
pub fn find(text: &str, notes: &[String]) -> Vec<Found> {
    let mut out = vec![];
    let mut add = |kind, secret, span| out.push(Found { kind, secret, span });
    for (re, kind, secret) in
        [(&EMAIL, "email address", false), (&TAX_ID, "tax ID", false), (&KEY, "secret key", true), (&PASSWORD, "password", true)]
    {
        for m in re.find_iter(text) {
            add(kind, secret, m.range());
        }
    }
    for m in DIGITS.find_iter(text) {
        let d: Vec<u32> = m.as_str().chars().filter_map(|c| c.to_digit(10)).collect();
        match d.len() {
            n if n >= 13 && luhn(&d) => add("card number", true, m.range()),
            12 if !m.as_str().starts_with('+') && !d.starts_with(&[9, 1]) => add("ID number", false, m.range()),
            10 if d[0] >= 6 => add("phone number", false, m.range()),
            11..=13 => add("phone number", false, m.range()),
            _ if m.as_str().starts_with('+') => add("phone number", false, m.range()),
            _ => {}
        }
    }
    let low = text.to_lowercase();
    for n in notes.iter().map(|n| n.trim()).filter(|n| n.len() > 3) {
        let same = Regex::new(&format!("(?i){}", regex_lite::escape(n)));
        let mut spans: Vec<_> = same.iter().flat_map(|re| re.find_iter(text)).map(|m| m.range()).collect();
        // Letters like Ä match only here, and then the place is not known. All of the text counts.
        if spans.is_empty() && low.contains(&n.to_lowercase()) {
            spans.push(0..text.len());
        }
        spans.into_iter().for_each(|s| add("private note", false, s));
    }
    out
}

/// "email address and phone number"
pub fn list(found: &[Found]) -> String {
    let mut kinds: Vec<_> = found.iter().map(|f| f.kind).collect();
    kinds.sort();
    kinds.dedup();
    kinds.join(" and ")
}

/// Blanks out secrets. Used for everything that is stored.
pub fn hide_secrets(text: &str) -> String {
    hide(text, &[])
}

/// Blanks out secrets and the user's private notes. Used for page text that goes to an online model.
pub fn hide(text: &str, notes: &[String]) -> String {
    let mut spans: Vec<_> = find(text, notes).into_iter().filter(|f| f.secret || f.kind == "private note").map(|f| f.span).collect();
    spans.sort_by_key(|s| s.start);
    let (mut out, mut upto) = (String::new(), 0);
    for s in spans {
        if s.start >= upto {
            out += &text[upto..s.start];
            out += "[hidden]";
        }
        upto = upto.max(s.end);
    }
    out + &text[upto..]
}

/// The checksum every payment card number passes.
fn luhn(d: &[u32]) -> bool {
    let sum: u32 = d.iter().rev().enumerate().map(|(i, &n)| if i % 2 == 1 { n * 2 - if n > 4 { 9 } else { 0 } } else { n }).sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_matters_and_leaves_the_rest() {
        let kinds = |t: &str| list(&find(t, &[]));
        assert_eq!(kinds("mail asha.k@example.org or +91 98765 43210"), "email address and phone number");
        assert_eq!(kinds("card 4111-1111-1111-1111"), "card number");
        assert_eq!(kinds("id 2345 6789 0123"), "ID number");
        assert_eq!(kinds("PAN ABCDE1234F"), "tax ID");
        assert_eq!(kinds("password: hunter2"), "password");
        for plain in ["", "pay ₹900 on 2026-12-24 at 10:30", "version 1.100.1 has 16 cores", "in 1999 and 2024"] {
            assert_eq!(kinds(plain), "", "{plain}");
        }
    }

    #[test]
    fn hides_secrets_but_keeps_the_sentence() {
        assert_eq!(hide_secrets("pay with 4111 1111 1111 1111 now"), "pay with [hidden] now");
        assert_eq!(hide_secrets("ça ₹ password: x, ok"), "ça ₹ [hidden] ok");
        assert_eq!(hide_secrets("mail a@b.co"), "mail a@b.co");
        let notes = ["7 Test Street".to_string(), "Straße 9".into()];
        assert_eq!(hide("To 7 test street and 7 Test Street. password: x", &notes), "To [hidden] and [hidden]. [hidden]");
        assert_eq!(hide("İİ STRASSE 9 / İ 7 TEST STREET", &notes), "İİ STRASSE 9 / İ [hidden]");
    }
}
