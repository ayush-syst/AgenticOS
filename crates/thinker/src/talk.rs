//! A talk with the model: the form in which it learned to read one, and its answer. When it may
//! call functions, our code writes the form of the call. So it can only name functions that
//! exist, and it fills in every value that the function needs.
use crate::model::{LONGEST, Mind, Model, Near};
use crate::team::Team;
use crate::words::Words;
use serde_json::{Map, Value, json};

/// The longest answer, in word parts. A small model can also repeat itself without an end.
const ANSWER: usize = 1024;
/// So much of it is kept free for the form of a call.
const FORM: usize = 100;
/// When it may call functions, these many words are enough before a call. Without a limit, a small
/// model sometimes tells long stories instead of ending.
const BEFORE_A_CALL: usize = 32;
/// So many talks stay in mind. The next one that begins in the same way starts faster.
const PLACES: usize = 3;

/// What is on the way to the model.
pub struct Talk {
    pub words: Vec<u32>,
    /// So many of them are the rules and the functions. They are the same in many talks.
    rules: usize,
    /// The end of the last text was cut off, because it was too long.
    pub cut: bool,
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    /// The name of a function, and its values.
    pub call: Option<(String, Value)>,
    /// How many word parts it read (without those it still had in mind) and wrote.
    pub read: usize,
    pub wrote: usize,
}

struct Place {
    mind: Mind,
    words: Vec<u32>,
    /// To these counts of words the mind can go back.
    marks: Vec<(usize, Near)>,
    used: usize,
}

struct Signs {
    start: u32,
    begin: u32,
    end: u32,
    call: u32,
    call_end: u32,
    function: u32,
    function_end: u32,
    value: u32,
    value_end: u32,
    thought: u32,
}

pub struct Thinker {
    model: Model,
    words: Words,
    signs: Signs,
    places: Vec<Place>,
    count: usize,
}

/// Collects text and signs.
struct Form<'a> {
    words: &'a Words,
    out: Vec<u32>,
    text: String,
}

impl Form<'_> {
    fn say(&mut self, text: &str) {
        self.text.push_str(text);
    }

    fn sign(&mut self, sign: u32) {
        self.out.extend(self.words.read(&std::mem::take(&mut self.text)));
        self.out.push(sign);
    }
}

/// JSON with spaces, as the model learned it.
fn spaced(v: &Value) -> String {
    let list = |all: Vec<String>, open: &str, close: &str| format!("{open}{}{close}", all.join(", "));
    match v {
        Value::Object(m) => list(m.iter().map(|(k, v)| format!("{}: {}", json!(k), spaced(v))).collect(), "{", "}"),
        Value::Array(l) => list(l.iter().map(spaced).collect(), "[", "]"),
        other => other.to_string(),
    }
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| spaced(v), Into::into)
}

/// The names of what a function needs, in order.
fn needs(tool: &Value) -> impl Iterator<Item = &str> {
    tool["parameters"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn best(fits: &[f32], from: impl Iterator<Item = u32>) -> u32 {
    from.max_by(|a, b| fits[*a as usize].total_cmp(&fits[*b as usize])).unwrap_or_default()
}

impl Thinker {
    pub fn new(model: Model, words: Words) -> Result<Thinker, String> {
        let s = |name| words.sign(name);
        let signs = Signs {
            start: s("<|startoftext|>")?,
            begin: s("<|im_start|>")?,
            end: s("<|im_end|>")?,
            call: s("<tool_call>")?,
            call_end: s("</tool_call>")?,
            function: s("<function=")?,
            function_end: s("</function>")?,
            value: s("<parameter=")?,
            value_end: s("</parameter>")?,
            thought: s("</think>")?,
        };
        Ok(Thinker { model, words, signs, places: vec![], count: 0 })
    }

    /// Brings a request in the form "chat completions" into the model's own form. `last` replaces
    /// the last text of the user.
    fn form(&self, body: &Value, last: Option<&str>) -> Result<(Vec<u32>, usize), String> {
        let s = &self.signs;
        let mut f = Form { words: &self.words, out: vec![s.start], text: String::new() };
        let messages = body["messages"].as_array().map_or(&[][..], |m| m);
        let (rules, messages) = match messages.split_first() {
            Some((first, rest)) if first["role"] == "system" => (plain(&first["content"]), rest),
            _ => (String::new(), messages),
        };
        let user = messages.iter().rposition(|m| m["role"] == "user").ok_or("nobody asks anything")?;
        let tools = body["tools"].as_array().map_or(&[][..], |t| t);
        if !rules.is_empty() || !tools.is_empty() {
            f.sign(s.begin);
            f.say("system\n");
            f.say(&rules);
            if !tools.is_empty() {
                f.say(if rules.is_empty() { "" } else { "\n\n" });
                f.sign(self.words.sign("<tools>")?);
                for t in tools {
                    f.say(&format!("\n{}", spaced(&t["function"])));
                }
                f.say("\n");
                f.sign(self.words.sign("</tools>")?);
            }
            f.sign(s.end);
            f.say("\n");
        }
        f.sign(s.begin);
        let common = f.out.len();
        for (n, m) in messages.iter().enumerate() {
            if n > 0 {
                f.sign(s.begin);
            }
            let text = m["content"].as_str().unwrap_or_default();
            match m["role"].as_str() {
                Some("user") => f.say(&format!("user\n{}", last.filter(|_| n == user).unwrap_or(text))),
                Some("assistant") => {
                    f.say("assistant\n");
                    f.sign(self.words.sign("<think>")?);
                    f.sign(self.words.sign("</think>")?);
                    f.say(text);
                    for (n, c) in m["tool_calls"].as_array().into_iter().flatten().enumerate() {
                        let c = &c["function"];
                        let values: Map<String, Value> = match &c["arguments"] {
                            Value::String(t) => serde_json::from_str(t).map_err(|e| e.to_string())?,
                            other => other.as_object().cloned().unwrap_or_default(),
                        };
                        f.say(if n > 0 { "\n\n" } else { "" });
                        f.sign(s.call);
                        f.say("\n");
                        f.sign(s.function);
                        f.say(&format!("{}>\n", plain(&c["name"])));
                        for (k, v) in &values {
                            f.sign(s.value);
                            f.say(&format!("{k}>\n{}\n", plain(v)));
                            f.sign(s.value_end);
                            f.say("\n");
                        }
                        f.sign(s.function_end);
                        f.say("\n");
                        f.sign(s.call_end);
                    }
                }
                Some("tool") => {
                    f.say("tool\n");
                    f.sign(self.words.sign("<tool_response>")?);
                    f.say(&format!("\n{text}\n"));
                    f.sign(self.words.sign("</tool_response>")?);
                }
                _ => return Err("a message is from somebody unknown".into()),
            }
            f.sign(s.end);
            f.say("\n");
        }
        f.sign(s.begin);
        f.say("assistant\n");
        f.sign(self.words.sign("<think>")?);
        f.sign(self.words.sign("</think>")?);
        Ok((f.out, common))
    }

    /// Gets a request ready. A text that is too long loses its end.
    pub fn talk(&self, body: &Value) -> Result<Talk, String> {
        let most = LONGEST - ANSWER;
        let (words, rules) = self.form(body, None)?;
        if words.len() <= most {
            return Ok(Talk { words, rules, cut: false });
        }
        let all = body["messages"].as_array().into_iter().flatten();
        let text = self.words.read(all.rev().find(|m| m["role"] == "user").and_then(|m| m["content"].as_str()).unwrap_or_default());
        // The place where it is cut can need one or two more word parts than before.
        let keep = (text.len() + most).checked_sub(words.len() + 8).ok_or("the talk is too long")?;
        let (words, rules) = self.form(body, Some(&self.words.write(&text[..keep])))?;
        if words.len() <= most { Ok(Talk { words, rules, cut: true }) } else { Err("the talk is too long".into()) }
    }

    /// Reads what every talk with these rules and functions begins with, so that the first real
    /// one is as fast as the others.
    pub fn warm_up(&mut self, team: &mut Team, body: &Value) -> Result<(), String> {
        let mut talk = self.talk(body)?;
        talk.words.truncate(talk.rules);
        self.start(team, &talk, &mut || true);
        Ok(())
    }

    /// Reads the talk. Gives the place where it is in mind, and how well each word fits next.
    fn start(&mut self, team: &mut Team, talk: &Talk, go_on: &mut dyn FnMut() -> bool) -> Option<(usize, Vec<f32>, usize)> {
        self.count += 1;
        let words = &talk.words;
        // How far each place is of use. At least one word must be read, or there is no answer.
        let known = |p: &Place| {
            let same = p.words.iter().zip(&words[..words.len() - 1]).take_while(|(a, b)| a == b).count();
            p.marks.iter().take_while(|m| m.0 <= same).count()
        };
        let found = (0..self.places.len()).map(|n| (known(&self.places[n]), n)).max();
        let at = match found {
            // The first mark is the empty mind. It is of no use.
            Some((marks, n)) if marks > 1 => n,
            _ if self.places.len() < PLACES => {
                let mind = self.model.mind();
                self.places.push(Place { marks: vec![(0, mind.near())], mind, words: vec![], used: 0 });
                self.places.len() - 1
            }
            _ => (0..PLACES).min_by_key(|n| self.places[*n].used)?,
        };
        let marks = known(&self.places[at]);
        let place = &mut self.places[at];
        place.used = self.count;
        place.marks.truncate(marks);
        let from = place.back(&self.model);
        let middle = Some(talk.rules).filter(|m| *m > from && *m < words.len());
        let mut fits = vec![];
        for end in middle.into_iter().chain([words.len()]) {
            fits = place.read(team, &self.model, &words[place.words.len()..end], go_on)?;
            place.marks.push((end, place.mind.near()));
        }
        Some((at, fits, words.len() - from))
    }

    /// `go_on` is asked often. `None`: it said no, because nobody waits for the answer any more.
    pub fn answer(&mut self, team: &mut Team, body: &Value, talk: &Talk, go_on: &mut dyn FnMut() -> bool) -> Option<Result<Answer, String>> {
        let tools: Vec<&Value> = body["tools"].as_array().into_iter().flatten().map(|t| &t["function"]).collect();
        let (at, fits, read) = self.start(team, talk, go_on)?;
        let mut w = Writer { model: &self.model, words: &self.words, place: &mut self.places[at], fits, next: vec![], from: talk.words.len(), go_on };
        let (s, plain) = (&self.signs, self.words.signs_from);
        let mut text = vec![];
        let calls = !tools.is_empty() && body["tool_choice"] == "required" || loop {
            if w.full() {
                break false; // what is there is still of use
            }
            let next = best(&w.fits, (0..plain).chain([s.end, s.thought]).chain((!tools.is_empty()).then_some(s.call)));
            if next == s.end || !tools.is_empty() && text.len() >= BEFORE_A_CALL {
                break false;
            }
            if next == s.thought {
                // Until here, it only thought out loud.
                text.clear();
                w.write(team, &[next])?;
                continue;
            }
            if next == s.call {
                break true;
            }
            text.push(next);
            w.write(team, &[next])?;
        };
        let mut call = None;
        if calls {
            match w.call(team, s, &tools)? {
                Ok(c) => call = Some(c),
                Err(e) => return Some(Err(e)),
            }
        }
        let wrote = w.place.words.len() + w.next.len() - w.from;
        // The next request of this talk goes on from here.
        w.place.marks.push((w.place.words.len(), w.place.mind.near()));
        Some(Ok(Answer { text: self.words.write(&text).trim().into(), call, read, wrote }))
    }
}

impl Place {
    /// Goes back to the last mark, and gives its count.
    fn back(&mut self, model: &Model) -> usize {
        let (count, near) = self.marks.last().expect("the first mark stays");
        self.mind.back(model, *count, near);
        self.words.truncate(*count);
        *count
    }

    fn read(&mut self, team: &mut Team, model: &Model, words: &[u32], go_on: &mut dyn FnMut() -> bool) -> Option<Vec<f32>> {
        let fits = model.read(team, &mut self.mind, words, go_on);
        if fits.is_none() {
            self.back(model);
        } else {
            self.words.extend(words);
        }
        fits
    }
}

/// Writes an answer, word part by word part.
struct Writer<'a> {
    model: &'a Model,
    words: &'a Words,
    place: &'a mut Place,
    fits: Vec<f32>,
    /// Written, but not yet read again by the model. It reads many together faster.
    next: Vec<u32>,
    from: usize,
    go_on: &'a mut dyn FnMut() -> bool,
}

impl Writer<'_> {
    fn full(&self) -> bool {
        self.place.words.len() + self.next.len() - self.from + FORM >= ANSWER
    }

    fn write(&mut self, team: &mut Team, words: &[u32]) -> Option<()> {
        self.next.extend(words);
        self.fits = self.place.read(team, self.model, &std::mem::take(&mut self.next), self.go_on)?;
        Some(())
    }

    fn form(&mut self, text: &str, sign: Option<u32>) {
        self.next.extend(self.words.read(text));
        self.next.extend(sign);
    }

    fn call(&mut self, team: &mut Team, s: &Signs, tools: &[&Value]) -> Option<Result<(String, Value), String>> {
        self.next.push(s.call);
        self.form("\n", Some(s.function));
        let mut names: Vec<(&Value, Vec<u32>)> = tools.iter().map(|t| (*t, self.words.read(&format!("{}>\n", plain(&t["name"]))))).collect();
        for at in 0.. {
            if names.len() == 1 {
                self.next.extend(&names[0].1[at..]);
                break;
            }
            self.write(team, &[])?;
            let next = best(&self.fits, names.iter().filter_map(|n| n.1.get(at).copied()));
            names.retain(|n| n.1.get(at) == Some(&next));
            if names.is_empty() {
                return Some(Err("two functions have the same name".into()));
            }
            self.next.push(next);
        }
        let tool = names[0].0;
        let mut values = Map::new();
        for name in needs(tool) {
            self.next.push(s.value);
            self.form(&format!("{name}>\n"), None);
            self.write(team, &[])?;
            let mut value = vec![];
            loop {
                let next = best(&self.fits, (0..self.words.signs_from).chain([s.value_end]));
                if next == s.value_end {
                    break;
                }
                if self.full() {
                    return Some(Err("its answer has no end".into()));
                }
                value.push(next);
                self.write(team, &[next])?;
                // Sometimes it misspells the sign for the end.
                if self.words.write(&value).contains("\n</param") {
                    break;
                }
            }
            self.next.push(s.value_end);
            self.form("\n", None);
            let text = self.words.write(&value);
            let text = text.split_once("\n</param").map_or(&*text, |t| t.0);
            let text = text.strip_suffix('\n').unwrap_or(text);
            let is_text = tool["parameters"]["properties"][name]["type"] == "string";
            let other = if is_text { None } else { serde_json::from_str(text.trim()).ok() };
            values.insert(name.into(), other.unwrap_or_else(|| text.into()));
        }
        Some(Ok((plain(&tool["name"]), values.into())))
    }
}
