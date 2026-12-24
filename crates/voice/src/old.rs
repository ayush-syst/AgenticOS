//! The speech engine that is part of Windows. Only for when the real ears are missing or broken.
use crate::mic;
use crate::os::start_com;
use crate::words::tidy;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, HSTRING, Interface, PWSTR, Result as Win};

/// SPDFID_WaveFormatEx in sapi.h
const PLAIN_SOUND: GUID = GUID::from_u128(0xC31ADBAE_527F_4FF5_A230_F62BB61FF70C);

/// Reads speech from sound in memory.
pub fn read(sound: &[f32]) -> Result<String, String> {
    start_com();
    // This engine is nearly deaf to quiet speech, so the loudest part becomes loud.
    let peak = sound.iter().fold(0.001_f32, |m, x| m.max(x.abs()));
    let bytes: Vec<u8> = sound.iter().flat_map(|x| ((x / peak * 23_000.0) as i16).to_le_bytes()).collect();
    // SAFETY: plain COM calls on objects this function owns. Windows copies the bytes.
    let go = || unsafe {
        let s: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        s.SetBaseStream(SHCreateMemStream(Some(&bytes)).as_ref(), &PLAIN_SOUND, &mic::format(1, 16))?;
        hear(&s)
    };
    go().map_err(|e: windows::core::Error| e.message())
}

fn hear(input: &impl Interface) -> Win<String> {
    let flag = |e: SPEVENTENUM| 1u64 << e.0;
    // The two extra bits are the check value that SPFEI() adds in the C header.
    let events = flag(SPEI_RECOGNITION) | flag(SPEI_END_SR_STREAM) | (1 << 30) | (1 << 33);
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
        let mut words: Vec<String> = vec![];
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
                } else if kind == SPEI_END_SR_STREAM {
                    return Ok(tidy(&words.join(" ")));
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
