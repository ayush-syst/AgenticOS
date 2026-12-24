//! The mascot: a small round creature with a lamp. The lamp's colour tells what is going on.
use egui::epaint::{CubicBezierShape, PathStroke};
use egui::{Color32, Painter, Pos2, Shape, Stroke, Vec2, vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mood {
    Idle,
    Listening,
    Working,
    /// Needs an answer from the user.
    Asking,
    Happy,
    Sad,
    Offline,
}

impl Mood {
    pub fn lamp(self) -> Color32 {
        match self {
            Mood::Idle => Color32::from_rgb(0x8f, 0xe3, 0xc4),
            Mood::Listening => Color32::from_rgb(0xff, 0x6f, 0x91),
            Mood::Working => Color32::from_rgb(0x5a, 0xb4, 0xff),
            Mood::Asking => Color32::from_rgb(0xff, 0xb8, 0x2e),
            Mood::Happy => Color32::from_rgb(0x57, 0xd9, 0x8a),
            Mood::Sad => Color32::from_rgb(0xe8, 0x5d, 0x4a),
            Mood::Offline => Color32::from_gray(0x9a),
        }
    }

    pub fn moves(self) -> bool {
        matches!(self, Mood::Working | Mood::Listening | Mood::Asking)
    }
}

const BODY: Color32 = Color32::from_rgb(0x2b, 0x5d, 0x8c);
const BELLY: Color32 = Color32::from_rgb(0x3b, 0x76, 0xab);
const INK: Color32 = Color32::from_rgb(0x12, 0x25, 0x3a);

/// `r` is the radius of the body, `t` the time in seconds, `look` where the eyes point.
pub fn draw(p: &Painter, at: Pos2, r: f32, mood: Mood, t: f64, look: Vec2) {
    let wave = |speed: f64| ((t * speed) % 1.0) as f32;
    let hop = if mood.moves() { (wave(0.9) * TAU).sin() * r * 0.04 } else { 0.0 };
    let c = at + vec2(0.0, hop);
    // egui's own ellipse shows corners when it is large.
    let oval = |center: Pos2, size: Vec2, color: Color32| {
        let points = (0..72).map(|n| center + size * Vec2::angled(n as f32 * std::f32::consts::TAU / 72.0));
        p.add(Shape::convex_polygon(points.collect(), color, Stroke::NONE))
    };

    oval(at + vec2(0.0, r * 1.06), vec2(r * 0.75, r * 0.12), Color32::from_black_alpha(45));
    for side in [-1.0, 1.0] {
        oval(at + vec2(side * r * 0.42, r * 0.96), vec2(r * 0.26, r * 0.15), INK); // feet
        oval(c + vec2(side * r * 0.98, r * 0.18), vec2(r * 0.16, r * 0.28), BODY); // arms
    }

    // The lamp on its stalk.
    let lamp = c + vec2(r * 0.12, -r * 1.42);
    let stalk = [c + vec2(0.0, -r * 0.9), c + vec2(-r * 0.1, -r * 1.1), c + vec2(r * 0.12, -r * 1.2), lamp];
    p.add(CubicBezierShape::from_points_stroke(stalk, false, Color32::TRANSPARENT, PathStroke::new(r * 0.07, INK)));
    let glow = if mood.moves() { 0.75 + 0.25 * (wave(1.1) * TAU).sin() } else { 0.6 };
    for (size, strength) in [(0.42, 0.16), (0.31, 0.28)] {
        p.circle_filled(lamp, r * size * (0.8 + glow * 0.3), mood.lamp().gamma_multiply(strength));
    }
    p.circle_filled(lamp, r * 0.19, mood.lamp());
    p.circle_filled(lamp + vec2(-r * 0.06, -r * 0.06), r * 0.055, Color32::from_white_alpha(200));

    oval(c, vec2(r, r * 0.96), BODY);
    oval(c + vec2(0.0, r * 0.3), vec2(r * 0.72, r * 0.58), BELLY);
    oval(c + vec2(-r * 0.42, -r * 0.6), vec2(r * 0.22, r * 0.11), Color32::from_white_alpha(46));

    let shut = mood == Mood::Offline || (t % 4.3) < 0.13;
    for side in [-1.0, 1.0] {
        let eye = c + vec2(side * r * 0.34, -r * 0.18);
        if shut {
            p.line_segment([eye - vec2(r * 0.16, 0.0), eye + vec2(r * 0.16, 0.0)], Stroke::new(r * 0.07, Color32::WHITE));
        } else {
            oval(eye, vec2(r * 0.2, r * 0.25), Color32::WHITE);
            let far = if look.length() > 1.0 { look.normalized() * r * 0.07 } else { Vec2::ZERO };
            p.circle_filled(eye + far, r * 0.115, INK);
            p.circle_filled(eye + far + vec2(-r * 0.035, -r * 0.045), r * 0.035, Color32::WHITE);
        }
    }

    let mouth = c + vec2(0.0, r * 0.2);
    let bend = match mood {
        Mood::Happy => 0.22,
        Mood::Sad => -0.14,
        Mood::Offline | Mood::Working => 0.03,
        _ => 0.12,
    } * r;
    let half = r * 0.2;
    if mood == Mood::Asking || mood == Mood::Listening {
        oval(mouth + vec2(0.0, r * 0.05), vec2(r * 0.09, r * 0.11), INK);
    } else {
        let curve = [mouth + vec2(-half, 0.0), mouth + vec2(-half * 0.5, bend), mouth + vec2(half * 0.5, bend), mouth + vec2(half, 0.0)];
        p.add(CubicBezierShape::from_points_stroke(curve, false, Color32::TRANSPARENT, PathStroke::new(r * 0.06, Color32::WHITE)));
    }
}
