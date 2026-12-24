//! The mascot and its panel. The Windows app shows them in a small floating window (`main.rs`),
//! the appliance on the whole screen (`os-shell`).
mod link;
pub mod lock;
mod mascot;
mod panel;

use agent_core::protocol::{Request, Snapshot, Status};
use egui::*;
use link::Link;
use mascot::Mood;
use panel::Tab;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use tool_runtime::system::Battery;

pub const SMALL: Vec2 = vec2(116.0, 132.0);
const LARGE: Vec2 = vec2(430.0, 660.0);

/// From here on the battery is low.
pub const LOW: u8 = 10;

/// Starts a program without a black console window.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct App {
    link: Link,
    /// The appliance: the mascot has the whole screen and is always open.
    full: bool,
    /// The appliance has no data disk, so everything is gone when it turns off.
    forgets: bool,
    /// The appliance shows it all the time. Windows has its own place for it.
    pub battery: Option<Battery>,
    /// The user clicked "Sleep".
    pub sleep: bool,
    /// A newer system is there: the time when it was made, in seconds since 1970.
    pub update: Option<u32>,
    /// A newer system is there, but this disk has no room for it.
    pub too_large: bool,
    /// The user wants it.
    pub install: bool,
    /// The end has begun, and nothing stops it.
    pub ends: bool,
    open: bool,
    placed: bool,
    tab: Tab,
    /// What is written in the Ask box.
    pub input: String,
    focus_input: bool,
    folder: Option<PathBuf>,
    file: Option<PathBuf>,
    /// Text being written as an answer, by question.
    writing: HashMap<u64, String>,
    /// When each question first showed.
    seen: HashMap<u64, Instant>,
    voice: Voice,
    limits: Option<policy_engine::Limits>,
    model: worker_adapters::ModelConfig,
    sure: Option<Instant>,
    /// For tests: the last request.
    #[cfg(test)]
    sent: Option<Request>,
}

/// Push to talk. The words wait in the Ask box until the user sends them. Answers to spoken
/// requests are spoken too.
struct Voice {
    held: Option<Arc<AtomicBool>>,
    live: Arc<Mutex<voice::Live>>,
    heard: Option<mpsc::Receiver<Result<voice::Heard, String>>>,
    /// The words that speech put in the Ask box. The user may have changed them since.
    said: String,
    /// The next new task came from speech.
    speak_next: bool,
    speak: Vec<u64>,
    quiet: Arc<AtomicBool>,
}

impl App {
    pub fn new(ctx: &Context, full: bool) -> App {
        panel::style(ctx);
        App { full, open: full, focus_input: full, ..App::with(Link::start(ctx.clone())) }
    }

    /// The task board as the user sees it.
    pub fn snapshot(&self) -> Option<Snapshot> {
        self.link.get().snap.clone()
    }

    fn with(link: Link) -> App {
        App {
            link,
            full: false,
            forgets: false,
            battery: None,
            sleep: false,
            update: None,
            too_large: false,
            install: false,
            ends: false,
            open: false,
            placed: false,
            tab: Tab::Tasks,
            input: String::new(),
            focus_input: false,
            folder: None,
            file: None,
            writing: HashMap::new(),
            seen: HashMap::new(),
            voice: Voice {
                held: None,
                live: Arc::default(),
                heard: None,
                said: String::new(),
                speak_next: false,
                speak: vec![],
                quiet: Arc::default(),
            },
            limits: None,
            model: worker_adapters::ModelConfig { name: String::new(), url: String::new(), model: String::new(), key: None },
            sure: None,
            #[cfg(test)]
            sent: None,
        }
    }

    /// Grows or shrinks towards the bottom right corner, so the mascot stays in place.
    fn set_open(&mut self, ctx: &Context, open: bool) {
        if self.open == open || self.full {
            return;
        }
        self.open = open;
        self.focus_input = open;
        let (old, new) = if open { (SMALL, LARGE) } else { (LARGE, SMALL) };
        if let Some(at) = ctx.input(|i| i.viewport().outer_rect) {
            let at = at.min + old - new;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(at.x.max(0.0), at.y.max(0.0))));
        }
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(new));
    }

    /// The answer to a `spoken` request is spoken too.
    fn submit(&mut self, text: String, spoken: bool) {
        self.voice.speak_next = spoken;
        self.voice.quiet.store(true, Ordering::SeqCst);
        let ask = Request::Ask { text, folder: self.folder.clone(), file: self.file.clone(), spoken };
        #[cfg(test)]
        {
            self.sent = Some(ask);
        }
        #[cfg(not(test))]
        self.link.send(ask);
        self.file = None;
        self.tab = Tab::Tasks;
    }

    /// Sends what is in the Ask box.
    pub fn send_box(&mut self) {
        let spoken = !std::mem::take(&mut self.voice.said).is_empty();
        let mut shared = self.link.get();
        shared.toast = None; // "Is this right?" is answered
        if spoken {
            shared.last_task = None;
        }
        drop(shared);
        let text = std::mem::take(&mut self.input);
        self.submit(text.trim().into(), spoken);
        self.focus_input = true;
    }

    pub fn start_listening(&mut self, ctx: &Context) {
        if self.voice.held.is_some() || self.voice.heard.is_some() {
            return;
        }
        self.voice.quiet.store(true, Ordering::SeqCst);
        let release = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.voice.live = Arc::default();
        let (stop, live, ctx) = (release.clone(), self.voice.live.clone(), ctx.clone());
        std::thread::spawn(move || {
            let heard = voice::listen(&stop, &live, || ctx.request_repaint());
            let _ = tx.send(heard);
            ctx.request_repaint();
        });
        self.voice.held = Some(release);
        self.voice.heard = Some(rx);
    }

    pub fn stop_listening(&mut self) {
        if let Some(r) = self.voice.held.take() {
            r.store(true, Ordering::SeqCst);
        }
    }

    /// What the microphone gave so far.
    pub fn live(&self) -> MutexGuard<'_, voice::Live> {
        self.voice.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hear(&mut self) {
        let Some(result) = self.voice.heard.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.voice.heard = None;
        self.stop_listening(); // it can end by itself while the button is still held
        match result {
            Err(e) => self.link.say(e),
            Ok(heard) => {
                if !heard.words.is_empty() {
                    let old = self.input.trim();
                    // Nothing runs from speech alone. A new try takes the place of the last one.
                    self.input = if old.is_empty() || old == self.voice.said { heard.words.clone() } else { format!("{old} {}", heard.words) };
                    self.voice.said = heard.words;
                    self.focus_input = true;
                }
                let check = "Is this right? Fix it if needed, then press Send.";
                self.link.say(heard.advice.unwrap_or(check.into()));
            }
        }
    }

    /// Speaks results and questions of tasks that came from speech.
    fn answer_aloud(&mut self, s: &Snapshot) {
        if self.voice.speak_next
            && let Some(id) = self.link.get().last_task.take()
        {
            self.voice.speak_next = false;
            self.voice.speak.push(id);
        }
        let quiet = &mut self.voice.quiet;
        self.voice.speak.retain(|id| {
            let Some(t) = s.tasks.iter().find(|t| t.id == *id && t.status.is_over()) else { return true };
            let text: String = t.result.clone().unwrap_or_default().chars().take(300).collect();
            *quiet = Arc::new(AtomicBool::new(false));
            let stop = quiet.clone();
            #[cfg(test)]
            let _ = (text, stop); // a test is silent
            #[cfg(not(test))]
            std::thread::spawn(move || voice::speak(&text, &stop));
            false
        });
    }

    fn mood(&self, s: Option<&Snapshot>) -> Mood {
        let Some(s) = s else { return Mood::Offline };
        if self.voice.held.is_some() {
            return Mood::Listening;
        }
        if s.tasks.iter().any(|t| t.question.is_some()) {
            return Mood::Asking;
        }
        if s.tasks.iter().any(|t| !t.status.is_over()) {
            return Mood::Working;
        }
        let fresh = |t: &&agent_core::protocol::TaskView| {
            chrono::Local::now() - t.started < chrono::Duration::seconds(t.seconds as i64 + 12)
        };
        match s.tasks.first().filter(fresh).map(|t| t.status) {
            Some(Status::Done) => Mood::Happy,
            Some(Status::Failed) => Mood::Sad,
            _ => Mood::Idle,
        }
    }

    /// Something is going on that a sleep would stop.
    pub fn works(&self) -> bool {
        self.link.get().snap.as_ref().is_some_and(|s| s.tasks.iter().any(|t| t.status == Status::Running))
    }

    pub fn quit(&mut self, ctx: &Context) {
        self.ends = true;
        let (link, ctx) = (self.link.clone(), ctx.clone());
        link.send(Request::Shutdown);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            ctx.send_viewport_cmd(ViewportCommand::Close);
            ctx.request_repaint();
        });
    }

    fn small(&mut self, ui: &mut Ui, mood: Mood) {
        let area = ui.max_rect();
        let r = ui.interact(area, Id::unique("mascot"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Open the mascot"));
        self.paint(ui, area.center() + vec2(0.0, 18.0), 36.0, mood);
        if r.has_focus() {
            ui.painter().rect_stroke(area.shrink(4.0), 12.0, Stroke::new(2.0, mood.lamp()), StrokeKind::Inside);
        }
        if r.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if r.clicked() {
            self.set_open(ui.ctx(), true);
        }
        r.context_menu(|ui| {
            if ui.button("Open").clicked() {
                self.set_open(ui.ctx(), true);
            }
            if ui.button("Quit").clicked() {
                self.quit(ui.ctx());
            }
        });
    }

    pub fn paint(&self, ui: &Ui, at: Pos2, r: f32, mood: Mood) {
        let look = ui.input(|i| i.pointer.hover_pos()).map_or(Vec2::ZERO, |p| (p - at) / 20.0);
        mascot::draw(ui.painter(), at, r, mood, ui.input(|i| i.time), look);
    }
}

impl App {
    /// Draws one picture and handles what the user did since the last one.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.placed
            && let Some(screen) = ctx.input(|i| i.viewport().monitor_size)
        {
            self.placed = true;
            let at = screen - SMALL - vec2(24.0, 64.0);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at.to_pos2()));
        }
        for f in ctx.input(|i| i.raw.dropped_files.clone()).iter().map(|f| f.path().to_path_buf()).filter(|p| p.is_absolute()) {
            if f.is_dir() { self.folder = Some(f) } else { self.file = Some(f) }
            self.set_open(&ctx, true);
        }
        let (snap, online) = {
            let s = self.link.get();
            (s.snap.clone(), s.online)
        };
        self.hear();
        if let Some(s) = &snap {
            self.answer_aloud(s);
            // Come forward when an answer is needed, once per question.
            let open: Vec<u64> = s.tasks.iter().filter_map(|t| t.question.as_ref()).map(|q| q.id).collect();
            let new = open.iter().filter(|id| !self.seen.contains_key(id)).count() > 0;
            self.seen.retain(|id, _| open.contains(id));
            self.writing.retain(|id, _| open.contains(id));
            for id in open {
                self.seen.entry(id).or_insert_with(Instant::now);
            }
            if new {
                self.tab = Tab::Tasks;
                self.set_open(&ctx, true);
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
            }
        }
        let mood = self.mood(snap.as_ref().filter(|_| online));
        if self.full {
            self.whole_screen(ui, snap.as_ref(), mood);
        } else if self.open {
            self.large(ui, snap.as_ref(), mood);
        } else {
            self.small(ui, mood);
        }
        // Draw only when something moves. Blinking needs a frame now and then.
        ctx.request_repaint_after(if mood.moves() { Duration::from_millis(66) } else { Duration::from_millis(blink_in(&ctx)) });
    }
}

/// Milliseconds to the next start or end of a blink (see `mascot::draw`).
fn blink_in(ctx: &Context) -> u64 {
    let at = ctx.input(|i| i.time) % 4.3;
    let next = if at < 0.13 { 0.14 - at } else { 4.301 - at };
    (next * 1000.0) as u64 + 5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App::with(Link::alone(Context::default()))
    }

    fn talk(app: &mut App, words: &str, advice: Option<&str>) {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(voice::Heard { words: words.into(), advice: advice.map(Into::into) })).unwrap();
        app.voice.heard = Some(rx);
        app.hear();
    }

    #[test]
    fn spoken_words_wait_in_the_box_also_when_they_are_a_clear_command() {
        for words in ["Stop everything now.", "Open Chrome", "Delete the file called old notes.", "Pay 250 rupees to Test Shop for a pen."] {
            let mut app = app();
            talk(&mut app, words, None);
            assert_eq!(app.input, words);
            assert!(app.sent.is_none(), "it ran by itself");
        }
    }

    #[test]
    fn the_built_in_letters_have_every_sign_of_the_board() {
        // On Windows its own letters help. The appliance has only these.
        let ctx = Context::default();
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            for c in "₹·•■▶✔✖".chars() {
                assert!(ui.ctx().fonts_mut(|f| f.has_glyph(&FontId::proportional(14.0), c)), "{c}");
            }
        });
        out.textures_delta.clear(); // egui complains otherwise
    }

    #[test]
    fn the_user_can_talk_again_or_add_words_or_fix_them() {
        let mut app = app();
        talk(&mut app, "Open plug hat.", None);
        talk(&mut app, "Open Claude.", None);
        assert_eq!(app.input, "Open Claude.", "a new try takes the place of the old words");
        app.input = "Open Chrome and".into(); // fixed by hand
        talk(&mut app, "search for tea.", None);
        assert_eq!(app.input, "Open Chrome and search for tea.", "typed words stay");
        talk(&mut app, "", Some("too quiet"));
        assert_eq!(app.input, "Open Chrome and search for tea.");
        assert_eq!(app.link.get().toast.as_ref().unwrap().0, "too quiet");
    }

    #[test]
    fn the_manager_learns_that_the_words_were_spoken() {
        let spoken = |app: &App| matches!(app.sent, Some(Request::Ask { spoken: true, .. }));
        let mut app = app();
        talk(&mut app, "Pay 20 rupees to Test Shop for a ben.", None);
        app.input = "Pay 20 rupees to Test Shop for a pen.".into();
        app.send_box();
        assert!(spoken(&app) && app.input.is_empty() && app.link.get().toast.is_none());
        app.input = "Open Chrome".into();
        app.send_box();
        assert!(!spoken(&app), "typed");
    }

    #[test]
    fn the_service_alone_can_not_make_the_window_speak() {
        let task = |id: u64| agent_core::protocol::TaskView {
            id,
            request: "x".into(),
            status: Status::Done,
            steps: vec![],
            question: None,
            result: Some("Hello.".into()),
            links: vec![],
            files: vec![],
            spent: 0,
            ai_usd: 0.0,
            started: chrono::Local::now(),
            seconds: 0,
        };
        let mut app = app();
        // A new "quiet" belongs to each answer that is spoken.
        let speaks = |app: &mut App, tasks: &[u64]| {
            let before = app.voice.quiet.clone();
            app.answer_aloud(&Snapshot { tasks: tasks.iter().map(|id| task(*id)).collect(), ..Default::default() });
            app.voice.quiet.store(true, Ordering::SeqCst);
            !Arc::ptr_eq(&before, &app.voice.quiet)
        };
        // Tasks that nobody asked for, and one that somebody typed.
        assert!(!speaks(&mut app, &[1, 2]));
        app.input = "Open Chrome".into();
        app.send_box();
        app.link.get().last_task = Some(3);
        assert!(!speaks(&mut app, &[3, 2, 1]));
        // One that came with Talk, and only this one, and only once.
        talk(&mut app, "What time is it?", None);
        app.send_box();
        assert!(!speaks(&mut app, &[4, 3, 2, 1]), "the answer is not there yet");
        app.link.get().last_task = Some(5);
        assert!(!speaks(&mut app, &[4, 3, 2, 1]), "another answer");
        assert!(speaks(&mut app, &[5, 4, 3, 2, 1]));
        assert!(!speaks(&mut app, &[6, 5, 4, 3, 2, 1]));
    }
}
