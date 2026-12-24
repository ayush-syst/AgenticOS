//! Turns the numbers of the kernel's keyboard and mouse messages into what egui understands.
//! US layout for now. The right Alt key with 4 gives the rupee sign, as on Indian keyboards.
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase, Vec2, pos2, vec2};

pub const POWER: u16 = 116;

/// Kinds of message.
const NOTE: u16 = 0;
const KEY: u16 = 1;
const MOVED_BY: u16 = 2;
const MOVED_TO: u16 = 3;

/// The kernel's number, egui's name, and what it writes without and with Shift.
#[rustfmt::skip]
const KEYS: [(u16, Key, &str, &str); 75] = [
    (2, Key::Num1, "1", "!"), (3, Key::Num2, "2", "@"), (4, Key::Num3, "3", "#"), (5, Key::Num4, "4", "$"),
    (6, Key::Num5, "5", "%"), (7, Key::Num6, "6", "^"), (8, Key::Num7, "7", "&"), (9, Key::Num8, "8", "*"),
    (10, Key::Num9, "9", "("), (11, Key::Num0, "0", ")"), (12, Key::Minus, "-", "_"), (13, Key::Equals, "=", "+"),
    (16, Key::Q, "q", "Q"), (17, Key::W, "w", "W"), (18, Key::E, "e", "E"), (19, Key::R, "r", "R"), (20, Key::T, "t", "T"),
    (21, Key::Y, "y", "Y"), (22, Key::U, "u", "U"), (23, Key::I, "i", "I"), (24, Key::O, "o", "O"), (25, Key::P, "p", "P"),
    (30, Key::A, "a", "A"), (31, Key::S, "s", "S"), (32, Key::D, "d", "D"), (33, Key::F, "f", "F"), (34, Key::G, "g", "G"),
    (35, Key::H, "h", "H"), (36, Key::J, "j", "J"), (37, Key::K, "k", "K"), (38, Key::L, "l", "L"),
    (44, Key::Z, "z", "Z"), (45, Key::X, "x", "X"), (46, Key::C, "c", "C"), (47, Key::V, "v", "V"), (48, Key::B, "b", "B"),
    (49, Key::N, "n", "N"), (50, Key::M, "m", "M"),
    (26, Key::OpenBracket, "[", "{"), (27, Key::CloseBracket, "]", "}"), (39, Key::Semicolon, ";", ":"), (40, Key::Quote, "'", "\""),
    (41, Key::Backtick, "`", "~"), (43, Key::Backslash, "\\", "|"), (51, Key::Comma, ",", "<"), (52, Key::Period, ".", ">"),
    (53, Key::Slash, "/", "?"), (57, Key::Space, " ", " "),
    (1, Key::Escape, "", ""), (14, Key::Backspace, "", ""), (15, Key::Tab, "", ""), (28, Key::Enter, "", ""), (96, Key::Enter, "", ""),
    (102, Key::Home, "", ""), (103, Key::ArrowUp, "", ""), (104, Key::PageUp, "", ""), (105, Key::ArrowLeft, "", ""),
    (106, Key::ArrowRight, "", ""), (107, Key::End, "", ""), (108, Key::ArrowDown, "", ""), (109, Key::PageDown, "", ""),
    (111, Key::Delete, "", ""),
    // The number block, as if Num Lock is always on.
    (71, Key::Num7, "7", "7"), (72, Key::Num8, "8", "8"), (73, Key::Num9, "9", "9"), (75, Key::Num4, "4", "4"), (76, Key::Num5, "5", "5"),
    (77, Key::Num6, "6", "6"), (79, Key::Num1, "1", "1"), (80, Key::Num2, "2", "2"), (81, Key::Num3, "3", "3"), (82, Key::Num0, "0", "0"),
    (83, Key::Period, ".", "."), (74, Key::Minus, "-", "-"), (78, Key::Plus, "+", "+"),
];

pub struct Input {
    screen: Vec2,
    pub pointer: Pos2,
    /// The mouse was used, so its arrow shows.
    pub seen: bool,
    shift: [bool; 2],
    ctrl: [bool; 2],
    right_alt: bool,
    caps: bool,
    /// The mouse buttons that are down now.
    down: Vec<PointerButton>,
    /// What Ctrl+C took.
    pub clipboard: String,
}

impl Input {
    /// `screen` is in egui's points.
    pub fn new(screen: Vec2) -> Input {
        let pointer = (screen / 2.0).to_pos2();
        Input { screen, pointer, seen: false, shift: [false; 2], ctrl: [false; 2], right_alt: false, caps: false, down: vec![], clipboard: String::new() }
    }

    pub fn modifiers(&self) -> Modifiers {
        let ctrl = self.ctrl[0] || self.ctrl[1];
        Modifiers { shift: self.shift[0] || self.shift[1], ctrl, command: ctrl, ..Modifiers::NONE }
    }

    /// One message of the kernel. `size` is the largest place on each axis of a device that names
    /// places instead of steps, such as a virtual machine's mouse.
    pub fn take(&mut self, kind: u16, code: u16, value: i32, size: Vec2, out: &mut Vec<Event>) {
        match (kind, code) {
            (KEY, _) => self.key(code, value, out),
            (NOTE, 3) => self.let_go(out), // the kernel lost messages, because we were too slow
            (MOVED_BY, 0) => self.move_to(self.pointer + vec2(value as f32, 0.0), out),
            (MOVED_BY, 1) => self.move_to(self.pointer + vec2(0.0, value as f32), out),
            (MOVED_BY, 8) => out.push(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, value as f32),
                source: MouseWheelSource::Wheel,
                phase: TouchPhase::Move,
                modifiers: self.modifiers(),
            }),
            (MOVED_TO, 0) if size.x > 0.0 => self.move_to(pos2(value as f32 / size.x * self.screen.x, self.pointer.y), out),
            (MOVED_TO, 1) if size.y > 0.0 => self.move_to(pos2(self.pointer.x, value as f32 / size.y * self.screen.y), out),
            _ => {}
        }
    }

    /// Forgets every button and key that is down, because we may never hear that it was let go.
    pub fn let_go(&mut self, out: &mut Vec<Event>) {
        let modifiers = Modifiers::NONE;
        if !self.down.is_empty() {
            // Far away from every button on the screen, so this is never a click on "Yes".
            let pos = pos2(-10_000.0, -10_000.0);
            out.push(Event::PointerMoved(pos));
            out.extend(self.down.drain(..).map(|button| Event::PointerButton { pos, button, pressed: false, modifiers }));
            out.push(Event::PointerMoved(self.pointer));
        }
        if self.modifiers() != modifiers {
            out.push(Event::ModifiersChanged(modifiers));
        }
        (self.shift, self.ctrl, self.right_alt) = ([false; 2], [false; 2], false);
    }

    fn move_to(&mut self, p: Pos2, out: &mut Vec<Event>) {
        self.pointer = p.clamp(Pos2::ZERO, (self.screen - vec2(1.0, 1.0)).to_pos2());
        self.seen = true;
        out.push(Event::PointerMoved(self.pointer));
    }

    /// `value`: 0 let go, 1 pressed, 2 still held.
    fn key(&mut self, code: u16, value: i32, out: &mut Vec<Event>) {
        let pressed = value != 0;
        let before = self.modifiers();
        match code {
            42 => self.shift[0] = pressed,
            54 => self.shift[1] = pressed,
            29 => self.ctrl[0] = pressed,
            97 => self.ctrl[1] = pressed,
            100 => self.right_alt = pressed,
            58 => self.caps ^= value == 1,
            0x110..=0x112 => {
                let button = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle][code as usize - 0x110];
                self.down.retain(|b| *b != button);
                if pressed {
                    self.down.push(button);
                }
                out.push(Event::PointerButton { pos: self.pointer, button, pressed, modifiers: before });
            }
            _ => {
                let Some((_, key, small, large)) = KEYS.iter().find(|k| k.0 == code) else { return };
                let modifiers = self.modifiers();
                if pressed && modifiers.ctrl {
                    match key {
                        Key::C => return out.push(Event::Copy),
                        Key::X => return out.push(Event::Cut),
                        Key::V => return out.push(Event::Paste(self.clipboard.clone())),
                        _ => {}
                    }
                }
                out.push(Event::Key { key: *key, physical_key: None, pressed, repeat: value == 2, modifiers });
                let letter = small.as_bytes().first().is_some_and(u8::is_ascii_lowercase);
                let text = if self.right_alt && *key == Key::Num4 {
                    "₹"
                } else if modifiers.shift ^ (self.caps && letter) {
                    large
                } else {
                    small
                };
                if pressed && !modifiers.ctrl && !text.is_empty() {
                    out.push(Event::Text(text.into()));
                }
            }
        }
        if self.modifiers() != before {
            out.push(Event::ModifiersChanged(self.modifiers()));
        }
    }
}

/// The events for the next picture. Enter can move the keyboard to another box, and that counts
/// only from the picture after it. So what was typed after Enter waits.
pub fn next(events: &mut Vec<Event>) -> Vec<Event> {
    let enter = events.iter().position(|e| matches!(e, Event::Key { key: Key::Enter, pressed: true, .. }));
    let rest = events.split_off(enter.map_or(events.len(), |n| n + 1));
    std::mem::replace(events, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(keys: &[(u16, i32)]) -> String {
        let (mut i, mut out) = (Input::new(vec2(100.0, 100.0)), vec![]);
        keys.iter().for_each(|(code, value)| i.take(KEY, *code, *value, Vec2::ZERO, &mut out));
        out.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
    }

    #[test]
    fn typing_works_with_shift_caps_lock_and_rupee() {
        assert_eq!(typed(&[(35, 1), (35, 0), (23, 1), (23, 2)]), "hii", "a held key repeats");
        assert_eq!(typed(&[(42, 1), (35, 1), (2, 1), (42, 0), (23, 1)]), "H!i");
        assert_eq!(typed(&[(58, 1), (58, 0), (35, 1), (2, 1), (42, 1), (35, 1)]), "H1h", "Caps Lock changes letters only");
        assert_eq!(typed(&[(100, 1), (5, 1), (100, 0), (5, 1)]), "₹4");
        assert_eq!(typed(&[(29, 1), (30, 1), (29, 0), (28, 1), (999, 1)]), "", "commands and unknown keys write nothing");
    }

    #[test]
    fn lost_messages_let_go_of_everything_and_click_on_nothing() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0));
        let frame = |events: Vec<Event>| {
            let (mut clicked, mut down) = (false, false);
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
                clicked = ui.add_sized([200.0, 100.0], egui::Button::new("Yes")).clicked();
                down = ui.input(|i| i.pointer.any_down() || i.modifiers.any());
            });
            out.textures_delta.clear();
            (clicked, down)
        };
        // The other messages of a click, then either "let go" or "messages were lost".
        for (last, want) in [((KEY, 0x110, 0), true), ((NOTE, 3, 0), false)] {
            let (mut i, mut out) = (Input::new(vec2(200.0, 100.0)), vec![]);
            i.take(MOVED_BY, 0, 1, Vec2::ZERO, &mut out);
            frame(std::mem::take(&mut out));
            i.take(KEY, 0x110, 1, Vec2::ZERO, &mut out);
            assert_eq!(frame(std::mem::take(&mut out)), (false, true));
            i.take(last.0, last.1, last.2, Vec2::ZERO, &mut out);
            assert_eq!(frame(std::mem::take(&mut out)), (want, false));
        }
        assert_eq!(typed(&[(42, 1), (35, 1)]), "H");
        let (mut i, mut out) = (Input::new(vec2(200.0, 100.0)), vec![]);
        i.take(KEY, 29, 1, Vec2::ZERO, &mut out);
        i.take(NOTE, 3, 0, Vec2::ZERO, &mut out);
        assert_eq!((i.modifiers(), out.last()), (Modifiers::NONE, Some(&Event::ModifiersChanged(Modifiers::NONE))));
    }

    /// A slow computer gets many keys at once.
    #[test]
    fn no_letter_is_lost_after_enter() {
        let ctx = egui::Context::default();
        let mut lock = mascot_ui::lock::Lock::new(&ctx, true);
        let (mut i, mut events) = (Input::new(vec2(1280.0, 800.0)), vec![]);
        let good = [35, 23, 57, 35, 23, 57, 35, 23, 28]; // "hi hi hi" and Enter
        let other = [30, 28];
        for code in good.iter().chain(&other).chain(&good).chain(&good).copied() {
            i.take(KEY, code, 1, Vec2::ZERO, &mut events);
            i.take(KEY, code, 0, Vec2::ZERO, &mut events);
        }
        let (mut got, mut first) = (None, true);
        while !events.is_empty() {
            let events = if std::mem::take(&mut first) { vec![] } else { next(&mut events) };
            let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| got = got.take().or(lock.frame(ui)));
            out.textures_delta.clear();
        }
        assert_eq!(got.as_deref(), Some("hi hi hi"));
    }

    #[test]
    fn every_key_is_listed_once() {
        for (n, k) in KEYS.iter().enumerate() {
            assert!(!KEYS[..n].iter().any(|o| o.0 == k.0), "{}", k.0);
        }
    }

    #[test]
    fn the_pointer_stays_on_the_screen() {
        let (mut i, mut out) = (Input::new(vec2(200.0, 100.0)), vec![]);
        i.take(MOVED_BY, 0, -5000, Vec2::ZERO, &mut out);
        i.take(MOVED_BY, 1, 5000, Vec2::ZERO, &mut out);
        assert_eq!(i.pointer, pos2(0.0, 99.0));
        let size = vec2(32767.0, 32767.0);
        i.take(MOVED_TO, 0, 16384, size, &mut out);
        i.take(MOVED_TO, 1, 16384, size, &mut out);
        assert!((i.pointer - pos2(100.0, 50.0)).length() < 0.1);
        i.take(MOVED_TO, 0, 5, Vec2::ZERO, &mut out); // a device that did not tell its size
        i.take(KEY, 0x110, 1, Vec2::ZERO, &mut out);
        assert!(matches!(out.last(), Some(Event::PointerButton { pressed: true, pos, .. }) if *pos == i.pointer));
    }
}
