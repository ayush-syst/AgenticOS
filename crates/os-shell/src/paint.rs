//! Draws egui's triangles into memory. So the appliance needs no graphics driver.
use egui::epaint::{Primitive, Vertex};
use egui::{ClippedPrimitive, Color32, ImageData, Pos2, TextureId, TexturesDelta};
use std::collections::HashMap;

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Color32>,
    textures: HashMap<TextureId, Texture>,
}

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}

impl Texture {
    /// The nearest dot. Letters sit on whole pixels, so nothing smoother is needed.
    fn at(&self, u: f32, v: f32) -> Color32 {
        let [w, h] = self.size;
        let x = ((u * w as f32) as usize).min(w - 1);
        let y = ((v * h as f32) as usize).min(h - 1);
        self.pixels[y * w + x]
    }
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Canvas {
        Canvas { width, height, pixels: vec![Color32::BLACK; width * height], textures: HashMap::new() }
    }

    /// Call before `draw`, with what egui changed in its letters and pictures.
    pub fn take_textures(&mut self, delta: &mut TexturesDelta) {
        for (id, change) in delta.set.iter().flat_map(|(id, all)| all.iter().map(move |c| (id, c))) {
            let ImageData::Color(image) = &change.image;
            let Some([x, y]) = change.pos else {
                self.textures.insert(*id, Texture { size: image.resolution(), pixels: image.pixels().to_vec() });
                continue;
            };
            let Some(t) = self.textures.get_mut(id) else { continue };
            for (n, row) in image.pixels().chunks_exact(image.resolution()[0]).enumerate() {
                let start = (y + n) * t.size[0] + x;
                t.pixels[start..start + row.len()].copy_from_slice(row);
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
        delta.clear();
    }

    /// `scale` is the number of pixels for one of egui's points.
    pub fn draw(&mut self, parts: &[ClippedPrimitive], scale: f32) {
        for part in parts {
            let Primitive::Mesh(mesh) = &part.primitive else { continue };
            let Some(texture) = self.textures.remove(&mesh.texture_id) else { continue };
            let edge = |v: f32, max: usize| ((v * scale).round().max(0.0) as usize).min(max);
            let clip = Clip {
                left: edge(part.clip_rect.left(), self.width),
                right: edge(part.clip_rect.right(), self.width),
                top: edge(part.clip_rect.top(), self.height),
                bottom: edge(part.clip_rect.bottom(), self.height),
            };
            for t in mesh.indices.as_chunks::<3>().0 {
                self.triangle(t.map(|i| scaled(&mesh.vertices[i as usize], scale)), &clip, &texture);
            }
            self.textures.insert(mesh.texture_id, texture);
        }
    }

    /// Goes through the rows. A pixel belongs to the triangle that holds its middle, so two
    /// triangles with a shared side never draw a pixel twice and leave no gap.
    fn triangle(&mut self, v: [Vertex; 3], clip: &Clip, texture: &Texture) {
        let [a, b, c] = &v;
        let area = (b.pos - a.pos).x * (c.pos - a.pos).y - (b.pos - a.pos).y * (c.pos - a.pos).x;
        if area == 0.0 || !area.is_finite() {
            return;
        }
        let plain = (a.color == b.color && b.color == c.color && a.uv == b.uv && b.uv == c.uv).then(|| times(a.color, texture.at(a.uv.x, a.uv.y)));
        let (top, bottom) = v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.pos.y), hi.max(p.pos.y)));
        for y in first_middle(top).max(clip.top)..first_middle(bottom).min(clip.bottom) {
            let middle = y as f32 + 0.5;
            let (mut from, mut to) = (f32::MAX, f32::MIN);
            for (p, q) in [(a.pos, b.pos), (b.pos, c.pos), (c.pos, a.pos)] {
                // Always from top to bottom, so a shared side gives the same number twice.
                let (p, q) = if p.y <= q.y { (p, q) } else { (q, p) };
                if p.y <= middle && middle < q.y {
                    let x = p.x + (q.x - p.x) * ((middle - p.y) / (q.y - p.y));
                    (from, to) = (from.min(x), to.max(x));
                }
            }
            let (from, to) = (first_middle(from).max(clip.left), first_middle(to).min(clip.right));
            if from >= to {
                continue;
            }
            let row = &mut self.pixels[y * self.width + from..y * self.width + to];
            match plain {
                Some(Color32::TRANSPARENT) => {}
                Some(color) if color.a() == 255 => row.fill(color),
                Some(color) => row.iter_mut().for_each(|p| *p = over(color, *p)),
                None => {
                    for (n, p) in row.iter_mut().enumerate() {
                        let at = Pos2::new((from + n) as f32 + 0.5, middle);
                        // How much each corner counts here.
                        let wb = ((at - a.pos).x * (c.pos - a.pos).y - (at - a.pos).y * (c.pos - a.pos).x) / area;
                        let wc = ((b.pos - a.pos).x * (at - a.pos).y - (b.pos - a.pos).y * (at - a.pos).x) / area;
                        let mix = |f: fn(&Vertex) -> f32| f(a) + (f(b) - f(a)) * wb + (f(c) - f(a)) * wc;
                        let texel = texture.at(mix(|v| v.uv.x), mix(|v| v.uv.y));
                        if texel == Color32::TRANSPARENT {
                            continue;
                        }
                        let color = if a.color == b.color && b.color == c.color {
                            a.color
                        } else {
                            let part = |v: f32| (v + 0.5) as u8;
                            Color32::from_rgba_premultiplied(
                                part(mix(|v| v.color.r().into())),
                                part(mix(|v| v.color.g().into())),
                                part(mix(|v| v.color.b().into())),
                                part(mix(|v| v.color.a().into())),
                            )
                        };
                        *p = over(times(color, texel), *p);
                    }
                }
            }
        }
    }
}

/// Pixels, with the right and the bottom one left out.
struct Clip {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

fn scaled(v: &Vertex, scale: f32) -> Vertex {
    Vertex { pos: (v.pos.to_vec2() * scale).to_pos2(), ..*v }
}

/// The first pixel whose middle is at `v` or after it.
fn first_middle(v: f32) -> usize {
    (v - 0.5).ceil().max(0.0) as usize
}

fn part(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32 + 127) / 255) as u8
}

fn times(a: Color32, b: Color32) -> Color32 {
    let ([r, g, b_, a_], [r2, g2, b2, a2]) = (a.to_array(), b.to_array());
    Color32::from_rgba_premultiplied(part(r, r2), part(g, g2), part(b_, b2), part(a_, a2))
}

/// Puts a half-clear colour on top of another one.
fn over(top: Color32, below: Color32) -> Color32 {
    let rest = 255 - top.a();
    let mix = |t: u8, b: u8| t.saturating_add(part(b, rest));
    Color32::from_rgb(mix(top.r(), below.r()), mix(top.g(), below.g()), mix(top.b(), below.b()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Mesh;
    use egui::{Context, RawInput, Rect, pos2, vec2};

    const FONT: TextureId = TextureId::Managed(0);

    fn canvas(w: usize, h: usize) -> Canvas {
        let mut c = Canvas::new(w, h);
        c.textures.insert(FONT, Texture { size: [1, 1], pixels: vec![Color32::WHITE] });
        c
    }

    fn part_of(mesh: Mesh, clip: Rect) -> ClippedPrimitive {
        ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }
    }

    #[test]
    fn two_triangles_of_a_square_meet_without_gap_or_overlap() {
        let mut c = canvas(20, 20);
        let mut m = Mesh::default();
        let half = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        m.add_colored_rect(Rect::from_min_size(pos2(2.0, 3.0), vec2(10.0, 9.0)), half);
        c.draw(&[part_of(m, Rect::EVERYTHING)], 1.0);
        let once = over(half, Color32::BLACK);
        for y in 0..20 {
            for x in 0..20 {
                let inside = (2..12).contains(&x) && (3..12).contains(&y);
                assert_eq!(c.pixels[y * 20 + x], if inside { once } else { Color32::BLACK }, "{x},{y}");
            }
        }
    }

    #[test]
    fn nothing_is_drawn_outside_the_clip_or_the_screen() {
        let mut c = canvas(10, 10);
        let mut m = Mesh::default();
        m.add_colored_rect(Rect::from_min_max(pos2(-50.0, -50.0), pos2(500.0, 500.0)), Color32::RED);
        m.add_colored_rect(Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(5.0, f32::INFINITY)), Color32::RED);
        c.draw(&[part_of(m, Rect::from_min_max(pos2(2.0, 2.0), pos2(4.0, 5.0)))], 1.0);
        assert_eq!(c.pixels.iter().filter(|p| **p == Color32::RED).count(), 6);
    }

    #[test]
    fn a_scale_of_two_makes_everything_twice_as_large() {
        let mut c = canvas(10, 10);
        let mut m = Mesh::default();
        m.add_colored_rect(Rect::from_min_size(pos2(1.0, 1.0), vec2(2.0, 2.0)), Color32::GREEN);
        c.draw(&[part_of(m, Rect::EVERYTHING)], 2.0);
        assert_eq!(c.pixels.iter().filter(|p| **p == Color32::GREEN).count(), 16);
    }

    #[test]
    fn real_letters_show_up() {
        let ctx = Context::default();
        let mut c = Canvas::new(200, 40);
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 40.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| drop(ui.label("Hello")));
        c.take_textures(&mut out.textures_delta);
        c.draw(&ctx.tessellate(out.shapes, out.pixels_per_point), 1.0);
        let lit = c.pixels.iter().filter(|p| p.r() > 60).count();
        assert!((40..1500).contains(&lit), "{lit} dots");
    }
}
