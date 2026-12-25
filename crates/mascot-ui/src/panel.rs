//! The open panel: tasks, wallet, memory, rules and the log.
use crate::mascot::Mood;
use crate::{App, LOW, SMALL};
use agent_core::protocol::*;
use egui::*;
use policy_engine::rupees;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tool_runtime::system::Battery;
use wallet_service::Outcome;

pub const SKY: Color32 = Color32::from_rgb(0xdf, 0xea, 0xf4);
const PAPER: Color32 = Color32::from_rgb(0xf6, 0xf9, 0xfc);
const CARD: Color32 = Color32::WHITE;
const INK: Color32 = Color32::from_rgb(0x12, 0x25, 0x3a);
const SOFT: Color32 = Color32::from_rgb(0x56, 0x68, 0x7c);
const LINE: Color32 = Color32::from_rgb(0xd9, 0xe2, 0xeb);
pub const BLUE: Color32 = Color32::from_rgb(0x2b, 0x5d, 0x8c);
const GREEN: Color32 = Color32::from_rgb(0x1d, 0x7a, 0x4b);
pub const RED: Color32 = Color32::from_rgb(0xb5, 0x3a, 0x2a);
const AMBER: Color32 = Color32::from_rgb(0xc9, 0x86, 0x00);
const AMBER_PAPER: Color32 = Color32::from_rgb(0xff, 0xf5, 0xdf);

/// A new question ignores clicks for this long, so a click meant for something else is not a yes.
const NO_ACCIDENTS: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Tasks,
    Wallet,
    Memory,
    Rules,
    Log,
}

/// Windows' own font, so ₹ and Hindi letters show, and calm light colours.
pub fn style(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let windows = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    for (n, file) in ["segoeui.ttf", "Nirmala.ttc", "seguisym.ttf"].iter().enumerate() {
        if let Ok(raw) = std::fs::read(windows.join(file)) {
            fonts.font_data.insert(file.to_string(), Arc::new(FontData::from_owned(raw)));
            let list = fonts.families.entry(FontFamily::Proportional).or_default();
            list.insert(n.min(list.len()), file.to_string());
        }
    }
    let mut bold = fonts.families[&FontFamily::Proportional].clone();
    if let Ok(raw) = std::fs::read(windows.join("seguisb.ttf")) {
        fonts.font_data.insert("bold".into(), Arc::new(FontData::from_owned(raw)));
        bold.insert(0, "bold".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Light);
    // Else a click that takes longer than 0.8 seconds does nothing: a slow hand, or a slow computer.
    ctx.options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
    ctx.all_styles_mut(|s| {
        for (style, size) in [(TextStyle::Body, 14.5), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0), (TextStyle::Heading, 18.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        let v = &mut s.visuals;
        v.panel_fill = PAPER;
        v.override_text_color = Some(INK);
        v.hyperlink_color = BLUE;
        v.selection.bg_fill = Color32::from_rgb(0xcf, 0xe2, 0xf5);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xe6, 0xed, 0xf4);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xd6, 0xe3, 0xef);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.text_edit_bg_color = Some(CARD);
    });
}

fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("bold".into())))
}

pub fn soft(text: impl Into<String>) -> RichText {
    RichText::new(text).color(SOFT).size(12.5)
}

pub fn strong_button(ui: &mut Ui, text: &str, color: Color32, enabled: bool) -> bool {
    ui.add_enabled(enabled, Button::new(RichText::new(text).color(Color32::WHITE)).fill(color)).clicked()
}

pub fn card(ui: &mut Ui, fill: Color32, line: Color32, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(fill).stroke(Stroke::new(1.0, line)).corner_radius(10).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

pub fn battery(ui: &mut Ui, b: Option<Battery>) {
    match b {
        Some(b) if b.percent <= LOW && !b.plugged => {
            ui.label(RichText::new(format!("The battery is low: {}%. Please plug me in. At 3% I turn off.", b.percent)).color(RED).strong());
        }
        Some(b) => drop(ui.label(soft(format!("Battery: {}%{}", b.percent, if b.plugged { ", plugged in" } else { "" })))),
        None => {}
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(bold(text, 15.0));
}

/// The user picks a folder or a file. The appliance has no such window yet.
#[cfg(windows)]
fn pick(title: &str, from: &Path, folder: bool) -> Option<PathBuf> {
    let window = rfd::FileDialog::new().set_title(title).set_directory(from);
    if folder { window.pick_folder() } else { window.pick_file() }
}

#[cfg(not(windows))]
fn pick(_: &str, _: &Path, _: bool) -> Option<PathBuf> {
    None
}

impl App {
    /// The appliance: the mascot on the left, its panel on the right, and nothing else.
    pub fn whole_screen(&mut self, ui: &mut Ui, snap: Option<&Snapshot>, mood: Mood) {
        self.forgets = snap.is_some_and(|s| tool_runtime::system::in_memory_only(&s.home_folder));
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, SKY);
        let (left, right) = all.split_left_right_at_x(all.right() - (all.width() * 0.5).clamp(430.0, 640.0));
        self.paint(ui, left.center() - vec2(0.0, 20.0), left.width().min(left.height()) * 0.2, mood);
        ui.scope_builder(UiBuilder::new().max_rect(left.shrink(24.0)).layout(Layout::bottom_up(Align::Center)), |ui| {
            if ui.button("Turn off").clicked() {
                self.quit(ui.ctx());
            }
            self.sleep |= ui.button("Sleep").on_hover_text("Any key wakes me.").clicked();
            battery(ui, self.battery);
            ui.label(soft(if self.forgets { "Early test version. I forget everything when I turn off." } else { "Early test version." }));
        });
        self.offer(ui, left.shrink(24.0));
        ui.scope_builder(UiBuilder::new().max_rect(right.shrink(12.0)), |ui| self.large(ui, snap, mood));
    }

    /// A newer system never comes in by itself.
    fn offer(&mut self, ui: &mut Ui, place: Rect) {
        if self.too_large {
            ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
                card(ui, Color32::WHITE, LINE, |ui| {
                    ui.label("There is a newer version of me, but it is too large for this system disk. I did not change anything, and your data is safe.");
                    ui.label(soft("It needs a new system disk. The script scripts\\appliance.ps1 makes one, and your data stays."));
                });
            });
        }
        let Some(made) = self.update.and_then(|v| chrono::DateTime::from_timestamp(v.into(), 0)) else { return };
        ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
            card(ui, Color32::WHITE, BLUE, |ui| {
                if self.install {
                    ui.label("I put the new version in and start again. Please don't turn me off.");
                    return;
                }
                ui.label(format!("There is a newer version of me, from {}. I checked that it is real.", made.format("%-d %B %Y")));
                ui.label(soft("Your data stays. If the new version does not work, the old one comes back."));
                if strong_button(ui, "Put it in and start again", BLUE, !self.ends) {
                    self.install = true;
                    self.quit(ui.ctx());
                }
            });
        });
    }

    pub fn large(&mut self, ui: &mut Ui, snap: Option<&Snapshot>, mood: Mood) {
        let whole = Frame::new().fill(PAPER).stroke(Stroke::new(1.0, LINE)).corner_radius(18).outer_margin(4).inner_margin(14);
        whole.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.header(ui, snap, mood);
            let Some(s) = snap else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    if let Some(why) = &self.link.get().trouble {
                        ui.add(Label::new(format!("I can't start. {why}")).wrap());
                    }
                });
                ui.add_space(20.0);
                if ui.button("Quit").clicked() {
                    self.quit(ui.ctx());
                }
                return;
            };
            ui.horizontal(|ui| {
                for (tab, name) in [(Tab::Tasks, "Tasks"), (Tab::Wallet, "Wallet"), (Tab::Memory, "Memory"), (Tab::Rules, "Rules"), (Tab::Log, "Log")] {
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        self.tab = tab;
                        self.sure = None;
                        if matches!(tab, Tab::Wallet | Tab::Log) {
                            self.link.send(Request::Receipts);
                        }
                    }
                }
            });
            ui.separator();
            if let Some(w) = &s.warning {
                card(ui, AMBER_PAPER, AMBER, |ui| drop(ui.label(w)));
            }
            Panel::bottom("ask").frame(Frame::NONE).show_separator_line(false).show(ui, |ui| self.ask_box(ui, s));
            ScrollArea::vertical().auto_shrink(false).id_salt(self.tab as u8).show(ui, |ui| match self.tab {
                Tab::Tasks => self.tasks(ui, s),
                Tab::Wallet => self.wallet(ui, s),
                Tab::Memory => self.memory(ui, s),
                Tab::Rules => self.rules(ui, s),
                Tab::Log => self.log(ui),
            });
        });
    }

    fn header(&mut self, ui: &mut Ui, snap: Option<&Snapshot>, mood: Mood) {
        let busy = snap.map_or(0, |s| s.tasks.iter().filter(|t| !t.status.is_over()).count());
        let says = match mood {
            Mood::Offline => "Waking up...",
            Mood::Listening if self.live().ready => "Listening. Let go when done.",
            Mood::Listening => "One moment...",
            Mood::Asking => "I need your answer.",
            Mood::Working => "Working on it.",
            Mood::Happy => "Done.",
            Mood::Sad => "That did not work.",
            Mood::Idle => "What can I do for you?",
        };
        ui.horizontal(|ui| {
            if !self.full {
                let (face, drag) = ui.allocate_exact_size(vec2(54.0, 62.0), Sense::click_and_drag());
                self.paint(ui, face.center() + vec2(0.0, 9.0), 20.0, mood);
                if drag.drag_started() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
            }
            ui.label(RichText::new(says).heading());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.full && ui.button("Hide").on_hover_text("Make me small. I keep working.").clicked() {
                    self.set_open(ui.ctx(), false);
                }
                if busy > 0 && strong_button(ui, "Stop", RED, true) {
                    self.voice.quiet.store(true, Ordering::SeqCst);
                    self.link.send(Request::Stop { task: None });
                }
            });
        });
    }

    /// What "this folder" and "this file" mean.
    fn this_folder(&mut self, ui: &mut Ui, s: &Snapshot) {
        ui.horizontal(|ui| {
            let folder = self.folder.clone().unwrap_or_else(|| s.home_folder.clone());
            let name = folder.file_name().map_or(folder.display().to_string(), |n| n.to_string_lossy().to_string());
            if ui.small_button(format!("Folder: {name}")).on_hover_text(format!("\"This folder\" is {}. Click to change it.", folder.display())).clicked()
                && let Some(f) = pick("Choose a folder", &folder, true)
            {
                self.folder = Some(f);
            }
            match self.file.as_ref().map(|f| f.file_name().unwrap_or_default().to_string_lossy().to_string()) {
                None => {
                    if ui.small_button("Add a file").on_hover_text("Then you can say \"this file\". You can also drop a file on me.").clicked() {
                        self.file = pick("Choose a file", &folder, false);
                    }
                }
                Some(name) => {
                    if ui.small_button(format!("File: {name}  x")).on_hover_text("Click to remove it").clicked() {
                        self.file = None;
                    }
                }
            }
        });
    }

    fn ask_box(&mut self, ui: &mut Ui, s: &Snapshot) {
        ui.separator();
        let toast = self.link.get().toast.clone();
        if let Some((text, at)) = toast
            && at.elapsed() < Duration::from_secs(12)
        {
            card(ui, AMBER_PAPER, AMBER, |ui| drop(ui.label(text)));
            ui.ctx().request_repaint_after(Duration::from_secs(12));
        }
        if !self.full {
            self.this_folder(ui, s);
        }
        ui.horizontal(|ui| {
            let talk = voice::READY.then(|| ui.add_sized([58.0, 34.0], Button::new(if self.voice.held.is_some() { "..." } else { "Talk" }).sense(Sense::drag())));
            if let Some(talk) = talk {
                if self.voice.heard.is_none() && self.input.is_empty() {
                    // Otherwise it would cover the words.
                    talk.clone().on_hover_text("Hold this button and talk. Your voice stays on this computer.");
                }
                if pressed(&talk) {
                    self.start_listening(ui.ctx());
                }
            }
            if self.voice.held.is_some() && ui.input(|i| let_go(&i.pointer)) {
                self.stop_listening();
            }
            let width = ui.available_width() - 66.0;
            // Long sentences wrap, so the user can check all the words. Enter sends.
            let area = |text| {
                let new_line = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
                TextEdit::multiline(text).desired_rows(1).desired_width(width).return_key(new_line).margin(vec2(10.0, 8.0))
            };
            if self.voice.heard.is_some() {
                let live = self.live().clone();
                let hint = if live.ready { "Talk now" } else { "One moment..." };
                let text = ui.add_enabled(false, area(&mut live.words.as_str()).hint_text(hint));
                let bar = Rect::from_min_size(text.rect.left_bottom() - vec2(0.0, 4.0), vec2(text.rect.width() * live.level, 4.0));
                ui.painter().rect_filled(bar, 2.0, BLUE);
                return;
            }
            let text = ui.add(area(&mut self.input).hint_text("Ask me to do something"));
            if self.input.is_empty() {
                self.voice.said.clear();
            }
            if !text.has_focus() {
                ui.painter().rect_stroke(text.rect, 8.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
            }
            // On the appliance there is nothing else to type into, so the keys always land here.
            let free = self.full && ui.memory(|m| m.focused().is_none());
            if std::mem::take(&mut self.focus_input) || free {
                text.request_focus();
            }
            let enter = text.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
            let ready = !self.input.trim().is_empty();
            if (strong_button(ui, "Send", BLUE, ready) || enter) && ready {
                self.send_box();
            }
        });
    }

    // ---- Tasks

    fn tasks(&mut self, ui: &mut Ui, s: &Snapshot) {
        if s.tasks.is_empty() {
            ui.add_space(10.0);
            ui.label("Hello! Try one of these:");
            for example in ["What can you do?", "How much battery and storage do I have?", "Pay for this test item", "Order a pizza for me"] {
                if ui.button(example).clicked() {
                    self.submit(example.into(), false);
                }
            }
        }
        for t in &s.tasks {
            if let Some(q) = &t.question {
                self.question(ui, t, q);
            }
        }
        for t in &s.tasks {
            self.task(ui, t);
        }
    }

    fn question(&mut self, ui: &mut Ui, t: &TaskView, q: &Question) {
        let age = self.seen.get(&q.id).map_or(Duration::ZERO, Instant::elapsed);
        let ready = age > NO_ACCIDENTS;
        if !ready {
            ui.ctx().request_repaint_after(NO_ACCIDENTS - age);
        }
        let mut answer = None;
        card(ui, AMBER_PAPER, AMBER, |ui| {
            ui.label(soft(format!("You asked: {}", t.request)));
            ui.add(Label::new(bold(&q.title, 16.0)).wrap());
            if !q.detail.is_empty() {
                ScrollArea::vertical().max_height(300.0).id_salt(q.id).show(ui, |ui| ui.label(&q.detail));
            }
            match &q.kind {
                QuestionKind::Approve { always } => {
                    ui.horizontal(|ui| {
                        if strong_button(ui, "Yes, do it", GREEN, ready) {
                            answer = Some(Answer::Allow);
                        }
                        if ui.add_enabled(ready, Button::new("No")).clicked() {
                            answer = Some(Answer::Deny);
                        }
                    });
                    if let Some(always) = always
                        && ui.add_enabled(ready, Button::new(always).small()).clicked()
                    {
                        answer = Some(Answer::AllowAlways);
                    }
                }
                QuestionKind::Choose { options } => {
                    for (i, o) in options.iter().enumerate() {
                        if ui.add_enabled(ready, Button::new(o).min_size(vec2(ui.available_width(), 30.0))).clicked() {
                            answer = Some(Answer::Choice(i));
                        }
                    }
                    if ui.small_button("Never mind").clicked() {
                        answer = Some(Answer::Deny);
                    }
                }
                QuestionKind::Write { suggestion } => {
                    let text = self.writing.entry(q.id).or_insert_with(|| suggestion.clone());
                    let edit = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let filled = ready && !text.trim().is_empty();
                    ui.horizontal(|ui| {
                        if (strong_button(ui, "OK", BLUE, filled) || enter) && filled {
                            answer = Some(Answer::Text(text.clone()));
                        }
                        if ui.button("Never mind").clicked() {
                            answer = Some(Answer::Deny);
                        }
                    });
                }
            }
        });
        if let Some(answer) = answer {
            self.link.send(Request::Answer { question: q.id, answer });
        }
    }

    fn task(&mut self, ui: &mut Ui, t: &TaskView) {
        let (word, color) = match t.status {
            Status::Running => ("Working", BLUE),
            Status::Waiting => ("Waiting for you", AMBER),
            Status::Done => ("Done", GREEN),
            Status::Failed => ("Did not work", RED),
            Status::Stopped => ("Stopped", SOFT),
        };
        card(ui, CARD, LINE, |ui| {
            ui.add(Label::new(bold(&t.request, 14.5)).wrap());
            ui.horizontal(|ui| {
                ui.label(bold(word, 12.5).color(color));
                let mut facts = vec![t.started.format("%H:%M").to_string(), format!("{} s", t.seconds)];
                if t.spent > 0 {
                    facts.push(format!("{} test money", rupees(t.spent)));
                }
                if t.ai_usd > 0.0 {
                    facts.push(format!("AI ${:.2} list price", t.ai_usd));
                }
                ui.label(soft(facts.join("  ·  ")));
                if !t.status.is_over() && ui.small_button("Stop").clicked() {
                    self.link.send(Request::Stop { task: Some(t.id) });
                }
            });
            if let Some(r) = &t.result {
                ui.add(Label::new(r).wrap());
            }
            if !t.links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (label, address) in &t.links {
                        if ui.button(label).on_hover_text(address).clicked()
                            && let Err(e) = tool_runtime::apps::open_link(address)
                        {
                            self.link.say(e);
                        }
                    }
                });
            }
            let running = !t.status.is_over();
            if !t.steps.is_empty() {
                CollapsingHeader::new(soft(format!("Steps ({})", t.steps.len()))).id_salt((t.id, running)).default_open(running).show(ui, |ui| {
                    for step in &t.steps {
                        let (mark, color) = match step.status {
                            Status::Done => ("✔", GREEN),
                            Status::Running => ("▶", BLUE),
                            Status::Waiting => ("?", AMBER),
                            Status::Failed => ("✖", RED),
                            Status::Stopped => ("■", SOFT),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(mark).color(color).size(12.0));
                            ui.label(RichText::new(&step.title).size(13.0));
                        });
                        if !step.note.is_empty() {
                            ui.indent(&step.title, |ui| ui.label(soft(&step.note)));
                        }
                    }
                });
            }
            if !t.files.is_empty() {
                CollapsingHeader::new(soft(format!("Files ({})", t.files.len()))).id_salt((t.id, "files")).show(ui, |ui| {
                    t.files.iter().for_each(|f| drop(ui.label(soft(f))));
                });
            }
        });
    }

    // ---- Wallet

    fn wallet(&mut self, ui: &mut Ui, s: &Snapshot) {
        let w = &s.wallet;
        card(ui, CARD, LINE, |ui| {
            ui.label(bold("TEST MONEY. This is not real.", 12.5).color(AMBER));
            ui.label(bold(rupees(w.balance), 32.0));
            ui.label(soft(format!("Spent today: {} of {}", rupees(w.spent_today), rupees(w.limits.per_day))));
            ui.horizontal(|ui| {
                let (text, color) = if w.frozen { ("Unfreeze the wallet", GREEN) } else { ("Freeze: stop all payments", RED) };
                if strong_button(ui, text, color, true) {
                    self.link.send(Request::FreezeWallet { on: !w.frozen });
                }
                if ui.button("Add ₹500 test money").clicked() {
                    self.link.send(Request::TopUpTestMoney { paise: 500_00 });
                }
            });
            if w.frozen {
                ui.label(RichText::new("The wallet is frozen. No payment can go out.").color(RED));
            }
        });

        title(ui, "Limits");
        let l = self.limits.get_or_insert_with(|| w.limits.clone());
        Grid::new("limits").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
            for (name, value) in [
                ("Most for one payment", &mut l.per_payment),
                ("Most for one task", &mut l.per_task),
                ("Most for one day", &mut l.per_day),
                ("Most for one shop in a day", &mut l.per_merchant_day),
                ("Ask me above (0 = always ask)", &mut l.ask_above),
            ] {
                ui.label(name);
                let mut whole = *value / 100;
                if ui.add(DragValue::new(&mut whole).range(0..=100_000).prefix("₹")).changed() {
                    *value = whole * 100;
                }
                ui.end_row();
            }
        });
        let changed = *l != w.limits;
        let (new, mut done) = (l.clone(), false);
        ui.horizontal(|ui| {
            if strong_button(ui, "Save limits", BLUE, changed) {
                self.link.send(Request::SetLimits { limits: new });
                done = true;
            }
            done |= changed && ui.button("Undo").clicked();
        });
        if done || !changed {
            self.limits = None;
        }

        title(ui, "Payments");
        let shared = self.link.get();
        let Some(Reply::Receipts { payments, .. }) = &shared.receipts else { return };
        if payments.is_empty() {
            ui.label(soft("No payments yet."));
        }
        for r in payments.iter().rev().take(50) {
            let (word, color) = match &r.outcome {
                Outcome::Paid => ("Paid".to_string(), GREEN),
                Outcome::Blocked(why) => (format!("Blocked. {why}"), RED),
                Outcome::Refused => ("You said no".into(), SOFT),
            };
            card(ui, CARD, LINE, |ui| {
                ui.label(format!("{} to {} for {}", rupees(r.amount), r.merchant, r.item));
                ui.label(RichText::new(word).color(color).size(12.5));
                ui.label(soft(format!("Receipt {}  ·  {}  ·  TEST  ·  balance {}", r.number, r.time.format("%d %b %H:%M"), rupees(r.balance_after))));
            });
        }
    }

    // ---- Memory

    fn memory(&mut self, ui: &mut Ui, s: &Snapshot) {
        let until = if self.forgets { " It is gone when I turn off." } else { "" };
        ui.label(format!("I keep this on this computer only, encrypted.{until} To add something, say \"Remember that ...\"."));
        if s.memory.is_empty() {
            ui.label(soft("Nothing yet."));
        }
        for m in &s.memory {
            card(ui, CARD, LINE, |ui| {
                ui.label(&m.text);
                ui.horizontal(|ui| {
                    ui.label(soft(format!("{:?}{}", m.kind, if m.private { "  ·  private, never sent without a yes" } else { "" })));
                    if ui.small_button("Forget").clicked() {
                        self.link.send(Request::Forget { id: m.id });
                    }
                });
            });
        }
        title(ui, "Your data");
        // The appliance can't choose a folder yet, and its disk is the only place.
        if !self.full
            && ui.button("Save a readable copy of everything").clicked()
            && let Some(folder) = pick("Where should the copy go?", &s.home_folder, true)
        {
            self.link.send(Request::Export { folder: folder.clone() });
            self.link.say(format!("Saving mascot-data.json in {}", folder.display()));
        }
        // Two clicks, and the second one only counts for a few seconds.
        if self.sure.is_some_and(|at| at.elapsed() < Duration::from_secs(8)) {
            ui.label(RichText::new("This deletes memory, log, receipts and rules for ever. Your own files stay.").color(RED));
            ui.horizontal(|ui| {
                if strong_button(ui, "Yes, delete everything", RED, self.sure.is_some_and(|at| at.elapsed() > NO_ACCIDENTS)) {
                    self.link.send(Request::DeleteAllData);
                    self.sure = None;
                }
                if ui.button("No").clicked() {
                    self.sure = None;
                }
            });
            ui.ctx().request_repaint_after(NO_ACCIDENTS);
        } else if ui.button("Delete everything about me...").clicked() {
            self.sure = Some(Instant::now());
        }
    }

    // ---- Rules

    fn rules(&mut self, ui: &mut Ui, s: &Snapshot) {
        let link = self.link.clone();
        let list = |ui: &mut Ui, name: &str, empty: &str, items: Vec<(String, Allowed)>| {
            title(ui, name);
            if items.is_empty() {
                ui.label(soft(empty));
            }
            for (text, what) in items {
                ui.horizontal(|ui| {
                    if ui.small_button("Take back").clicked() {
                        link.send(Request::Revoke { what });
                    }
                    ui.add(Label::new(&text).truncate()).on_hover_text(&text);
                });
            }
        };
        ui.label("I always ask before I delete, replace, send, publish, pay, press a button on a website or run new code.");
        list(ui, "Folders I may use", "None. I ask every time.", s.folders.iter().map(|f| (f.display().to_string(), Allowed::Folder(f.clone()))).collect());
        list(ui, "Apps I may open", "None. I ask every time.", s.apps.iter().map(|a| (a.clone(), Allowed::App(a.clone()))).collect());
        list(ui, "Shops I know", "None.", s.wallet.limits.merchants.iter().map(|m| (m.clone(), Allowed::Merchant(m.clone()))).collect());
        list(ui, "AI services that may see normal tasks", "None. I ask every time.", s.providers.iter().map(|p| (p.clone(), Allowed::Provider(p.clone()))).collect());

        title(ui, "Helpers");
        for w in &s.workers {
            ui.label(format!("{}: {}", w.name, w.note));
        }
        let model = s.model.clone().unwrap_or_else(|| "none. Simple commands work without one.".into());
        ui.label(format!("Planning model: {model}"));
        if s.model.is_some() {
            if ui.small_button("Disconnect the model").clicked() {
                self.link.send(Request::ConnectModel { model: None });
            }
        } else {
            if ui.small_button("Look for a model on this computer").clicked() {
                self.link.send(Request::FindModel);
            }
            CollapsingHeader::new("Connect a planning model").show(ui, |ui| {
                ui.label(soft("If Ollama has a model on this computer, I find it myself. For an online model, fill this in. The key is stored encrypted and never shown again."));
                let m = &mut self.model;
                let key = m.key.get_or_insert_default();
                for (hint, text, hide) in [
                    ("Name, like DeepSeek", &mut m.name, false),
                    ("Address, like https://api.deepseek.com", &mut m.url, false),
                    ("Model, like deepseek-chat", &mut m.model, false),
                    ("Key", key, true),
                ] {
                    ui.add(TextEdit::singleline(text).hint_text(hint).password(hide).desired_width(f32::INFINITY));
                }
                if strong_button(ui, "Connect", BLUE, !self.model.name.trim().is_empty() && !self.model.url.trim().is_empty()) {
                    let mut model = self.model.clone();
                    model.key = model.key.filter(|k| !k.trim().is_empty());
                    self.model.key = None;
                    self.link.send(Request::ConnectModel { model: Some(model) });
                }
            });
        }

        title(ui, "What leaves this computer");
        for line in [
            "Coding jobs: your words and the files in that folder go to Anthropic (Claude Code) or OpenAI (Codex). I ask each time.",
            "Research: your topic goes to Wikipedia.",
            "Chrome: what you search and open, like in any browser.",
            "An online planning model, only if you connect one: your request, and the text of the pages and files it works on.",
            "Nothing else. No usage data is collected.",
        ] {
            // The appliance has no coding workers and no Chrome yet.
            if !self.full || !(line.starts_with("Coding") || line.starts_with("Chrome")) {
                ui.label(format!("•  {line}"));
            }
        }
        if self.full {
            return;
        }
        ui.add_space(10.0);
        if ui.button("Quit the mascot").on_hover_text("Stops me and everything I am doing").clicked() {
            self.quit(ui.ctx());
        }
    }

    // ---- Log

    fn log(&mut self, ui: &mut Ui) {
        if ui.small_button("Refresh").clicked() {
            self.link.send(Request::Receipts);
        }
        let shared = self.link.get();
        let Some(Reply::Receipts { log, log_ok, .. }) = &shared.receipts else { return };
        let (text, color) = if *log_ok { ("The log is complete. Nobody changed it.", GREEN) } else { ("Something changed or removed parts of this log!", RED) };
        ui.label(bold(text, 14.5).color(color));
        for e in log.iter().rev().take(200) {
            let task = if e.task == 0 { String::new() } else { format!("  ·  task {}", e.task) };
            ui.label(soft(format!("{}  ·  {}{task}", e.time.format("%d %b %H:%M:%S"), e.kind)));
            ui.add(Label::new(RichText::new(e.text.chars().take(500).collect::<String>()).size(13.0)).wrap());
            ui.separator();
        }
    }
}

/// The small window must have room for the lamp's glow.
const _: () = assert!(SMALL.y > 36.0 * 3.4);

/// True once for each press.
fn pressed(talk: &Response) -> bool {
    talk.drag_started()
}

/// True when the user no longer holds the mouse button on our window. Nobody tells us about a
/// "let go" outside the window, so leaving it counts too. Otherwise the microphone stays on.
fn let_go(p: &PointerState) -> bool {
    !p.primary_down() || !p.has_pointer()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    #[test]
    fn the_microphone_stops_when_the_button_is_let_go_or_the_mouse_leaves() {
        let press = |pressed| Event::PointerButton { pos: pos2(5.0, 5.0), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let after = |last: Option<Event>| {
            let ctx = Context::default();
            let mut gone = false;
            for events in [vec![Event::PointerMoved(pos2(5.0, 5.0)), press(true)], last.into_iter().collect()] {
                let mut out = ctx.run_ui(RawInput { events, ..Default::default() }, |ui| gone = ui.input(|i| let_go(&i.pointer)));
                out.textures_delta.clear();
            }
            gone
        };
        assert!(!after(None), "still held");
        assert!(after(Some(press(false))));
        // Windows does not tell us about a "let go" outside the window.
        assert!(after(Some(Event::PointerGone)));
    }

    #[test]
    fn one_long_press_starts_the_microphone_once() {
        let ctx = Context::default();
        let at = pos2(20.0, 20.0);
        let press = Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        let mut starts = vec![];
        for events in [vec![Event::PointerMoved(at)], vec![], vec![press], vec![], vec![]] {
            let mut out = ctx.run_ui(RawInput { events, ..Default::default() }, |ui| {
                let talk = ui.put(Rect::from_min_size(pos2(0.0, 0.0), vec2(58.0, 34.0)), Button::new("Talk").sense(Sense::drag()));
                starts.push(pressed(&talk));
            });
            out.textures_delta.clear();
        }
        assert_eq!(starts, [false, false, true, false, false]);
    }
}
