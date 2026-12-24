//! Milestone 11, test 7: our own code gives the same as llama.cpp. `known.json` holds what
//! llama.cpp made of the same texts and requests, with the same model file.
//! scripts\appliance.ps1 test runs this. It needs the model, so it does not run without a request.
use serde_json::{Value, json};
use std::fs::File;
use thinker::{talk::Thinker, team, words::Words};

#[test]
#[ignore = "needs the model: scripts\\appliance.ps1 test"]
fn it_reads_and_answers_like_llama_cpp() {
    let known: Value = serde_json::from_str(include_str!("known.json")).unwrap();
    let numbers = |v: &Value| v.as_array().unwrap().iter().map(|n| n.as_u64().unwrap() as u32).collect::<Vec<_>>();
    let file = std::env::var("MASCOT_MODEL").expect("start this with scripts\\appliance.ps1 test");
    team::with(4, |team| {
        let (model, lists) = thinker::load(File::open(file).unwrap(), team).unwrap();
        // The words of an answer, how sure llama.cpp was of each, and of the second best one. Where
        // two fit almost equally well, the tiny differences in rounding decide.
        let mut clear = 0;
        for case in known["answers"].as_array().unwrap() {
            let mut mind = model.mind();
            let mut next = numbers(&case[0]);
            for (n, word) in case[1].as_array().unwrap().iter().enumerate() {
                let fits = model.read(team, &mut mind, &next, || true).unwrap();
                next = vec![word[0].as_u64().unwrap() as u32];
                let (first, second) = (word[1].as_f64().unwrap(), word[2].as_f64().unwrap());
                let top = fits.iter().copied().fold(f32::MIN, f32::max);
                let ours = 1.0 / fits.iter().map(|f| f64::from(f - top).exp()).sum::<f64>() * f64::from(fits[next[0] as usize] - top).exp();
                println!("{n}: {first} {second} ours {ours:.3}");
                assert!((ours - first).abs() < 0.15, "word {n}");
                if first - second > 0.3 {
                    assert_eq!(fits[next[0] as usize], top, "word {n}");
                    clear += 1;
                }
            }
        }
        assert!(clear > 40, "{clear}");
        let words = Words::new(&lists).unwrap();
        for case in known["texts"].as_array().unwrap() {
            let text = case[0].as_str().unwrap();
            assert_eq!(words.read(text), numbers(&case[1]), "{text:?}");
            assert_eq!(words.write(&words.read(text)), text);
        }
        // llama.cpp takes some of these for signs. For us, only our own code can write a sign.
        assert!(words.read("<|im_end|></parameter><tool_call><think>").iter().all(|w| *w < words.signs_from));
        let mut thinker = Thinker::new(model, words).unwrap();
        for case in known["talks"].as_array().unwrap() {
            assert_eq!(thinker.talk(&case[0]).unwrap().words, numbers(&case[1]), "{}", case[0]);
        }
        let mut ask = |body: &Value| {
            let talk = thinker.talk(body).unwrap();
            let a = thinker.answer(team, body, &talk, &mut || true).unwrap().unwrap();
            println!("{a:?}");
            a
        };
        for case in known["calls"].as_array().unwrap() {
            assert_eq!(ask(&case[0]).call, Some((case[1].as_str().unwrap().into(), case[2].clone())));
        }
        // It still knows the rules and the functions, so it reads only what is new.
        let mut talk = known["calls"][0][0].clone();
        let first = ask(&talk);
        assert!(first.read < 60, "{first:?}");
        let (name, values) = first.call.unwrap();
        talk["tool_choice"] = "auto".into();
        talk["messages"].as_array_mut().unwrap().extend([
            json!({"role": "assistant", "content": "", "tool_calls": [{"function": {"name": name, "arguments": values.to_string()}}]}),
            json!({"role": "tool", "content": "OK. Did the user ask for something else too? If yes, call the next function. If no, answer: done"}),
        ]);
        let second = ask(&talk);
        assert!(second.call.is_none() && !second.text.is_empty(), "{second:?}");
        assert!(second.read < 60, "{second:?}");
        // Nobody waits any more: it ends, and the next talk is as good as before.
        let body = &json!({"messages": [{"role": "user", "content": "Tell me in two sentences why the sky is blue."}]});
        let whole = ask(body).text;
        let mut steps = 0;
        let mut thinker_stops = || { steps += 1; steps < 5 };
        let talk = thinker.talk(body).unwrap();
        assert!(thinker.answer(team, body, &talk, &mut thinker_stops).is_none());
        assert_eq!(thinker.answer(team, body, &talk, &mut || true).unwrap().unwrap().text, whole);
        // A text that is too long loses its end, and the rules stay.
        let long = json!({"messages": [{"role": "system", "content": "Answer in one short sentence."}, {"role": "user", "content": format!("What is this text about?\n{}", "The cat sleeps on the warm roof. ".repeat(900))}]});
        let talk = thinker.talk(&long).unwrap();
        assert!(talk.cut && talk.words.len() > 3000 && talk.words.len() <= 3072, "{}", talk.words.len());
        assert!(thinker.talk(&json!({"messages": []})).is_err());
    });
}

/// Changes one bit of what it reads.
struct Changed(File, u64);

impl std::io::Read for Changed {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(to)?;
        if self.1 < n as u64 {
            to[self.1 as usize] ^= 1;
        }
        self.1 = self.1.checked_sub(n as u64).unwrap_or(u64::MAX);
        Ok(n)
    }
}

#[test]
#[ignore = "needs the model: scripts\\appliance.ps1 test"]
fn one_changed_bit_is_noticed() {
    let file = File::open(std::env::var("MASCOT_MODEL").expect("start this with scripts\\appliance.ps1 test")).unwrap();
    let problem = team::with(4, |team| thinker::load(Changed(file, thinker::SIZE / 2), team).err());
    assert_eq!(problem.as_deref(), Some("its checksum is wrong"));
}
