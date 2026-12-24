//! The ears: the speech model "Moonshine v2 Small Streaming" on this computer's processor.
//! It is separate from the planning model and only turns sound into words.
use crate::mic::RATE;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW};
use windows::core::{HSTRING, PCSTR, s};

/// Everything the ears need. `scripts/get-ears.ps1` downloads and checks these files.
pub const FILES: [&str; 12] = [
    "moonshine.dll", "onnxruntime.dll", "adapter.ort", "cross_kv.ort", "decoder_kv.ort", "encoder.ort",
    "frontend.model.ort", "frontend.weights.ort", "streaming_config.json", "tokenizer.bin",
    "LICENSE-moonshine.txt", "LICENSE-onnxruntime.txt",
];

/// Names the model would not expect. A long list makes other words worse.
// "Mascot" alone turned "margherita" into nonsense, "Hey Mascot" does not.
const NAMES: &str = "Claude,Codex,Chrome,Gmail,Lumora,LaneWarden,Hey Mascot";

const SMALL_STREAMING: u32 = 4;
const HEADER_VERSION: i32 = 30000;

// These mirror moonshine-c-api.h, version 0.1.6.
#[repr(C)]
struct Opt {
    name: *const c_char,
    value: *const c_char,
}

#[repr(C)]
struct Line {
    text: *const c_char,
    audio: *const f32,
    audio_count: usize,
    start: f32,
    duration: f32,
    id: u64,
    flags: [i8; 5],
    speakers: *const c_void,
    speaker_count: u64,
    latency: u32,
    words: *const c_void,
    word_count: u64,
}

#[repr(C)]
struct Transcript {
    lines: *const Line,
    count: u64,
}

type Load = unsafe extern "C" fn(*const c_char, u32, *const Opt, u64, i32) -> i32;
type OnHandle = unsafe extern "C" fn(i32, u32) -> i32;
type OnStream = unsafe extern "C" fn(i32, i32) -> i32;
type AddSound = unsafe extern "C" fn(i32, i32, *const f32, u64, i32, u32) -> i32;
type Transcribe = unsafe extern "C" fn(i32, i32, u32, *mut *mut Transcript) -> i32;
type Unload = unsafe extern "C" fn(i32);
type ErrorText = unsafe extern "C" fn(i32) -> *const c_char;

pub struct Ears {
    model: i32,
    create: OnHandle,
    start: OnStream,
    stop: OnStream,
    free: OnStream,
    add: AddSound,
    transcribe: Transcribe,
    error: ErrorText,
    unload: Unload,
}

/// Gives the memory back, about 200 MB. Loading again takes half a second, while the user talks.
impl Drop for Ears {
    fn drop(&mut self) {
        // SAFETY: `model` is from the library and nobody uses it after this.
        unsafe { (self.unload)(self.model) };
    }
}

/// Next to the program, or where MASCOT_EARS says.
pub fn folder() -> PathBuf {
    std::env::var_os("MASCOT_EARS").map(PathBuf::from).unwrap_or_else(|| {
        std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("ears"))).unwrap_or_default()
    })
}

impl Ears {
    pub fn load(folder: &Path) -> Result<Ears, String> {
        if let Some(missing) = FILES.iter().find(|f| !folder.join(f).is_file()) {
            return Err(format!("{missing} is missing."));
        }
        let c = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let (path, k1, v1, k2, v2) = (c(&simple(folder)?)?, c("keyterms")?, c(NAMES)?, c("keyterm_boost")?, c("3")?);
        let options = [Opt { name: k1.as_ptr(), value: v1.as_ptr() }, Opt { name: k2.as_ptr(), value: v2.as_ptr() }];
        // SAFETY: the types above match the library's own header, and the library stays loaded
        // for ever. The strings live through the call.
        unsafe {
            // Only from the ears' own folder, because Windows has another onnxruntime.dll.
            let how = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
            let open = |name| LoadLibraryExW(&HSTRING::from(folder.join(name).as_path()), None, how).map_err(|e| e.message());
            no_reports(open(FILES[1])?)?;
            let dll = open(FILES[0])?;
            let mut ears = Ears {
                model: -1, // no model yet
                create: std::mem::transmute::<*const c_void, OnHandle>(find(dll, s!("moonshine_create_stream"))?),
                start: std::mem::transmute::<*const c_void, OnStream>(find(dll, s!("moonshine_start_stream"))?),
                stop: std::mem::transmute::<*const c_void, OnStream>(find(dll, s!("moonshine_stop_stream"))?),
                free: std::mem::transmute::<*const c_void, OnStream>(find(dll, s!("moonshine_free_stream"))?),
                add: std::mem::transmute::<*const c_void, AddSound>(find(dll, s!("moonshine_transcribe_add_audio_to_stream"))?),
                transcribe: std::mem::transmute::<*const c_void, Transcribe>(find(dll, s!("moonshine_transcribe_stream"))?),
                error: std::mem::transmute::<*const c_void, ErrorText>(find(dll, s!("moonshine_error_to_string"))?),
                unload: std::mem::transmute::<*const c_void, Unload>(find(dll, s!("moonshine_free_transcriber"))?),
            };
            let load = std::mem::transmute::<*const c_void, Load>(find(dll, s!("moonshine_load_transcriber_from_files"))?);
            ears.model = ears.check(load(path.as_ptr(), SMALL_STREAMING, options.as_ptr(), options.len() as u64, HEADER_VERSION))?;
            Ok(ears)
        }
    }

    /// Negative numbers are errors.
    fn check(&self, code: i32) -> Result<i32, String> {
        if code >= 0 {
            return Ok(code);
        }
        // SAFETY: the library returns a text that lives for ever.
        Err(unsafe { CStr::from_ptr((self.error)(code)) }.to_string_lossy().into())
    }

    /// Turns the pieces of sound into words while they come in. `live` gets the words so far.
    /// `all` keeps the sound, for the check of its quality and for the other engine.
    pub fn follow(&self, pieces: &std::sync::mpsc::Receiver<Vec<f32>>, all: &mut Vec<f32>, live: impl Fn(String)) -> Result<String, String> {
        // SAFETY: the handles come from the library and are used only here.
        let stream = self.check(unsafe { (self.create)(self.model, 0) })?;
        let mut go = || {
            self.check(unsafe { (self.start)(self.model, stream) })?;
            let mut fresh = 0;
            let mut boost = crate::sound::Boost::default();
            while let Ok(first) = pieces.recv() {
                for p in std::iter::once(first).chain(pieces.try_iter()) {
                    self.add(stream, &boost.apply(&p))?;
                    fresh += p.len();
                    all.extend(p);
                }
                if fresh > RATE * 2 / 5 {
                    fresh = 0;
                    live(self.words(stream)?);
                }
            }
            self.add(stream, &[0.0; RATE / 2])?; // room for the last word to end
            self.check(unsafe { (self.stop)(self.model, stream) })?;
            self.words(stream)
        };
        let words = go();
        unsafe { (self.free)(self.model, stream) };
        words
    }

    fn add(&self, stream: i32, piece: &[f32]) -> Result<i32, String> {
        // SAFETY: the library copies the sound during the call.
        self.check(unsafe { (self.add)(self.model, stream, piece.as_ptr(), piece.len() as u64, RATE as i32, 0) })
    }

    fn words(&self, stream: i32) -> Result<String, String> {
        let mut t = std::ptr::null_mut::<Transcript>();
        // SAFETY: the transcript belongs to the library and lives until its next call. The words
        // are copied before that.
        unsafe {
            self.check((self.transcribe)(self.model, stream, 0, &mut t))?;
            if t.is_null() || (*t).lines.is_null() {
                return Ok(String::new());
            }
            let lines = std::slice::from_raw_parts((*t).lines, (*t).count as usize);
            let text = |l: &Line| if l.text.is_null() { String::new() } else { CStr::from_ptr(l.text).to_string_lossy().into_owned() };
            Ok(crate::words::tidy(&lines.iter().map(text).collect::<Vec<_>>().join(" ")))
        }
    }
}

/// ONNX Runtime from Microsoft writes usage events for Windows (no sound, no words). Off with them.
///
/// SAFETY: `dll` is onnxruntime.dll, 1.23 or newer.
unsafe fn no_reports(dll: HMODULE) -> Result<(), String> {
    // Places in the table `OrtApi` of onnxruntime_c_api.h. Old places never change.
    const CREATE_ENV: usize = 3;
    const DISABLE_TELEMETRY_EVENTS: usize = 6;
    type Table = *const *const c_void;
    type Base = unsafe extern "system" fn() -> *const unsafe extern "system" fn(u32) -> Table;
    type CreateEnv = unsafe extern "system" fn(i32, *const c_char, *mut *const c_void) -> *const c_void;
    type Disable = unsafe extern "system" fn(*const c_void) -> *const c_void;
    unsafe {
        let base = std::mem::transmute::<*const c_void, Base>(find(dll, s!("OrtGetApiBase"))?)();
        let table = (*base)(23);
        if table.is_null() {
            return Err("The speech library has the wrong version.".into());
        }
        // The library has one such object. It stays for ever, so the switch stays off too.
        let mut env = std::ptr::null();
        let errors_only = 3;
        let made = std::mem::transmute::<*const c_void, CreateEnv>(*table.add(CREATE_ENV))(errors_only, c"mascot".as_ptr(), &mut env);
        // Both give nothing back when all is well.
        if made.is_null() && std::mem::transmute::<*const c_void, Disable>(*table.add(DISABLE_TELEMETRY_EVENTS))(env).is_null() {
            return Ok(());
        }
    }
    Err("I could not switch off the usage reports of the speech library.".into())
}

/// The library reads only simple letters in a path. Windows keeps a short name for the others.
fn simple(folder: &Path) -> Result<String, String> {
    let long = folder.display().to_string();
    if long.is_ascii() {
        return Ok(long);
    }
    let mut short = [0; 1024];
    // SAFETY: Windows writes into `short` only, and says how much.
    let n = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(&HSTRING::from(folder), Some(&mut short)) };
    let short = String::from_utf16_lossy(short.get(..n as usize).unwrap_or(&[]));
    if !short.is_empty() && short.is_ascii() { Ok(short) } else { Err(format!("the folder {long} has letters that my ears can't read")) }
}

/// SAFETY: `dll` is loaded.
unsafe fn find(dll: HMODULE, name: PCSTR) -> Result<*const c_void, String> {
    unsafe { GetProcAddress(dll, name) }.map(|f| f as *const c_void).ok_or("The speech library is damaged.".into())
}
