//! The password screen of the appliance. It comes before the board when there is a data disk.
use crate::mascot::{self, Mood};
use crate::panel::{self, BLUE, RED, SKY, card, soft, strong_button};
use egui::*;
use std::time::Duration;

/// A shorter password is too easy to guess.
pub const SHORTEST: usize = 8;

pub struct Lock {
    /// There is no password yet, so the user chooses one.
    new: bool,
    words: [String; 2],
    show: bool,
    /// What was wrong with the last try.
    note: String,
    /// The disk is being opened.
    busy: bool,
    /// The disk can't be opened at all.
    stuck: bool,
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
        Lock { new, words: Default::default(), show: false, note: String::new(), busy: false, stuck: false }
    }

    /// The password was wrong.
    pub fn wrong(&mut self, ctx: &Context) {
        self.again(ctx, "That is not the password. Please try again.");
        self.words = Default::default();
    }

    /// No password helps here.
    pub fn trouble(&mut self, why: &str) {
        self.note = format!("I can't open the disk. I did not change anything that was on it. {why}");
        (self.busy, self.stuck) = (false, true);
    }

    fn again(&mut self, ctx: &Context, note: &str) {
        (self.note, self.busy) = (note.into(), false);
        focus(ctx, 0);
    }

    /// Draws the screen. Gives the password when the user is done with it.
    pub fn frame(&mut self, ui: &mut Ui) -> Option<String> {
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, SKY);
        let (left, right) = all.split_left_right_at_fraction(0.5);
        let mood = if self.stuck || !self.note.is_empty() { Mood::Sad } else if self.busy { Mood::Working } else { Mood::Idle };
        mascot::draw(ui.painter(), left.center(), left.width().min(left.height()) * 0.2, mood, ui.input(|i| i.time), Vec2::ZERO);
        let mut done = false;
        let place = Rect::from_center_size(right.center(), vec2((right.width() - 48.0).min(440.0), 360.0));
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            card(ui, Color32::WHITE, SKY, |ui| {
                let title = match (self.stuck, self.new) {
                    (true, _) => "Something is wrong with the disk",
                    (_, true) => "Choose a password",
                    _ => "Hello! Please type your password",
                };
                ui.label(RichText::new(title).heading());
                if self.new && !self.stuck {
                    ui.label("It locks your notes, wallet and files. I ask for it each time I start. Three or four words are easy to remember and hard to guess.");
                    ui.label(RichText::new("If you forget it, nobody can open your data again. I can't either.").color(RED));
                }
                if !self.stuck {
                    done = self.boxes(ui);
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
        let count = if self.new { 2 } else { 1 };
        // Enter counts for the box that has the keyboard now.
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let at = ui.memory(|m| m.focused()).filter(|_| enter);
        for n in 0..count {
            let hint = if n == 0 { "Password" } else { "The same password again" };
            let edit = TextEdit::singleline(&mut self.words[n]).id(id(n)).password(!self.show).hint_text(hint).background_color(SKY).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0));
            ui.add_enabled(!self.busy, edit);
        }
        let done = at == Some(id(count - 1));
        if self.new && at == Some(id(0)) {
            focus(ui.ctx(), 1);
        } else if ui.memory(|m| m.focused().is_none()) {
            focus(ui.ctx(), 0); // there is nothing else to type into, so the keys always land in a box
        }
        ui.checkbox(&mut self.show, "Show what I type");
        if self.busy {
            ui.label(soft("One moment ..."));
            return false;
        }
        strong_button(ui, if self.new { "Use this password" } else { "Open" }, BLUE, true) || done
    }

    fn check(&mut self, ctx: &Context) -> Option<String> {
        if self.busy || self.stuck || self.words[0].is_empty() {
            return None;
        }
        if self.new && self.words[0].chars().count() < SHORTEST {
            self.again(ctx, &format!("Please use at least {SHORTEST} letters."));
            return None;
        }
        if self.new && self.words[0] != self.words[1] {
            self.words = Default::default();
            self.again(ctx, "The two passwords are not the same. Please type both again.");
            return None;
        }
        self.note.clear();
        self.busy = true;
        self.words[1].clear();
        Some(std::mem::take(&mut self.words[0]))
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
        assert_eq!(typed(&ctx, &mut l, "abc\n").as_deref(), Some("abc"));
        assert_eq!(typed(&ctx, &mut l, "more\n"), None, "one at a time");
        l.wrong(&ctx);
        assert_eq!(typed(&ctx, &mut l, "abcd\n").as_deref(), Some("abcd"));
        l.trouble("Bad disk.");
        assert_eq!(typed(&ctx, &mut l, "abcd\n"), None);
        assert!(l.note.contains("Bad disk."));
    }
}
