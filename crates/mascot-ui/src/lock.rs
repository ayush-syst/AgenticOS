//! The password screen of the appliance. It comes before the board when there is a data disk.
use crate::mascot::{self, Mood};
use crate::panel::{self, BLUE, RED, SKY, card, soft, strong_button};
use egui::*;
use std::time::Duration;
use tool_runtime::system::Battery;

/// A shorter password is too easy to guess.
pub const SHORTEST: usize = 8;

#[derive(PartialEq)]
enum Step {
    /// Type the password.
    Open,
    /// Choose a new one, twice.
    Choose,
    /// Write down the recovery code.
    Code(String),
    /// The disk can't be opened at all.
    Stuck,
    /// Only on a recovery disk: ask if the system should be put back.
    Repair,
    Repaired,
}

pub struct Lock {
    step: Step,
    /// Choose a new password after this one.
    change: bool,
    words: [String; 2],
    show: bool,
    /// What was wrong with the last try.
    note: String,
    /// The disk is being opened.
    busy: bool,
    pub battery: Option<Battery>,
}

/// Gives the keyboard to a box at once. One picture later would be too late: what a fast typer
/// writes in between would be lost.
fn focus(ctx: &Context, n: usize) {
    ctx.memory_mut(|m| m.request_focus(id(n)));
}

fn id(n: usize) -> Id {
    Id::unique("password").with(n)
}

impl Lock {
    pub fn new(ctx: &Context, new: bool) -> Lock {
        panel::style(ctx);
        let step = if new { Step::Choose } else { Step::Open };
        Lock { step, change: false, words: Default::default(), show: false, note: String::new(), busy: false, battery: None }
    }

    /// The page of a recovery disk.
    pub fn repair(ctx: &Context) -> Lock {
        Lock { step: Step::Repair, ..Lock::new(ctx, false) }
    }

    /// The system is back on its disk.
    pub fn repaired(&mut self) {
        (self.step, self.busy) = (Step::Repaired, false);
    }

    /// The password was wrong.
    pub fn wrong(&mut self, ctx: &Context) {
        self.again(ctx, "That is not the password, and not the recovery code. Please try again.");
        self.words = Default::default();
    }

    /// The password or the code was right. Now the user needs a new one.
    pub fn choose(&mut self, ctx: &Context) {
        self.step = Step::Choose;
        self.again(ctx, "");
    }

    /// From now on this opens the disk when the password is forgotten.
    pub fn code(&mut self, code: &str) {
        (self.step, self.busy) = (Step::Code(code.into()), false);
    }

    /// The computer slept. The key that woke it is not a part of the password.
    pub fn awake(&mut self, ctx: &Context) {
        self.words = Default::default();
        focus(ctx, 0);
    }

    /// No password helps here.
    pub fn trouble(&mut self, why: &str) {
        self.note = match self.step {
            Step::Repair => why.into(),
            _ => format!("I can't open the disk. I did not change anything that was on it. {why}"),
        };
        (self.busy, self.step) = (false, Step::Stuck);
    }

    fn again(&mut self, ctx: &Context, note: &str) {
        (self.note, self.busy) = (note.into(), false);
        focus(ctx, 0);
    }

    /// Draws the screen. Gives what the first process must know, when the user is done.
    pub fn frame(&mut self, ui: &mut Ui) -> Option<String> {
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, SKY);
        let (left, right) = all.split_left_right_at_fraction(0.5);
        let mood = if self.step == Step::Stuck || !self.note.is_empty() { Mood::Sad } else if self.busy { Mood::Working } else { Mood::Idle };
        mascot::draw(ui.painter(), left.center(), left.width().min(left.height()) * 0.2, mood, ui.input(|i| i.time), Vec2::ZERO);
        ui.scope_builder(UiBuilder::new().max_rect(left.shrink(24.0)).layout(Layout::bottom_up(Align::Center)), |ui| panel::battery(ui, self.battery));
        let mut done = false;
        let place = Rect::from_center_size(right.center(), vec2((right.width() - 48.0).min(440.0), 400.0));
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            card(ui, Color32::WHITE, SKY, |ui| {
                let title = match self.step {
                    Step::Stuck => "Something is wrong with the disk",
                    Step::Choose => "Choose a new password",
                    Step::Code(_) => "Write down this recovery code",
                    Step::Open => "Hello! Please type your password",
                    Step::Repair => "This is the recovery disk",
                    Step::Repaired => "It is done",
                };
                ui.label(RichText::new(title).heading());
                match &self.step {
                    Step::Choose => {
                        ui.label("It locks your notes, wallet and files. I ask for it each time I start. Three or four words are easy to remember and hard to guess.");
                        ui.label("On the next page you get a recovery code for paper. It helps when you forget the password.");
                        done = self.boxes(ui);
                    }
                    Step::Open => done = self.boxes(ui),
                    Step::Code(code) => {
                        ui.label("If you forget your password, type this code in its place. Write it on paper, and keep the paper away from this computer.");
                        ui.add_space(6.0);
                        ui.label(RichText::new(code).monospace().size(19.0));
                        ui.add_space(6.0);
                        ui.label(RichText::new("I show it only now. If you lose the password and this code, nobody can open your data again. I can't either.").color(RED));
                        // Only a click. An Enter from before must not skip this page.
                        done = strong_button(ui, "I wrote it down", BLUE, !self.busy);
                        if self.busy {
                            ui.label(soft("One moment ..."));
                        }
                    }
                    Step::Stuck => {}
                    Step::Repair => {
                        ui.label("It helps when your computer does not start any more. I put the system back that was new when this recovery disk was made.");
                        ui.label("I only change the system disk. Your notes, wallet and files are on another disk, and I don't open it.");
                        done = strong_button(ui, "Repair the system", BLUE, !self.busy);
                        if self.busy {
                            ui.label(soft("One moment ... Please don't turn me off."));
                        }
                    }
                    Step::Repaired => {
                        ui.label("Please turn me off, take the recovery disk out, and start again. Your password is the same as before.");
                    }
                }
                if !self.note.is_empty() {
                    ui.label(RichText::new(&self.note).color(RED));
                }
            });
            ui.add_space(8.0);
            if ui.button("Turn off").clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        });
        ui.ctx().request_repaint_after(if mood.moves() { Duration::from_millis(66) } else { Duration::from_millis(crate::blink_in(ui.ctx())) });
        if done { self.check(ui.ctx()) } else { None }
    }

    /// True when the user wants to go on.
    fn boxes(&mut self, ui: &mut Ui) -> bool {
        let new = self.step == Step::Choose;
        let count = if new { 2 } else { 1 };
        // Enter counts for the box that has the keyboard now.
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let at = ui.memory(|m| m.focused()).filter(|_| enter);
        for n in 0..count {
            let hint = if n == 0 { "Password" } else { "The same password again" };
            let edit = TextEdit::singleline(&mut self.words[n]).id(id(n)).password(!self.show).hint_text(hint).background_color(SKY).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0));
            ui.add_enabled(!self.busy, edit);
        }
        let done = at == Some(id(count - 1));
        if new && at == Some(id(0)) {
            focus(ui.ctx(), 1);
        } else if ui.memory(|m| m.focused().is_none()) {
            focus(ui.ctx(), 0); // there is nothing else to type into, so the keys always land in a box
        }
        ui.checkbox(&mut self.show, "Show what I type");
        if !new {
            ui.checkbox(&mut self.change, "Then I want to choose a new password");
            ui.label(soft("Did you forget it? Type your recovery code in its place."));
        }
        if self.busy {
            ui.label(soft("One moment ..."));
            return false;
        }
        strong_button(ui, if new { "Use this password" } else { "Open" }, BLUE, true) || done
    }

    fn check(&mut self, ctx: &Context) -> Option<String> {
        let new = match self.step {
            _ if self.busy || [Step::Stuck, Step::Repaired].contains(&self.step) => return None,
            Step::Repair => {
                self.busy = true;
                return Some("repair".into());
            }
            Step::Code(_) => {
                self.busy = true;
                return Some(String::new());
            }
            _ if self.words[0].is_empty() => return None,
            _ => self.step == Step::Choose,
        };
        if new && self.words[0].chars().count() < SHORTEST {
            self.again(ctx, &format!("Please use at least {SHORTEST} letters."));
            return None;
        }
        if new && self.words[0] != self.words[1] {
            self.words = Default::default();
            self.again(ctx, "The two passwords are not the same. Please type both again.");
            return None;
        }
        self.note.clear();
        self.busy = true;
        self.words[1].clear();
        let word = std::mem::take(&mut self.words[0]);
        Some(if new { word } else { format!("{} {word}", if self.change { "change" } else { "open" }) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types like a person and gives the password that comes out.
    fn typed(ctx: &Context, lock: &mut Lock, text: &str) -> Option<String> {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let mut frame = |events| {
            let mut got = None;
            let mut out = ctx.run_ui(RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| got = lock.frame(ui));
            out.textures_delta.clear();
            got
        };
        frame(vec![]);
        for c in text.chars() {
            let key = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            let got = frame(if c == '\n' { vec![key(true), key(false)] } else { vec![Event::Text(c.into())] });
            if got.is_some() {
                return got;
            }
            frame(vec![]);
        }
        None
    }

    #[test]
    fn a_new_password_is_typed_twice_and_is_not_too_short() {
        let ctx = Context::default();
        let mut l = Lock::new(&ctx, true);
        assert_eq!(typed(&ctx, &mut l, "short\nshort\n"), None);
        assert!(l.note.contains("at least 8"), "{}", l.note);
        l.words = Default::default();
        assert_eq!(typed(&ctx, &mut l, "three red buses\nthree red bus\n"), None);
        assert!(l.note.contains("not the same") && l.words == ["", ""]);
        assert_eq!(typed(&ctx, &mut l, "three red buses\nthree red buses\n").as_deref(), Some("three red buses"));
        assert!(l.busy && l.words == ["", ""] && l.note.is_empty());
    }

    #[test]
    fn a_wrong_password_can_be_typed_again_but_a_broken_disk_ends_it() {
        let ctx = Context::default();
        let mut l = Lock::new(&ctx, false);
        assert_eq!(typed(&ctx, &mut l, "\n"), None);
        assert_eq!(typed(&ctx, &mut l, "abc\n").as_deref(), Some("open abc"));
        assert_eq!(typed(&ctx, &mut l, "more\n"), None, "one at a time");
        l.wrong(&ctx);
        assert_eq!(typed(&ctx, &mut l, "abcd\n").as_deref(), Some("open abcd"));
        l.trouble("Bad disk.");
        assert_eq!(typed(&ctx, &mut l, "abcd\n"), None);
        assert!(l.note.contains("Bad disk."));
    }

    #[test]
    fn a_new_password_comes_with_a_code_that_nobody_skips_by_accident() {
        let ctx = Context::default();
        let mut l = Lock::new(&ctx, false);
        l.change = true;
        assert_eq!(typed(&ctx, &mut l, "three red buses\n").as_deref(), Some("change three red buses"));
        l.choose(&ctx);
        assert_eq!(typed(&ctx, &mut l, "five green cars\nfive green cars\n").as_deref(), Some("five green cars"));
        l.code("7K2MQ-00000-00000-00000-00000");
        assert_eq!(typed(&ctx, &mut l, "\n\nmore\n"), None);
    }

    #[test]
    fn a_slow_click_counts_too() {
        let ctx = Context::default();
        let mut l = Lock::repair(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let mut frame = |time, events| {
            let mut got = None;
            let raw = RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| got = l.frame(ui));
            out.textures_delta.clear();
            let text = |s: &Shape| if let Shape::Text(t) = s { (t.galley.text() == "Repair the system").then(|| t.visual_bounding_rect().center()) } else { None };
            (got, out.shapes.iter().find_map(|s| text(&s.shape)))
        };
        frame(0.0, vec![]);
        let pos = frame(0.1, vec![]).1.expect("the button");
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(0.2, vec![Event::PointerMoved(pos)]);
        assert_eq!(frame(0.3, vec![button(true)]).0, None);
        // A slow hand, or a slow computer.
        assert_eq!(frame(5.0, vec![button(false)]).0.as_deref(), Some("repair"));
    }
}
