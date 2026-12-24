//! Pictures and letters straight into the memory of the screen.
use font8x8::legacy::BASIC_LEGACY;

pub struct Screen<'a> {
    pub dots: &'a mut [u32],
    pub width: usize,
    pub height: usize,
    /// So many dots from one line to the next.
    pub line: usize,
    /// Red is in the lowest byte, and not blue.
    pub red_first: bool,
}

/// Red, green and blue.
pub type Color = [u8; 3];

impl Screen<'_> {
    /// Paints all dots of this area for which `inside` says yes.
    fn paint(&mut self, [x, y, width, height]: [usize; 4], color: Color, inside: impl Fn(usize, usize) -> bool) {
        let [r, g, b] = color.map(u32::from);
        let color = if self.red_first { b << 16 | g << 8 | r } else { r << 16 | g << 8 | b };
        let right = (x + width).min(self.width);
        for down in y..(y + height).min(self.height) {
            let Some(line) = self.dots.get_mut(down * self.line..) else { return };
            for (across, dot) in line.iter_mut().enumerate().take(right).skip(x) {
                if inside(across, down) {
                    *dot = color;
                }
            }
        }
    }

    pub fn fill(&mut self, color: Color) {
        self.paint([0, 0, self.width, self.height], color, |_, _| true);
    }

    /// `x`, `y`, width and height.
    pub fn area(&mut self, area: [usize; 4], color: Color) {
        self.paint(area, color, |_, _| true);
    }

    /// `wide` and `high` are from the middle to the edge.
    pub fn oval(&mut self, (x, y): (usize, usize), (wide, high): (usize, usize), color: Color) {
        let (w, h) = (wide.max(1).pow(2), high.max(1).pow(2));
        self.paint([x.saturating_sub(wide), y.saturating_sub(high), 2 * wide + 1, 2 * high + 1], color, |across, down| {
            across.abs_diff(x).pow(2) * h + down.abs_diff(y).pow(2) * w <= w * h
        });
    }

    /// Letters of 8 by 8 dots, each `size` times larger. It goes on in the next line at the edge.
    pub fn text(&mut self, (x, y): (usize, usize), size: usize, color: Color, text: &str) {
        let (mut across, mut down) = (x, y);
        for c in text.chars() {
            if c == '\n' || across + 8 * size > self.width {
                (across, down) = (x, down + 10 * size);
            }
            if c == '\n' {
                continue;
            }
            let shape = BASIC_LEGACY.get(c as usize).unwrap_or(&BASIC_LEGACY[b'?' as usize]);
            let (left, top) = (across, down);
            self.paint([left, top, 8 * size, 8 * size], color, |a, d| shape[(d - top) / size] >> ((a - left) / size) & 1 == 1);
            across += 8 * size;
        }
    }

    /// The mascot. `(x, y)` is its middle, and `size` the half of its height.
    pub fn mascot(&mut self, (x, y): (usize, usize), size: usize) {
        let part = |n: usize| size * n / 100;
        self.oval((x, y + part(20)), (part(70), part(72)), [43, 94, 140]);
        self.oval((x, y + part(38)), (part(50), part(48)), [59, 120, 170]);
        self.oval((x, y.saturating_sub(part(78))), (part(14), part(14)), [90, 220, 140]);
        for eye in [x.saturating_sub(part(24)), x + part(24)] {
            self.oval((eye, y), (part(14), part(18)), [255, 255, 255]);
            self.oval((eye, y), (part(7), part(9)), [20, 36, 58]);
        }
        self.oval((x, y + part(40)), (part(14), part(6)), [255, 255, 255]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_paints_inside_the_screen_and_nowhere_else() {
        let mut dots = [0; 70 * 40];
        let mut s = Screen { dots: &mut dots, width: 64, height: 40, line: 70, red_first: false };
        s.fill([1, 2, 3]);
        s.oval((60, 2), (20, 20), [9, 9, 9]);
        s.text((50, 30), 1, [255, 0, 0], "Hi there\nyou \u{1F600}");
        s.mascot((5, 5), 100);
        assert!(dots.chunks(70).all(|line| line[64..] == [0; 6] && line[..64].iter().all(|d| *d != 0)));
        let mut dots = [0; 8 * 8];
        let mut s = Screen { dots: &mut dots, width: 8, height: 8, line: 8, red_first: true };
        s.text((0, 0), 1, [255, 0, 1], "I");
        assert_eq!(dots[3], 0x1_00FF, "red is first here");
        assert_eq!(dots[0], 0);
    }
}
