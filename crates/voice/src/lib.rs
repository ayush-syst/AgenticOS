//! Hearing and speaking with the speech engine that is part of Windows. No sound and no text
//! leaves this computer.
// ponytail: this old engine mishears more than cloud speech. A local Whisper model is the upgrade.
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::{HSTRING, Interface, PWSTR, Result as Win};

/// How long to wait for the end of a sentence after the button is let go.
const TAIL: Duration = Duration::from_millis(2500);
/// The microphone never stays open longer than this, even if the "let go" gets lost.
const LONGEST: Duration = Duration::from_secs(60);

fn start_com() {
    // SAFETY: allowed any number of times on a thread. The result only says "already done".
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Listens to the microphone until `release` is set. Returns the words.
pub fn listen(release: &AtomicBool, ready: impl FnOnce()) -> Result<String, String> {
    start_com();
    // SAFETY: plain COM calls on objects this function owns.
    let mic = unsafe { CoCreateInstance::<_, ISpMMSysAudio>(&SpMMAudioIn, None, CLSCTX_ALL) };
    let mic = mic.map_err(|e| format!("I can't use the microphone: {}", e.message()))?;
    hear(&mic, Some(release), ready).map_err(|e| {
        format!("I can't hear you. Check that a microphone is connected and allowed in Windows settings. ({})", e.message())
    })
}

/// Reads speech from a WAV file.
pub fn listen_to_file(wav: &Path) -> Result<String, String> {
    start_com();
    // SAFETY: as above.
    let go = || unsafe {
        let s: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        s.BindToFile(&HSTRING::from(wav), SPFM_OPEN_READONLY, None, None, 0)?;
        hear(&s, None, || {})
    };
    go().map_err(|e: windows::core::Error| e.message())
}

fn hear(input: &impl Interface, release: Option<&AtomicBool>, ready: impl FnOnce()) -> Win<String> {
    let flag = |e: SPEVENTENUM| 1u64 << e.0;
    // The two extra bits are the check value that SPFEI() adds in the C header.
    let events = flag(SPEI_RECOGNITION) | flag(SPEI_SOUND_START) | flag(SPEI_SOUND_END) | flag(SPEI_END_SR_STREAM) | (1 << 30) | (1 << 33);
    // SAFETY: COM calls on objects that live to the end of this function. Each event that
    // carries an object is turned into an owned value once, so it is released once.
    unsafe {
        let engine: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
        engine.SetInput(&input.cast::<windows::core::IUnknown>()?, true)?;
        let context = engine.CreateRecoContext()?;
        context.SetNotifyWin32Event()?;
        context.SetInterest(events, events)?;
        let grammar = context.CreateGrammar(0)?;
        add_commands(&grammar)?;
        ready();

        let start = Instant::now();
        let mut words: Vec<String> = vec![];
        let mut talking = false;
        let mut let_go: Option<Instant> = None;
        loop {
            let _ = context.WaitForNotifyEvent(60);
            let mut e = SPEVENT::default();
            let mut n = 0;
            while context.GetEvents(1, &mut e, &mut n).is_ok() && n == 1 {
                // The kind is in the low half and the type of lParam in the high half.
                let kind = SPEVENTENUM(e._bitfield & 0xffff);
                let holds_object = (e._bitfield >> 16) == SPET_LPARAM_IS_OBJECT.0;
                if kind == SPEI_RECOGNITION && holds_object {
                    let result = ISpRecoResult::from_raw(e.lParam.0 as *mut c_void);
                    let mut text = PWSTR::null();
                    result.GetText(u32::MAX, u32::MAX, true, &mut text, None)?;
                    words.push(text.to_string().unwrap_or_default());
                    CoTaskMemFree(Some(text.0.cast()));
                    talking = false;
                } else if kind == SPEI_SOUND_START {
                    talking = true;
                } else if kind == SPEI_END_SR_STREAM {
                    return Ok(tidy(&words));
                }
            }
            if let Some(r) = release
                && (r.load(Ordering::SeqCst) || start.elapsed() > LONGEST)
            {
                let since = let_go.get_or_insert_with(Instant::now).elapsed();
                if since > TAIL || (!talking && since > Duration::from_millis(300)) {
                    return Ok(tidy(&words));
                }
            }
        }
    }
}

/// Sentences the engine should expect. It hears these much better than free speech.
/// `*` stands for any words. The last line is free speech, which counts for less.
const COMMANDS: [&str; 39] = [
    "stop", "stop everything", "cancel", "freeze the wallet", "unfreeze the wallet",
    "open chrome", "open notepad", "open calculator", "open file explorer", "open settings", "open *",
    "open chrome and go to *", "open chrome and search for *", "search for *",
    "how much battery do I have", "how much storage do I have", "how much battery and storage do I have", "check my battery",
    "order a pizza", "order a pizza for me", "pay for this test item",
    "delete this file", "read this file", "summarise this file", "what is in this folder", "list the files in this folder",
    "send this message", "publish this", "send a message to *",
    "research *", "research * and make a summary file",
    "run claude and make *", "run claude and make * in this folder", "run codex and make *",
    "remember that *", "what do you remember", "what can you do", "help", "*",
];

/// SAFETY: needs a live grammar.
unsafe fn add_commands(g: &ISpRecoGrammar) -> Win<()> {
    let end = SPSTATEHANDLE::default();
    let any = SPSTATEHANDLE(-3isize as *mut c_void); // SPRULETRANS_DICTATION in sapi.h
    // One rule for all, because the engine only weighs choices inside the same rule.
    let mut start = SPSTATEHANDLE::default();
    unsafe { g.GetRule(None, 1, (SPRAF_TopLevel.0 | SPRAF_Active.0) as u32, true, &mut start)? };
    for line in COMMANDS {
        unsafe {
            let mut at = start;
            let parts: Vec<&str> = line.split_inclusive('*').flat_map(|p| [p.trim_end_matches('*').trim(), if p.ends_with('*') { "*" } else { "" }]).filter(|p| !p.is_empty()).collect();
            for (i, part) in parts.iter().enumerate() {
                let mut next = end;
                if i + 1 < parts.len() {
                    g.CreateNewState(at, &mut next)?;
                }
                if line == "*" {
                    let mut more = end;
                    g.CreateNewState(start, &mut more)?;
                    g.AddRuleTransition(start, more, any, 0.02, null())?;
                    g.AddRuleTransition(more, more, any, 1.0, null())?;
                    g.AddRuleTransition(more, end, any, 1.0, null())?;
                } else if *part == "*" {
                    g.AddRuleTransition(at, at, any, 1.0, null())?; // one more word
                    g.AddRuleTransition(at, next, any, 1.0, null())?;
                } else {
                    g.AddWordTransition(at, next, &HSTRING::from(*part), &HSTRING::from(" "), SPWT_LEXICAL, 1.0, null())?;
                }
                at = next;
            }
        }
    }
    unsafe {
        g.Commit(0)?;
        g.SetRuleState(None, null_mut(), SPRS_ACTIVE)
    }
}

fn tidy(words: &[String]) -> String {
    words.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Says the text aloud. Returns when done, or soon after `stop` is set.
pub fn speak(text: &str, stop: &AtomicBool) -> Result<(), String> {
    start_com();
    // SAFETY: `voice` and the text live through the calls.
    let go = || unsafe {
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.Speak(&HSTRING::from(text), (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, None)?;
        while voice.WaitUntilDone(50).is_ok() && voice.SpeakCompleteEvent().0 as usize != 0 {
            let mut s = SPVOICESTATUS::default();
            voice.GetStatus(&mut s, null_mut())?;
            if s.dwRunningState == SPRS_DONE.0 as u32 {
                break;
            }
            if stop.load(Ordering::SeqCst) {
                voice.Speak(None, (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32, None)?;
                break;
            }
        }
        Ok(())
    };
    go().map_err(|e: windows::core::Error| format!("I can't speak: {}", e.message()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the Windows speech engine, which build servers do not have"]
    fn hears_what_the_computer_says() {
        let t = tempfile::tempdir().unwrap();
        for (say, want) in [
            ("stop", "stop"),
            ("open notepad", "open notepad"),
            ("order a pizza for me", "order a pizza for me"),
            ("how much battery do I have", "how much battery do i have"),
            ("research solar energy and make a summary file", "and make a summary file"),
            ("run claude and make a small game in this folder", "run claude and make"),
            ("the weather is nice today", "nice"),
        ] {
            let wav = t.path().join("say.wav");
            let script = format!(
                "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile('{}'); $s.Speak('{say}'); $s.Dispose()",
                wav.display()
            );
            assert!(std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap().success());
            let heard = listen_to_file(&wav).unwrap().to_lowercase();
            println!("said \"{say}\", heard \"{heard}\"");
            assert!(heard.contains(want), "said \"{say}\", heard \"{heard}\"");
        }
    }

    #[test]
    #[ignore = "opens the microphone and the speaker"]
    fn microphone_and_speaker_open() {
        let release = AtomicBool::new(false);
        let heard = listen(&release, || release.store(true, Ordering::SeqCst));
        println!("microphone: {heard:?}");
        assert!(heard.is_ok());
        speak("Hi", &AtomicBool::new(false)).unwrap();
    }
}
