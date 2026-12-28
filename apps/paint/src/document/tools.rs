use super::{HEIGHT, Layer, WIDTH, over, rgba};

pub(crate) type Point = (usize, usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Brush,
    Eraser,
    Line,
    Rect,
    Oval,
    Fill,
    Picker,
}

impl Tool {
    pub(crate) fn shape(self) -> bool {
        matches!(self, Self::Line | Self::Rect | Self::Oval)
    }
}

/// A solid brush over a uniform background produces a narrow fringe of
/// intermediate colors. Only close that fringe on the flooded side. Never
/// enqueue a blended pixel, which would let a fill escape a narrow stroke.
fn fringe(old: u32, target: u32, fill: u32) -> bool {
    if old == fill || old == target || old >> 24 == 0 {
        return false;
    }
    if target >> 24 == 0 {
        return old & 0x00ff_ffff == fill & 0x00ff_ffff;
    }
    if target >> 24 != 255 || old >> 24 != 255 {
        return false;
    }
    let base = target.to_le_bytes().map(i32::from);
    let mid = old.to_le_bytes().map(i32::from);
    let ink = fill.to_le_bytes().map(i32::from);
    let delta = |i: usize| ink[i] - base[i];
    let best = (0..3).max_by_key(|&i| delta(i).abs()).unwrap();
    let span = delta(best);
    let progress = mid[best] - base[best];
    // Restrict replacement to colors on the line between the two known
    // colors, allowing two units for the brush's integer rounding.
    span.abs() >= 4
        && progress * span >= 0
        && progress.abs() <= span.abs()
        && (0..3).all(|i| ((mid[i] - base[i]) * span - delta(i) * progress).abs() <= span.abs() * 2)
}

impl Layer {
    pub(crate) fn draw(&mut self, tool: Tool, start: Point, end: Point, r: usize, color: [u8; 3]) {
        if start.0 >= WIDTH || start.1 >= HEIGHT || end.0 >= WIDTH || end.1 >= HEIGHT {
            return;
        }
        let r = r.clamp(1, 32);
        match tool {
            Tool::Fill => self.flood(start, rgba(color, 255)),
            Tool::Picker => {}
            Tool::Rect => {
                let x = (start.0, end.1);
                let y = (end.0, start.1);
                for (a, b) in [(start, x), (x, end), (end, y), (y, start)] {
                    self.line(a, b, r, color, false);
                }
            }
            Tool::Oval => {
                let a = start.0.abs_diff(end.0) as f32 / 2.;
                let b = start.1.abs_diff(end.1) as f32 / 2.;
                if a < 1. || b < 1. {
                    self.line(start, end, r, color, false);
                    return;
                }
                let (cx, cy) = (
                    (start.0 + end.0) as f32 * 0.5,
                    (start.1 + end.1) as f32 * 0.5,
                );
                let mut prev = ((cx + a).round() as usize, cy.round() as usize);
                let steps = (a.max(b) * 2.).clamp(24., 640.) as usize;
                for i in 1..=steps {
                    let (s, c) = (std::f32::consts::TAU * i as f32 / steps as f32).sin_cos();
                    let point = ((cx + a * c).round() as usize, (cy + b * s).round() as usize);
                    self.line(prev, point, r, color, false);
                    prev = point;
                }
            }
            _ => self.line(start, end, r, color, tool == Tool::Eraser),
        }
    }

    fn line(&mut self, a: Point, b: Point, r: usize, color: [u8; 3], erase: bool) {
        self.stroke(a, b, (r, r), color, erase);
    }

    /// Stamp a continuous line with a radius interpolated between contact
    /// samples. Equal radii preserve the original fixed-width brush exactly.
    pub(crate) fn stroke(
        &mut self,
        a: Point,
        b: Point,
        radii: (usize, usize),
        color: [u8; 3],
        erase: bool,
    ) {
        if a.0 >= WIDTH || a.1 >= HEIGHT || b.0 >= WIDTH || b.1 >= HEIGHT {
            return;
        }
        let (from, to) = (radii.0.clamp(1, 32), radii.1.clamp(1, 32));
        let dx = b.0 as i32 - a.0 as i32;
        let dy = b.1 as i32 - a.1 as i32;
        let steps = dx.abs().max(dy.abs());
        for i in 0..=steps {
            let r = if from == to || steps == 0 {
                to
            } else {
                let n = steps as usize;
                ((n - i as usize) * from + i as usize * to + n / 2) / n
            };
            let outer = (2 * r + 1).pow(2);
            let edge = 8 * r;
            let cx = (a.0 as i32 + (i * dx) / steps.max(1)) as usize;
            let cy = (a.1 as i32 + (i * dy) / steps.max(1)) as usize;
            for y in cy.saturating_sub(r)..=(cy + r).min(HEIGHT - 1) {
                for x in cx.saturating_sub(r)..=(cx + r).min(WIDTH - 1) {
                    let distance = 4 * (x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2));
                    let alpha = (outer.saturating_sub(distance).min(edge) * 255 / edge) as u8;
                    if alpha == 0 {
                        continue;
                    }
                    let old = self.get(x, y);
                    let value = if erase {
                        let a = ((old >> 24) * u32::from(255 - alpha) + 127) / 255;
                        if a == 0 {
                            0
                        } else {
                            (old & 0xffffff) | (a << 24)
                        }
                    } else {
                        over(old, rgba(color, alpha), 255)
                    };
                    self.put(x, y, value);
                }
            }
        }
    }

    fn flood(&mut self, (x, y): Point, fill: u32) {
        let target = self.get(x, y);
        if target == fill {
            return;
        }
        // Mark before pushing, so the stack never holds duplicate pixels.
        let mut todo = vec![(y * WIDTH + x) as u32];
        self.put(x, y, fill);
        while let Some(index) = todo.pop() {
            let x = (index as usize) % WIDTH;
            let y = (index as usize) / WIDTH;
            for (nx, ny) in [
                (x.saturating_sub(1), y),
                (x + 1, y),
                (x, y.saturating_sub(1)),
                (x, y + 1),
            ] {
                if nx >= WIDTH || ny >= HEIGHT {
                    continue;
                }
                let old = self.get(nx, ny);
                if old == target {
                    self.put(nx, ny, fill);
                    todo.push((ny * WIDTH + nx) as u32);
                } else if fringe(old, target, fill) {
                    self.put(nx, ny, fill);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corner_brush_erase_fill_and_oval_respect_boundaries() {
        let mut layer = Layer::empty();
        layer.draw(Tool::Brush, (0, 0), (WIDTH - 1, 0), 3, [255, 0, 0]);
        for x in 0..WIDTH {
            assert_eq!(layer.get(x, 0), rgba([255, 0, 0], 255));
        }
        layer.draw(Tool::Eraser, (0, 0), (1, 0), 2, [0; 3]);
        assert_eq!(layer.get(0, 0), 0);
        layer.draw(Tool::Rect, (80, 80), (14, 14), 2, [0, 0, 80]);
        layer.draw(Tool::Fill, (25, 25), (25, 25), 1, [0, 255, 0]);
        assert_eq!(layer.get(30, 30), rgba([0, 255, 0], 255));
        assert_eq!(layer.get(85, 85), 0);
        layer.draw(Tool::Oval, (102, 100), (242, 196), 3, [20, 10, 5]);
        for (x, y) in [(102, 148), (242, 148), (172, 100), (172, 196)] {
            assert_eq!(layer.get(x, y), rgba([20, 10, 5], 255));
        }
        assert_eq!(layer.get(172, 148), 0);
        let before = layer.clone();
        layer.draw(Tool::Line, (0, 0), (usize::MAX, 0), usize::MAX, [42; 3]);
        assert_eq!(layer, before);
    }

    #[test]
    fn fill_closes_antialiasing_only_inside_the_contour() {
        let gold = [255, 189, 44];
        for bg in [0, rgba([35, 53, 84], 255)] {
            let mut l = Layer::empty();
            for y in 0..180 {
                for x in 0..180 {
                    l.put(x, y, bg);
                }
            }
            l.draw(Tool::Oval, (26, 26), (154, 154), 5, gold);
            let before = l.clone();
            l.draw(Tool::Fill, (90, 90), (90, 90), 5, gold);
            for y in 0..180usize {
                for x in 0..180usize {
                    let dist = x.abs_diff(90).pow(2) + y.abs_diff(90).pow(2);
                    if dist <= 64 * 64 {
                        assert_eq!(l.get(x, y), rgba(gold, 255), "{x},{y}");
                    }
                    if dist >= 65 * 65 {
                        assert_eq!(l.get(x, y), before.get(x, y));
                    }
                }
            }
        }
        let mut l = Layer::empty();
        l.draw(Tool::Rect, (6, 6), (50, 50), 1, [12, 80, 121]);
        let before = l.clone();
        l.draw(Tool::Fill, (20, 20), (20, 20), 1, gold);
        assert_eq!(l.get(1, 1), 0);
        assert_eq!(l.get(7, 29), before.get(7, 29));
    }

    #[test]
    fn flood_is_iterative_and_can_cover_the_entire_document() {
        let mut l = Layer::empty();
        l.draw(Tool::Fill, (0, 0), (0, 0), 1, [2; 3]);
        assert_eq!(l.get(WIDTH - 1, HEIGHT - 1), rgba([2; 3], 255));
        let before = l.clone();
        l.draw(Tool::Fill, (50, 15), (50, 15), 1, [2; 3]);
        assert_eq!(l, before);
    }
}
