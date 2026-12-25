use super::*;
use crate::mic::RATE;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

// ---- Names

#[test]
fn names_that_sound_like_common_words_are_put_back() {
    for (heard, want) in [
        ("Open Plug.", "Open Claude."),
        ("Open clog.", "Open Claude."),
        ("Opened Claude.", "Open Claude."),
        ("open cloud", "Open Claude"),
        ("Hey musket, run cloth and make a small calculator in this folder.", "Hey Mascot, run Claude and make a small calculator in this folder."),
        ("Use codecs to fix the login page of my Lumira website", "Use Codex to fix the login page of my Lumora website"),
        ("Remember that the lane warden meeting is on Friday", "Remember that the LaneWarden meeting is on Friday"),
        ("open g mail", "Open Gmail"),
    ] {
        assert_eq!(words::fix_names(heard), want, "{heard}");
    }
}

#[test]
fn common_words_stay_in_every_other_place() {
    for same in [
        "Open cloud storage.",
        "Remember that the cloth is in the plot behind the house.",
        "Search for a plug and a clot of paint.",
        "Research the lord of the rings.",
        "Delete the file called cloud from my folder.",
        "Buy a muscat grape basket.",
        "",
    ] {
        assert_eq!(words::fix_names(same), same);
    }
}

// ---- The sound itself

fn tone(loud: f32, seconds: f32) -> Vec<f32> {
    (0..(seconds * RATE as f32) as usize).map(|i| loud * (i as f32 * 0.17).sin()).collect()
}

/// The same noise each time.
fn noise(loud: f32, seconds: f32) -> Vec<f32> {
    let mut x = 1u32;
    let mut next = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 16) as f32 / 32768.0 - 1.0
    };
    (0..(seconds * RATE as f32) as usize).map(|_| next() * loud).collect()
}

/// A second of room, two seconds of voice, a second of room.
fn talk(room: f32, voice: f32) -> Vec<f32> {
    [noise(room, 1.0), tone(voice, 2.0), noise(room, 1.0)].concat()
}

#[test]
fn bad_sound_gets_useful_advice() {
    let advice = |sound: &[f32], heard| sound::measure(sound).advice(heard).unwrap_or("fine");
    assert_eq!(advice(&talk(0.001, 0.1), true), "fine");
    for (sound, heard, says) in [
        (tone(0.1, 0.2), false, "too short"),
        (vec![], false, "too short"),
        (vec![0.0; RATE * 2], false, "no sound at all"),
        (noise(0.002, 3.0), false, "only the room"),
        (talk(0.0002, 0.002), false, "too quiet"),
        (talk(0.0001, 0.0012), true, "very quiet"),
        (talk(0.001, 3.0).iter().map(|x| x.clamp(-1.0, 1.0)).collect(), true, "too loud"),
        (talk(0.1, 0.1), true, "noisy"),
        (talk(0.001, 0.1), false, "did not hear any words"),
    ] {
        assert!(advice(&sound, heard).contains(says), "wanted \"{says}\", got \"{}\"", advice(&sound, heard));
    }
    assert!(sound::level(&noise(0.0001, 0.1)) < 0.1 && sound::level(&tone(0.1, 0.1)) > 0.8);
}

#[test]
fn quiet_voices_get_louder_and_loud_ones_stay_as_they_are() {
    let peak = |s: &[f32]| s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    let through = |loud: f32| sound::Boost::default().apply(&tone(loud, 0.1));
    assert!(peak(&through(0.01)) > 0.05);
    for loud in [0.3, 1.0] {
        assert_eq!(through(loud), tone(loud, 0.1));
    }
    // A voice that gets loud in the middle never breaks up.
    let mut b = sound::Boost::default();
    assert!([0.01, 0.1, 0.9, 0.01].iter().all(|l| peak(&b.apply(&tone(*l, 0.1))) <= 0.9));
}

// ---- The ears. `scripts/get-ears.ps1` puts them in the folder `ears`.

fn ears_folder() -> PathBuf {
    std::env::var_os("MASCOT_EARS").map_or(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ears"), PathBuf::from)
}

fn ears() -> ears::Ears {
    let folder = std::path::absolute(ears_folder()).unwrap();
    ears::Ears::load(&folder).unwrap_or_else(|e| panic!("{e} Run scripts\\get-ears.ps1 first."))
}

/// Sends the sound at once. Also gives the words that showed before the end.
fn follow(ears: &ears::Ears, sound: &[f32]) -> (String, Vec<String>) {
    let (tx, rx) = mpsc::channel();
    let live = Mutex::new(vec![]);
    let mut all = vec![];
    let words = std::thread::scope(|s| {
        s.spawn(move || {
            for p in sound.chunks(RATE / 50) {
                tx.send(p.to_vec()).unwrap();
            }
        });
        ears.follow(&rx, &mut all, |w| live.lock().unwrap().push(w)).unwrap()
    });
    assert_eq!(all.len(), sound.len());
    (words, live.into_inner().unwrap())
}

#[test]
fn a_human_voice_is_understood_and_silence_gives_no_words() {
    let ears = ears();
    let sound = mic::read_wav(&ears_folder().join("test-voice.wav")).unwrap();
    let (words, _) = follow(&ears, &sound[..RATE * 12]);
    println!("heard: {words}");
    for part in ["it was the best of times", "it was the worst of times", "the age of wisdom"] {
        assert!(words.to_lowercase().contains(part), "{words}");
    }
    for (what, quiet) in [("silence", vec![0.0; RATE * 3]), ("room noise", noise(0.001, 3.0)), ("loud noise", noise(0.05, 3.0)), ("nothing", vec![])] {
        assert_eq!(follow(&ears, &quiet).0, "", "{what}");
    }
}

/// Our own code for the appliance hears what the maker's library hears.
#[test]
fn our_own_ears_hear_the_same() {
    let start = Instant::now();
    let ears = own::Ears::load(&ears_folder()).unwrap();
    println!("loaded in {:?}", start.elapsed());
    let sound = mic::read_wav(&ears_folder().join("test-voice.wav")).unwrap();
    let hear = |sound: &[f32]| {
        let (tx, rx) = mpsc::channel();
        sound.chunks(RATE / 50).for_each(|p| tx.send(p.to_vec()).unwrap());
        drop(tx);
        let start = Instant::now();
        let words = ears.follow(&rx, &mut vec![], |_| {}).unwrap();
        println!("{} s of sound in {:?}: {words}", sound.len() / RATE, start.elapsed());
        words
    };
    for seconds in [3, 25] {
        let part = &sound[..RATE * seconds];
        let (ours, theirs) = (plain(&hear(part)), plain(&follow(&self::ears(), part).0));
        println!("the maker's library: {}", theirs.join(" "));
        assert!(mistakes(&theirs, &ours) * 20 <= theirs.len(), "more than 1 word in 20 is different");
    }
    for (what, quiet) in [("silence", vec![0.0; RATE * 3]), ("room noise", noise(0.001, 3.0)), ("loud noise", noise(0.05, 3.0)), ("nothing", vec![])] {
        assert_eq!(hear(&quiet), "", "{what}");
    }
}

/// The folder has the user's name in it, and the library reads only simple letters.
#[test]
fn ears_load_from_a_folder_with_any_letters() {
    let t = tempfile::tempdir().unwrap();
    let folder = t.path().join("Zoë आयुष");
    std::fs::create_dir(&folder).unwrap();
    for f in FILES {
        std::fs::hard_link(ears_folder().join(f), folder.join(f)).or_else(|_| std::fs::copy(ears_folder().join(f), folder.join(f)).map(drop)).unwrap();
    }
    ears::Ears::load(&folder).map(drop).unwrap();
}

#[test]
fn missing_ears_are_an_error_and_not_a_crash() {
    let t = tempfile::tempdir().unwrap();
    assert!(ears::Ears::load(t.path()).is_err_and(|e| e.contains("missing")));
    for f in FILES {
        std::fs::write(t.path().join(f), "broken").unwrap();
    }
    assert!(ears::Ears::load(t.path()).is_err());
}

// ---- Whole sentences, at the speed of speech, through the same code as the window uses.
// They need the Indian English voices of Windows, so build servers skip them. Run by hand:
//   cargo test -p voice sentences_ravi -- --ignored --nocapture

/// Ten-word commands, app names, names of people and places, and numbers.
const SENTENCES: [&str; 15] = [
    "Open Chrome and search for cheap flights from Mumbai to Delhi",
    "Open Gmail",
    "Open Claude",
    "Hey Mascot, run Claude and make a small calculator in this folder",
    "Use Codex to fix the login page of my Lumora website",
    "Remember that the LaneWarden meeting is on Friday at four thirty",
    "Pay two hundred and fifty rupees to Test Shop for a pen",
    "How much battery and storage do I have left on this laptop",
    "Research solar eclipses and make a summary file for my school",
    "Send a message to Priya saying I will reach by nine fifteen",
    "Delete the file called old notes from my documents folder please",
    "What is seventeen thousand four hundred and twenty divided by twelve",
    "Order one margherita pizza to twelve Test Street, Pune",
    "Open Gmail in Chrome and then open the Lumora project folder",
    "Stop everything now",
];

/// Lets a voice of Windows say a text. Gives a WAV file.
fn say(voice: &str, text: &str) -> windows::core::Result<Vec<u8>> {
    use windows::{Media::SpeechSynthesis::SpeechSynthesizer, Storage::Streams::DataReader, core::HSTRING};
    let s = SpeechSynthesizer::new()?;
    let voices = SpeechSynthesizer::AllVoices()?;
    let v = voices.into_iter().find(|v| v.DisplayName().is_ok_and(|n| n.to_string().contains(voice)));
    s.SetVoice(&v.unwrap_or_else(|| panic!("Windows has no voice called {voice}")))?;
    let sound = s.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
    let size = sound.Size()?;
    let reader = DataReader::CreateDataReader(&sound.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size as u32)?.join()?;
    let mut wav = vec![0; size as usize];
    reader.ReadBytes(&mut wav)?;
    Ok(wav)
}

/// Lower case words without signs, with numbers written one way.
fn plain(text: &str) -> Vec<String> {
    let mut t = text.to_lowercase();
    for (a, b) in [
        ("two hundred and fifty rupees", "250"), ("250 rupees", "250"), ("₹250", "250"), ("rs 250", "250"),
        ("four thirty", "430"), ("4:30", "430"), ("nine fifteen", "915"), ("9:15", "915"),
        ("seventeen thousand four hundred and twenty", "17420"), ("17,420", "17420"), ("twelve", "12"),
    ] {
        t = t.replace(a, b);
    }
    t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

/// How many words are wrong, missing or too many.
fn mistakes(want: &[String], got: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=got.len()).collect();
    for (i, w) in want.iter().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, g) in got.iter().enumerate() {
            let best = (before + usize::from(w != g)).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], best);
        }
    }
    row[got.len()]
}

/// The user holds the button, says it, waits 0.3 seconds, and lets go.
fn talk_test(voice: &str) {
    let t = tempfile::tempdir().unwrap();
    let wav = t.path().join("say.wav");
    // SAFETY: only this test runs in this process (see how to run it above).
    unsafe {
        std::env::set_var("MASCOT_EARS", std::path::absolute(ears_folder()).unwrap());
        std::env::set_var("MASCOT_MIC", &wav);
    }
    let (mut wrong, mut all, mut slowest) = (0, 0, 0.0_f32);
    for text in SENTENCES {
        std::fs::write(&wav, say(voice, text).unwrap()).unwrap();
        let long = Duration::from_secs_f32(mic::read_wav(&wav).unwrap().len() as f32 / RATE as f32);
        let (release, live) = (AtomicBool::new(false), Mutex::new(Live::default()));
        let (heard, wait) = std::thread::scope(|s| {
            let let_go = s.spawn(|| {
                while !live.lock().unwrap().ready {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(long + Duration::from_millis(300));
                release.store(true, Ordering::SeqCst);
                Instant::now()
            });
            let heard = listen(&release, &live, || {}).unwrap();
            (heard, let_go.join().unwrap().elapsed().as_secs_f32())
        });
        let (want, got) = (plain(text), plain(&heard.words));
        let m = mistakes(&want, &got);
        println!("| {text} | {} | {m} of {} | {wait:.2} s | {}", heard.words, want.len(), heard.advice.unwrap_or_default());
        (wrong, all, slowest) = (wrong + m, all + want.len(), slowest.max(wait));
    }
    println!("{voice}: {wrong} of {all} words wrong, slowest answer {slowest:.2} s");
    assert!(wrong * 10 < all, "more than 1 word in 10 is wrong");
    assert!(slowest < 2.0, "too slow");
}

#[test]
#[ignore = "needs the Indian English voices of Windows, and to run alone"]
fn sentences_ravi() {
    talk_test("Ravi");
}

#[test]
#[ignore = "needs the Indian English voices of Windows, and to run alone"]
fn sentences_heera() {
    talk_test("Heera");
}

/// The same sentences at once, from very quiet to loud, with a little room noise.
#[test]
#[ignore = "needs the Indian English voices of Windows"]
fn quiet_and_loud_voices() {
    let ears = ears();
    let wavs: Vec<Vec<f32>> = SENTENCES
        .iter()
        .map(|t| {
            let f = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(f.path(), say("Heera", t).unwrap()).unwrap();
            mic::read_wav(f.path()).unwrap()
        })
        .collect();
    let mut worst = 0;
    for loud in [0.01, 0.03, 0.1, 0.3, 1.0] {
        let mut wrong = 0;
        for (text, wav) in SENTENCES.iter().zip(&wavs) {
            let room = noise(0.0003, 60.0);
            let quiet: Vec<f32> = [0.0; RATE / 2].iter().chain(wav).chain(&[0.0; RATE / 3]).zip(&room).map(|(x, n)| x * loud + n).collect();
            wrong += mistakes(&plain(text), &plain(&words::fix_names(&follow(&ears, &quiet).0)));
        }
        println!("volume {loud}: {:?}, {wrong} of 130 words wrong", sound::measure(&wavs[0].iter().map(|x| x * loud).collect::<Vec<_>>()));
        worst = worst.max(wrong);
    }
    assert!(worst < 20, "{worst} words wrong");
}

#[test]
#[ignore = "opens the real microphone and speaker. Shows only how loud it is, never the words"]
fn microphone_and_speaker_open() {
    let (release, pressed, awake) = (AtomicBool::new(false), Instant::now(), std::sync::OnceLock::new());
    let mut all = vec![];
    std::thread::scope(|s| {
        s.spawn(|| {
            awake.wait();
            std::thread::sleep(Duration::from_secs(2));
            release.store(true, Ordering::SeqCst);
        });
        mic::record(&release, || awake.set(pressed.elapsed()).unwrap(), |p| all.extend_from_slice(p)).unwrap();
    });
    println!("ready after {:?}, {:?}", awake.get().unwrap(), sound::measure(&all));
    assert!((RATE * 19 / 10..RATE * 22 / 10).contains(&all.len()), "{} numbers in 2 seconds", all.len());
    speak("Hi", &AtomicBool::new(false)).unwrap();
}

#[test]
#[ignore = "needs the speech engine and the Indian English voices of Windows, and to run alone"]
fn without_the_ears_the_windows_engine_takes_over() {
    let t = tempfile::tempdir().unwrap();
    let wav = t.path().join("say.wav");
    std::fs::write(&wav, say("Heera", "How much battery and storage do I have").unwrap()).unwrap();
    // SAFETY: only this test runs in this process.
    unsafe {
        std::env::set_var("MASCOT_EARS", t.path());
        std::env::set_var("MASCOT_MIC", &wav);
    }
    let release = AtomicBool::new(false);
    let heard = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            release.store(true, Ordering::SeqCst);
        });
        listen(&release, &Mutex::default(), || {}).unwrap()
    });
    println!("{heard:?}");
    assert!(heard.words.to_lowercase().contains("battery"));
    assert!(heard.advice.unwrap().contains("weak speech engine"));
}

// ---- The voice of the appliance. `scripts/get-voice.ps1` puts it in the folder `voice`.

fn voice_folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../voice")
}

fn mouth() -> speech::Mouth {
    speech::Mouth::load(&voice_folder()).unwrap_or_else(|e| panic!("{e} Run scripts\\get-voice.ps1 first."))
}

/// What the agent says, and how the ears should write it down.
const ANSWERS: [(&str, &str); 12] = [
    ("Battery: 80%, plugged in. Storage: 12.5 GB free of 64 GB.", "battery 80 plugged in storage 12 5gb free of 64gb"),
    ("I saved the summary of solar eclipses in your folder.", "i saved the summary of solar eclipses in your folder"),
    ("Your meeting is on 2026-12-31 at 9:05.", "your meeting is on december 31 2026 at 9 05"),
    ("Done. I made 3 files and checked them twice.", "done i made three files and checked them twice"),
    ("The network cable is not connected, so I can't look that up.", "the network cable is not connected so i can't look that up"),
    ("Tea is an aromatic drink. People make it with hot water and fresh leaves.", "tea is an aromatic drink people make it with hot water and fresh leaves"),
    ("May I pay $25 to the test shop?", "may i pay 25 to the test shop"),
    ("I found 1,250 results on en.wikipedia.org.", "i found 1250 results on en wikipedia org"),
    ("I stopped everything. Nothing was sent.", "i stopped everything nothing was sent"),
    ("The page says that the train leaves at 17:45 from the 2nd platform.", "the page says that the train leaves at 1745 from the second platform"),
    ("Remember: the doctor will see you on Friday morning.", "remember the doctor will see you on friday morning"),
    ("I am not sure what you mean. Do you want me to open the file or delete it?", "i am not sure what you mean do you want me to open the file or delete it"),
];

#[test]
fn our_own_ears_understand_our_own_voice() {
    let (ears, start) = (ears(), Instant::now());
    let mouth = mouth();
    println!("the voice loaded in {:?}", start.elapsed());
    let (mut wrong, mut all) = (0, 0);
    for (text, want) in ANSWERS {
        let start = Instant::now();
        let mut first = None;
        let mut sound = vec![0.0; RATE / 2];
        mouth.say(text, |part| {
            first.get_or_insert(start.elapsed());
            sound.extend(speech::at_rate(part, RATE));
            true
        });
        let took = start.elapsed();
        sound.extend([0.0; RATE / 2]);
        let heard = plain(&follow(&ears, &sound).0);
        let want = plain(want);
        let m = mistakes(&want, &heard);
        println!("{m} wrong, {:.1} s of sound in {took:?}, the first after {:?}: {}", sound.len() as f32 / RATE as f32, first.unwrap(), heard.join(" "));
        (wrong, all) = (wrong + m, all + want.len());
    }
    println!("{wrong} of {all} words");
    assert!(wrong * 10 <= all, "{wrong} of {all} words are wrong");
}

/// The test of the whole appliance records what its speaker says.
#[test]
#[ignore = "needs a recording: scripts\\appliance.ps1 test"]
fn the_appliance_says_the_answer() {
    let all = std::fs::read(std::env::var("MASCOT_SPEAKER").unwrap()).unwrap();
    // Without the head of the file.
    let all: Vec<f32> = all[44..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
    // From 48,000 numbers in one second and two sides to 16,000 and one side.
    let sound: Vec<f32> = all.as_chunks::<6>().0.iter().map(|t| t.iter().sum::<f32>() / 6.0).collect();
    let words = follow(&ears(), &sound).0.to_lowercase();
    println!("the speaker said: {words}");
    for part in ["battery", "storage", "free of", "network", "not connected"] {
        assert_eq!(words.matches(part).count(), 1, "{part}: {words}");
    }
}

#[test]
fn numbers_and_short_forms_become_words() {
    for (text, want) in [
        ("0", "zero."),
        ("21 files", "twenty-one files."),
        ("300 of 1,000,000", "three hundred of one million."),
        ("In 1999 and 2005 and 2026", "In nineteen ninety-nine and two thousand five and twenty twenty-six."),
        ("3.14", "three point one four."),
        ("0.05 kg", "zero point zero five kilograms."),
        ("1 GB", "one gigabyte."),
        ("50% of it", "fifty percent of it."),
        ("-5°C", "minus five degrees Celsius."),
        ("$1", "one dollar."),
        ("₹2,500.50", "two thousand five hundred rupees fifty."),
        ("$1.5 million", "one point five million dollars."),
        ("on 2026-02-01", "on February first, twenty twenty-six."),
        ("at 10:00", "at ten o'clock."),
        ("the 12th and the 20th", "the twelfth and the twentieth."),
        ("3-5 days", "three to five days."),
        ("call 0123456789", "call zero one two three four five six seven eight nine."),
        ("see https://www.example.org/a/b?c=1, please", "see example dot org, please."),
        ("- one\n- two", "one. two."),
        ("**Tea** & milk", "Tea and milk."),
        ("MascotOS", "Mascot OS."),
        ("e.g. 9 a.m. today", "for example nine AM today."),
    ] {
        assert_eq!(read::spoken(text).split_whitespace().collect::<Vec<_>>().join(" ").replace(" .", ".").replace(" ,", ","), want, "{text}");
    }
}

#[test]
fn an_answer_that_nobody_wants_to_hear_any_more_ends() {
    let mut parts = 0;
    mouth().say(&"This is a sentence that goes on for quite some time, as sentences do. ".repeat(20), |_| {
        parts += 1;
        parts < 2
    });
    assert_eq!(parts, 2);
}

#[test]
fn every_text_is_safe_to_say() {
    let mouth = mouth();
    let long = "a".repeat(5000);
    for text in ["", " ", "...", "🎉🎉", "आयुष", "\u{0}\u{7}", "-", "'", "''s", "$", "%", "1,,2..3", "99:99", "0000-00-00", "9999999999999999999999999999", "3/4", "C:\\Users\\x", &long] {
        mouth.reader.signs(text); // and no crash
    }
    // Words in no list are spelled by a small model.
    let signs = mouth.reader.signs("Lumora blorptangle").concat();
    assert!(signs.len() > 12, "{signs}");
    // Signs that nobody can say are left out, and the rest is said.
    assert_eq!(mouth.reader.signs("Hello 🎉 there"), mouth.reader.signs("Hello there"));
}

#[test]
fn a_missing_or_damaged_voice_is_an_error_and_not_a_crash() {
    let t = tempfile::tempdir().unwrap();
    assert!(speech::Mouth::load(t.path()).is_err_and(|e| e.contains("missing")));
    for f in speech::FILES {
        std::fs::write(t.path().join(f), "broken").unwrap();
    }
    assert!(speech::Mouth::load(t.path()).is_err());
}
