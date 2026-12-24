//! Turns a text into signs for sounds, as the voice needs them: first numbers and short forms into
//! words, then each word with a list, and words in no list with a small model that spells them.
use crate::model::{Data, Tensor, erf, multiply, normal, softmax};
use regex_lite::{Captures, Regex};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// What it needs from the folder "voice".
pub const FILES: [&str; 3] = ["words.json", "spell.safetensors", "spell.json"];

/// The voice gets one part after the other, so that it can begin early. A part ends with a
/// sentence, when it is long enough to sound natural.
const SHORT: usize = 50;
/// The voice learned from parts up to this size.
const LONG: usize = 340;

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
    "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

// ---- Numbers and short forms

fn whole(n: u64) -> String {
    let more = |n: u64, sign: &str| if n == 0 { String::new() } else { format!("{sign}{}", whole(n)) };
    match n {
        0..20 => ONES[n as usize].into(),
        20..100 => format!("{}{}", TENS[n as usize / 10], more(n % 10, "-")),
        100..1000 => format!("{} hundred{}", whole(n / 100), more(n % 100, " ")),
        _ => {
            let (size, name) = [(1_000_000_000_000, "trillion"), (1_000_000_000, "billion"), (1_000_000, "million")].into_iter().find(|(s, _)| n >= *s).unwrap_or((1000, "thousand"));
            format!("{} {name}{}", whole(n / size), more(n % size, " "))
        }
    }
}

fn digits(text: &str) -> String {
    text.chars().filter_map(|c| c.to_digit(10)).map(|d| ONES[d as usize]).collect::<Vec<_>>().join(" ")
}

/// "1,250", "12.5", "2026" or "1.2.3".
fn number(text: &str) -> String {
    let mut parts = text.split('.');
    let first = parts.next().unwrap_or("");
    let plain = first.replace(',', "");
    // Long numbers without signs are names, such as the number of a phone.
    let mut out = match plain.parse::<u64>() {
        Ok(n) if text == plain && plain.len() == 4 && ((1100..2000).contains(&n) || (2010..2100).contains(&n)) => year(n),
        Ok(n) if plain == "0" || plain.len() < 8 && !plain.starts_with('0') || first.contains(',') && n < 1_000_000_000_000_000 => whole(n),
        _ => digits(first),
    };
    for p in parts {
        out += &format!(" point {}", if p.len() < 3 && text.matches('.').count() > 1 { p.parse().map_or(digits(p), whole) } else { digits(p) });
    }
    out
}

fn year(n: u64) -> String {
    match n % 100 {
        0 => format!("{} hundred", whole(n / 100)),
        rest @ 1..10 => format!("{} oh {}", whole(n / 100), whole(rest)),
        rest => format!("{} {}", whole(n / 100), whole(rest)),
    }
}

fn money(sign: &str) -> &'static str {
    match sign {
        "$" => "dollar",
        "€" => "euro",
        "£" => "pound",
        _ => "rupee",
    }
}

fn place(n: u64) -> String {
    let all = whole(n);
    let at = all.rfind([' ', '-']).map_or(0, |i| i + 1);
    let last = match &all[at..] {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    format!("{}{last}", &all[..at])
}

type Say = fn(&Captures) -> String;

/// The text as somebody would say it.
pub fn spoken(text: &str) -> String {
    static RULES: LazyLock<Vec<(Regex, Say)>> = LazyLock::new(|| {
        let rules: Vec<(&str, Say)> = vec![
            (r"(?m)^(?:[-*•#]+|\d+\.)[ \t]+", |_| String::new()),
            (r"[*_`#|]+", |_| " ".into()),
            (r"https?://(?:www\.)?([^\s/]+)[^\s,;]*", |c| c[1].trim_end_matches(['.', ')']).into()),
            (r"(^|\s)[-−](\d)", |c| format!("{}minus {}", &c[1], &c[2])),
            (r"(?i)\be\.g\.", |_| "for example".into()),
            (r"(?i)\bi\.e\.", |_| "that is".into()),
            (r"(?i)\betc\b\.?", |_| "and so on".into()),
            (r"\bMr\.", |_| "Mister".into()),
            (r"\bMrs\.", |_| "Missus".into()),
            (r"\bDr\.", |_| "Doctor".into()),
            (r"(?i)\b([ap])\.m\.", |c| format!("{}M", c[1].to_uppercase())),
            (r"\b(\d{4})-(\d{2})-(\d{2})\b", |c| {
                let (month, day) = (c[2].parse::<usize>().unwrap_or(0), c[3].parse().unwrap_or(0));
                MONTHS.get(month.wrapping_sub(1)).map_or(c[0].replace('-', " "), |m| format!("{m} {}, {}", place(day), number(&c[1])))
            }),
            (r"\b(\d{1,2}):(\d{2})(?::\d{2})?\b", |c| {
                let (hour, minute) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
                match minute {
                    0 if (1..13).contains(&hour) => format!("{} o'clock", whole(hour)),
                    0 => format!("{} hundred hours", whole(hour)),
                    1..10 => format!("{} oh {}", whole(hour), whole(minute)),
                    _ => format!("{} {}", whole(hour), whole(minute)),
                }
            }),
            (r"([$€£₹])\s?(\d[\d,]*(?:\.\d+)?) (million|billion|trillion)\b", |c| format!("{} {} {}s", number(&c[2]), &c[3], money(&c[1]))),
            (r"([$€£₹])\s?(\d[\d,]*)(?:\.(\d{2}))?", |c| {
                let (name, many) = (money(&c[1]), if &c[2] == "1" { "" } else { "s" });
                let small = c.get(3).filter(|m| m.as_str() != "00").map_or(String::new(), |m| format!(" {}", number(m.as_str().trim_start_matches('0'))));
                format!("{} {name}{many}{small}", whole(c[2].replace(',', "").parse().unwrap_or(0)))
            }),
            (r"\b(\d+)(?:st|nd|rd|th)\b", |c| c[1].parse().map_or(digits(&c[1]), place)),
            (r"\b(\d[\d,]*(?:\.\d+)?)\s?(%|°C|°F|°|[KMGT]B\b|km\b|kg\b|cm\b|mm\b|ms\b|GHz\b|MHz\b|W\b)", |c| {
                let unit = match &c[2] {
                    "%" => "percent",
                    "°C" => "degrees Celsius",
                    "°F" => "degrees Fahrenheit",
                    "°" => "degrees",
                    "KB" => "kilobytes",
                    "MB" => "megabytes",
                    "GB" => "gigabytes",
                    "TB" => "terabytes",
                    "km" => "kilometers",
                    "kg" => "kilograms",
                    "cm" => "centimeters",
                    "mm" => "millimeters",
                    "ms" => "milliseconds",
                    "GHz" => "gigahertz",
                    "MHz" => "megahertz",
                    _ => "watts",
                };
                let unit = if &c[1] == "1" { unit.strip_suffix('s').unwrap_or(unit) } else { unit };
                format!("{} {unit}", number(&c[1]))
            }),
            (r"(\d)\s?[-–]\s?(\d)", |c| format!("{} to {}", &c[1], &c[2])),
            (r"\d[\d,]*(?:\.\d+)*", |c| {
                let text = c[0].trim_end_matches(',');
                format!(" {}{} ", number(text), &c[0][text.len()..])
            }),
            // Twice, because "a.b.c" shares its letters.
            (r"([A-Za-z0-9])\.([A-Za-z0-9])", |c| format!("{} dot {}", &c[1], &c[2])),
            (r"([A-Za-z0-9])\.([A-Za-z0-9])", |c| format!("{} dot {}", &c[1], &c[2])),
            ("&", |_| " and ".into()),
            ("@", |_| " at ".into()),
            (r"\+", |_| " plus ".into()),
            ("=", |_| " equals ".into()),
            ("%", |_| " percent ".into()),
            // "MascotOS" and "GitHub"
            (r"([a-z])([A-Z])", |c| format!("{} {}", &c[1], &c[2])),
            (r"\s+[-–—]+\s+", |_| ", ".into()),
        ];
        rules.into_iter().map(|(r, to)| (Regex::new(r).expect("a good rule"), to)).collect()
    });
    // A line without a sign at its end is a sentence, too.
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut text: String = lines.map(|l| if l.ends_with(['.', '!', '?', ':', ',', ';', '…']) { format!("{l}\n") } else { format!("{l}.\n") }).collect();
    for (from, to) in [("àáâãäåāă", 'a'), ("èéêëēę", 'e'), ("ìíîïī", 'i'), ("òóôõöøō", 'o'), ("ùúûüū", 'u'), ("çćč", 'c'), ("ñń", 'n'), ("šś", 's'), ("žźż", 'z'), ("ýÿ", 'y'), ("ł", 'l'), ("’‘", '\''), ("ÀÁÂÃÄÅ", 'A'), ("ÈÉÊË", 'E'), ("ÒÓÔÕÖØ", 'O'), ("ÙÚÛÜ", 'U')] {
        text = text.replace(|c| from.contains(c), to.encode_utf8(&mut [0; 4]));
    }
    text = text.replace('ß', "ss").replace("...", "…");
    for (rule, to) in RULES.iter() {
        text = rule.replace_all(&text, *to).into_owned();
    }
    text
}

// ---- Words and sounds

/// Short words that nobody stresses.
const WEAK: &str = " a an the to of and or but in on at is it its it's for from by as be are was were has have had can will would could that this with he she we you they them your my our his her their i i'm so if than ";
/// Short forms that are read letter by letter, although they look like words.
const LETTERS: &str = " os ai ip id uk us eu url usb api ui io vm am pm tv ";

pub struct Reader {
    words: HashMap<String, String>,
    spell: Spell,
}

impl Reader {
    pub fn load(folder: &Path) -> Result<Reader, String> {
        let read = |name: &str| std::fs::read(folder.join(name)).map_err(|e| format!("{name}: {e}"));
        let words = serde_json::from_slice(&read(FILES[0])?).map_err(|e| format!("{} is damaged: {e}", FILES[0]))?;
        let spell = Spell::load(&read(FILES[1])?, &read(FILES[2])?).ok_or("The part that spells words is damaged.")?;
        Ok(Reader { words, spell })
    }

    /// The signs for the sounds, in parts that the voice says one after the other.
    pub fn signs(&self, text: &str) -> Vec<String> {
        let text = spoken(text);
        let (mut parts, mut part, mut words) = (vec![], String::new(), text.char_indices().peekable());
        let mut said = false; // nobody can say a part that has only commas
        while let Some((at, c)) = words.next() {
            let mut end = |part: &mut String, said: &mut bool| {
                let done = std::mem::take(part);
                if std::mem::take(said) {
                    parts.push(done.trim().to_string());
                }
            };
            if c.is_ascii_alphabetic() {
                let mut to = at + 1;
                while let Some((n, _)) = words.next_if(|(_, c)| c.is_ascii_alphabetic() || *c == '\'') {
                    to = n + 1;
                }
                let after = text[to..].trim_start().chars().next().unwrap_or(' ');
                for sound in self.word(text[at..to].trim_end_matches('\''), after) {
                    let long = part.chars().count() + sound.chars().count();
                    if long > LONG {
                        end(&mut part, &mut said);
                    }
                    if !part.is_empty() && !part.ends_with(' ') {
                        part.push(' ');
                    }
                    part.extend(sound.chars().take(LONG));
                    said = true;
                }
            } else if ".!?,;:…".contains(c) {
                let before = part.trim_end().len();
                part.truncate(before);
                if !part.is_empty() && !part.ends_with(['.', '!', '?', ',', ';', ':', '…']) {
                    part.push(c);
                }
                let next = words.peek().is_none_or(|(_, c)| c.is_whitespace());
                if ".!?…".contains(c) && next && part.chars().count() >= SHORT {
                    end(&mut part, &mut said);
                }
            }
        }
        if said {
            parts.push(part.trim().to_string());
        }
        parts
    }

    /// The sounds of a word, or of its letters. `after` is the first letter of the next word.
    fn word(&self, word: &str, after: char) -> Vec<String> {
        let small = word.to_lowercase();
        let known = |w: &str| self.words.get(w).cloned();
        let capitals = word.len() > 1 && word.chars().all(|c| c.is_ascii_uppercase());
        if capitals && word.len() < 6 && (!small.contains(['a', 'e', 'i', 'o', 'u', 'y']) || LETTERS.contains(&format!(" {small} "))) {
            let one = |c: char| if c == 'a' { "ˈA".into() } else { known(c.encode_utf8(&mut [0; 4])).unwrap_or_default() };
            return small.chars().map(one).collect();
        }
        let vowel = "aeiouAEIOU".contains(after);
        let sound = match &*small {
            "the" => if vowel { "ði" } else { "ðə" }.into(),
            "to" => if vowel { "tʊ" } else { "tə" }.into(),
            _ => known(&small).or_else(|| belongs(&small, known)).unwrap_or_else(|| self.spell.word(word)),
        };
        vec![if WEAK.contains(&format!(" {small} ")) { sound.replace(['ˈ', 'ˌ'], "") } else { sound }]
    }
}

/// "Asha's" from "Asha".
fn belongs(word: &str, known: impl Fn(&str) -> Option<String>) -> Option<String> {
    let sound = known(word.strip_suffix("'s")?)?;
    let end = match sound.chars().last()? {
        'p' | 't' | 'k' | 'f' | 'θ' => "s",
        's' | 'z' | 'ʃ' | 'ʒ' | 'ʧ' | 'ʤ' => "ᵻz",
        _ => "z",
    };
    Some(sound + end)
}

/// A very small model ("BART", one layer on each side) that knows how English words sound.
struct Spell {
    tables: HashMap<String, Tensor>,
    letters: Vec<char>,
    sounds: Vec<char>,
}

const BEGIN: usize = 1;
const END: usize = 2;
/// Letters of one word, and also sounds.
const MOST: usize = 62;

impl Spell {
    fn load(file: &[u8], about: &[u8]) -> Option<Spell> {
        let size = usize::try_from(u64::from_le_bytes(*file.first_chunk()?)).ok()?;
        let (head, body) = file[8..].split_at_checked(size)?;
        let head: serde_json::Value = serde_json::from_slice(head).ok()?;
        let mut tables = HashMap::new();
        for (name, t) in head.as_object()?.iter().filter(|(n, _)| *n != "__metadata__") {
            let numbers = |key: &str| t[key].as_array()?.iter().map(|n| Some(n.as_u64()? as usize)).collect::<Option<Vec<_>>>();
            let (shape, [from, to]) = (numbers("shape")?, *numbers("data_offsets")?.as_array()?);
            let data: Vec<f32> = body.get(from..to)?.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            if data.len() != shape.iter().product::<usize>() {
                return None;
            }
            tables.insert(name.clone(), Tensor::new(&shape, Data::F(data)));
        }
        let about: serde_json::Value = serde_json::from_slice(about).ok()?;
        let signs = |key: &str| Some(about[key].as_str()?.chars().collect());
        Some(Spell { tables, letters: signs("grapheme_chars")?, sounds: signs("phoneme_chars")? })
    }

    fn table(&self, name: &str) -> &Tensor {
        &self.tables[name]
    }

    fn norm(&self, mut x: Vec<f32>, name: &str) -> Vec<f32> {
        let scale = self.table(&format!("{name}.weight")).f();
        x = normal(rows(x), scale, Some(self.table(&format!("{name}.bias"))), 1e-5).f().to_vec();
        x
    }

    fn linear(&self, x: &[f32], name: &str) -> Vec<f32> {
        let table = self.table(&format!("{name}.weight"));
        let x = Tensor::new(&[x.len() / table.shape[1], table.shape[1]], Data::F(x.to_vec()));
        let mut out = multiply(&x, table, true, 1.0).f().to_vec();
        let bias = self.table(&format!("{name}.bias")).f();
        out.chunks_exact_mut(bias.len()).for_each(|r| r.iter_mut().zip(bias).for_each(|(x, b)| *x += b));
        out
    }

    /// Each place of `x` looks at the places of `to`. `past`: only at those up to itself.
    fn look(&self, x: &[f32], to: &[f32], past: bool, name: &str) -> Vec<f32> {
        let part = |x: &[f32], k: &str| rows(self.linear(x, &format!("{name}.{k}_proj")));
        let width = WIDTH as f32;
        let mut share = multiply(&part(x, "q"), &part(to, "k"), true, 1.0 / width.sqrt());
        if past && let Data::F(d) = &mut share.data {
            let n = to.len() / WIDTH;
            d.chunks_exact_mut(n).enumerate().for_each(|(k, row)| row[k + 1..].fill(f32::NEG_INFINITY));
        }
        let new = multiply(&softmax(&share), &part(to, "v"), false, 1.0);
        self.linear(new.f(), &format!("{name}.out_proj"))
    }

    /// The numbers for some signs, with the place of each.
    fn begin(&self, ids: &[usize], side: &str) -> Vec<f32> {
        let (signs, places) = (self.table("model.shared.weight").f(), self.table(&format!("model.{side}.embed_positions.weight")).f());
        let one = |(n, id): (usize, &usize)| signs[id * WIDTH..][..WIDTH].iter().zip(&places[(n + 2) * WIDTH..][..WIDTH]).map(|(a, b)| a + b).collect::<Vec<_>>();
        self.norm(ids.iter().enumerate().flat_map(one).collect(), &format!("model.{side}.layernorm_embedding"))
    }

    fn think(&self, x: Vec<f32>, layer: &str) -> Vec<f32> {
        let mut new = self.linear(&x, &format!("{layer}.fc1"));
        new.iter_mut().for_each(|x| *x *= 0.5 * (1.0 + erf(*x / std::f32::consts::SQRT_2)));
        self.norm(add(x, &self.linear(&new, &format!("{layer}.fc2"))), &format!("{layer}.final_layer_norm"))
    }

    fn word(&self, word: &str) -> String {
        let ids: Vec<usize> = word.chars().filter_map(|c| self.letters.iter().skip(4).position(|l| *l == c)).map(|n| n + 4).collect();
        let ids = &ids[..ids.len().min(MOST)]; // no word is longer
        let layer = "model.encoder.layers.0";
        let x = self.begin(&[&[BEGIN], ids, &[END]].concat(), "encoder");
        let new = self.look(&x, &x, false, &format!("{layer}.self_attn"));
        let letters = self.think(self.norm(add(x, &new), &format!("{layer}.self_attn_layer_norm")), layer);
        let (mut said, mut out) = (vec![BEGIN], String::new());
        let layer = "model.decoder.layers.0";
        while said.len() < MOST {
            let x = self.begin(&said, "decoder");
            let new = self.look(&x, &x, true, &format!("{layer}.self_attn"));
            let x = self.norm(add(x, &new), &format!("{layer}.self_attn_layer_norm"));
            let new = self.look(&x, &letters, false, &format!("{layer}.encoder_attn"));
            let x = self.think(self.norm(add(x, &new), &format!("{layer}.encoder_attn_layer_norm")), layer);
            let score = multiply(&rows(x[x.len() - WIDTH..].to_vec()), self.table("model.shared.weight"), true, 1.0);
            let score = score.f().iter().zip(self.table("final_logits_bias").f()).map(|(a, b)| a + b);
            let best = score.enumerate().fold((END, f32::MIN), |b, (n, x)| if x > b.1 { (n, x) } else { b }).0;
            if best == END {
                break;
            }
            said.push(best);
            // The same two changes as in the word list.
            out.extend(self.sounds.get(best).filter(|_| best > 3).map(|c| match c { 'ɾ' => 'T', 'ʔ' => 't', c => *c }));
        }
        out
    }
}

const WIDTH: usize = 128;

fn rows(x: Vec<f32>) -> Tensor {
    Tensor::new(&[x.len() / WIDTH, WIDTH], Data::F(x))
}

fn add(mut x: Vec<f32>, y: &[f32]) -> Vec<f32> {
    x.iter_mut().zip(y).for_each(|(x, y)| *x += y);
    x
}
