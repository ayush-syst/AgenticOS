//! Text and the parts of words that the model knows ("BPE", as in llama.cpp for this model).
use crate::file::{Fact, Lists};
use std::collections::HashMap;
use unicode_general_category::{GeneralCategory as G, get_general_category};

pub struct Words {
    /// What each number means. The last ones are signs, such as the end of an answer.
    parts: Vec<Vec<u8>>,
    /// From here on they are signs.
    pub signs_from: u32,
    numbers: HashMap<Vec<u8>, u32>,
    /// Two parts that become one, and which pair comes first.
    pairs: HashMap<(u32, u32), (u32, u32)>,
}

/// The file writes every byte as a letter that can be seen. This turns them back.
fn bytes() -> HashMap<char, u8> {
    let plain = |b: &u8| matches!(b, b'!'..=b'~' | 0xA1..=0xAC | 0xAE..=0xFF);
    let others = (0..=255u8).filter(|b| !plain(b)).zip(256u32..);
    let all = (0..=255u8).filter(plain).map(|b| (b, u32::from(b))).chain(others);
    all.filter_map(|(b, letter)| Some((char::from_u32(letter)?, b))).collect()
}

impl Words {
    pub fn new(l: &Lists) -> Result<Words, String> {
        let bytes = bytes();
        let raw = |text: &str| text.chars().map(|c| bytes.get(&c).copied()).collect::<Option<Vec<u8>>>();
        let texts = l.texts("tokenizer.ggml.tokens")?;
        let kinds = l.list("tokenizer.ggml.token_type")?;
        let normal = kinds.iter().take_while(|k| **k == Fact::Whole(1)).count();
        if kinds.len() != texts.len() || kinds[normal..].contains(&Fact::Whole(1)) {
            return Err("its list of words is unknown".into());
        }
        let mut parts = vec![];
        for (n, t) in texts.iter().enumerate() {
            parts.push(if n < normal { raw(t).ok_or("its list of words is damaged")? } else { t.as_bytes().to_vec() });
        }
        let numbers: HashMap<Vec<u8>, u32> = parts[..normal].iter().cloned().zip(0..).collect();
        let mut pairs = HashMap::new();
        for (rank, line) in l.texts("tokenizer.ggml.merges")?.iter().enumerate() {
            let (a, b) = line.split_once(' ').ok_or("its list of pairs is damaged")?;
            let (Some(a), Some(b)) = (raw(a), raw(b)) else { return Err("its list of pairs is damaged".into()) };
            let number = |t: &[u8]| numbers.get(t).copied().ok_or("its list of pairs is damaged");
            pairs.entry((number(&a)?, number(&b)?)).or_insert((rank as u32, number(&[a, b].concat())?));
        }
        if (0..=255).any(|b| !numbers.contains_key(&vec![b])) {
            return Err("its list of words is not complete".into());
        }
        Ok(Words { parts, signs_from: normal as u32, numbers, pairs })
    }

    /// Signs are only written by our own code. The same letters in a text stay plain text.
    pub fn sign(&self, name: &str) -> Result<u32, String> {
        let found = self.parts[self.signs_from as usize..].iter().position(|p| p == name.as_bytes());
        found.map(|n| self.signs_from + n as u32).ok_or_else(|| format!("the sign {name} is missing"))
    }

    pub fn read(&self, text: &str) -> Vec<u32> {
        let mut out = vec![];
        for piece in pieces(text) {
            if let Some(n) = self.numbers.get(piece.as_bytes()) {
                out.push(*n);
                continue;
            }
            // Nobody writes longer words. Without this, one endless word would take minutes.
            for some in piece.as_bytes().chunks(256) {
                let mut all: Vec<u32> = some.iter().map(|b| self.numbers[&vec![*b]]).collect();
                while let Some(((_, new), at)) = (1..all.len()).filter_map(|n| Some((*self.pairs.get(&(all[n - 1], all[n]))?, n))).min() {
                    all[at - 1] = new;
                    all.remove(at);
                }
                out.extend(all);
            }
        }
        out
    }

    pub fn write(&self, words: &[u32]) -> String {
        let all: Vec<u8> = words.iter().flat_map(|w| &self.parts[*w as usize]).copied().collect();
        String::from_utf8_lossy(&all).into_owned()
    }
}

fn letter(c: char) -> bool {
    matches!(get_general_category(c), G::UppercaseLetter | G::LowercaseLetter | G::TitlecaseLetter | G::ModifierLetter | G::OtherLetter)
}

/// Cuts a text the way this model learned it. The rule as a pattern:
/// `(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+`
fn pieces(mut text: &str) -> Vec<&str> {
    let line_end = |c: char| c == '\r' || c == '\n';
    // How many bytes at the start of the text are like this.
    let run = |text: &str, like: &dyn Fn(char) -> bool| text.find(|c| !like(c)).unwrap_or(text.len());
    let mut out = vec![];
    while let Some(first) = text.chars().next() {
        let after = &text[first.len_utf8()..];
        let short = ["s", "t", "re", "ve", "m", "ll", "d"].iter().find(|s| after.get(..s.len()).is_some_and(|a| a.eq_ignore_ascii_case(s)));
        let before = if letter(first) || first.is_numeric() || line_end(first) { 0 } else { first.len_utf8() };
        let letters = run(&text[before..], &letter);
        let space = usize::from(first == ' ');
        let signs = run(&text[space..], &|c| !c.is_whitespace() && !letter(c) && !c.is_numeric());
        let size = if let (Some(s), '\'') = (short, first) {
            1 + s.len()
        } else if letters > 0 {
            before + letters
        } else if first.is_numeric() {
            text.chars().take_while(|c| c.is_numeric()).take(3).map(char::len_utf8).sum()
        } else if signs > 0 {
            let end = space + signs;
            end + run(&text[end..], &line_end)
        } else {
            let gap = run(text, &char::is_whitespace);
            match text[..gap].rfind(line_end) {
                Some(last) => last + 1,
                None if gap == text.len() => gap,
                // The last space belongs to the next word.
                None => text[..gap].char_indices().next_back().map(|(n, _)| n).filter(|n| *n > 0).unwrap_or(gap),
            }
        };
        let (piece, rest) = text.split_at(size);
        out.push(piece);
        text = rest;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_as_the_model_learned_it() {
        for (text, cut) in [
            ("I'll pay 12345 rupees!", &["I", "'ll", " pay", " ", "123", "45", " rupees", "!"][..]),
            ("a  b\n\n c", &["a", " ", " b", "\n\n", " c"]),
            ("end.\n\nNext  ", &["end", ".\n\n", "Next", "  "]),
            ("\tx (y) 'Tis", &["\tx", " (", "y", ")", " '", "Tis"]),
            (" \n \n x", &[" \n \n", " x"]),
            ("", &[]),
        ] {
            assert_eq!(pieces(text), cut, "{text:?}");
        }
    }
}
