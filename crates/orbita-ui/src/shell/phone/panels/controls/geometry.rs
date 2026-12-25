//! Fixed hit areas shared by the visible layout and the animated reveal.
use super::*;

pub(super) struct Grid {
    stacked: bool,
    pub upper: Rect,
    pub switches: Rect,
    pub levels: Rect,
    pub buttons: Rect,
    pub shortcuts: Rect,
    pub gap: f32,
}

impl Grid {
    pub fn new(r: Rect, gap: f32, count: usize, buttons: usize, pinned: bool) -> Self {
        if r.w >= 560. && r.w > r.h * 1.35 {
            return Self::wide(r, gap, count, buttons, pinned);
        }
        let gap = gap.min((r.h * 0.021).max(5.));
        let bottom = if pinned {
            (r.h * 0.16).clamp(56., 112.).min(r.h * 0.15)
        } else {
            0.
        };
        let head = if r.h < 440. {
            r.h * 0.18
        } else {
            (r.h * 0.235).clamp(76., 190.)
        };
        let pad = ((r.h - 420.) * 0.08).clamp(0., 34.);
        let middle = (r.h - head - bottom - 3. * gap - pad).max(44.);
        let upper = Rect::new(r.x, r.y + gap * 0.5, r.w, head);
        let w = (r.w - gap) * if count > 2 { 0.515 } else { 0.0 };
        let switches = Rect::new(r.x, upper.bottom() + gap, w, middle);
        let x = if count > 2 {
            switches.right() + gap
        } else {
            r.x
        };
        // Without a pinned application row, the two sliders line up
        // exactly with the switch stack. Keep the last row within thumb
        // reach and make the entire row a hit target, even on small phones.
        if !pinned && buttons > 0 && r.w >= buttons as f32 * 58. && middle >= 162. {
            let h = (r.w / buttons as f32).clamp(58., 114.).min(middle * 0.28);
            let stack_h = middle - h - gap;
            let switches = Rect::new(switches.x, switches.y, w, stack_h);
            let levels = Rect::new(x, switches.y, r.right() - x, stack_h);
            let buttons = Rect::new(r.x, switches.bottom() + gap, r.w, h);
            return Self {
                stacked: false,
                upper,
                switches,
                levels,
                buttons,
                shortcuts: Rect::default(),
                gap,
            };
        }
        let slots = buttons.div_ceil(2) as f32;
        let button_spacing = gap * 0.70;
        let buttons_h = if middle < 162. || slots < 1. {
            0.
        } else {
            let cell = ((r.right() - x + button_spacing) / 2.)
                .min(middle * 0.235)
                .min(110.);
            (cell.max(44.) * slots).min(middle - 78.)
        };
        let levels = Rect::new(x, switches.y, r.right() - x, middle - buttons_h);
        let buttons = Rect::new(x, levels.bottom(), levels.w, buttons_h);
        let shortcuts = Rect::new(r.x, switches.bottom() + gap * 1.5, r.w, bottom);
        Self {
            stacked: false,
            upper,
            switches,
            levels,
            buttons,
            shortcuts,
            gap,
        }
    }
    // In landscape, two full rows of hero cards occupy the first column.
    // The switches scroll independently when all optional actions are enabled.
    fn wide(r: Rect, gap: f32, count: usize, buttons: usize, pinned: bool) -> Self {
        let gap = gap.min((r.h * 0.041).max(5.));
        let gap = if pinned {
            gap.min(((r.h - 132.) * 0.5).max(1.))
        } else {
            gap
        };
        let row = if pinned {
            (r.h * 0.215).clamp(44., 88.)
        } else {
            0.
        };
        let height = if pinned { r.h - row - gap } else { r.h };
        let shortcuts = if pinned {
            Rect::new(r.x, r.bottom() - row, r.w, row)
        } else {
            Rect::default()
        };
        let bw = match buttons {
            0 => 0.,
            1 | 2 => (r.w * 0.1).clamp(50., 100.),
            _ => (r.w * 0.21).clamp(96., 196.),
        };
        let buttons = Rect::new(r.right() - bw, r.y, bw, height);
        let right = buttons.x - if bw > 0. { gap } else { 0. };
        let lw = (r.w * 0.215).clamp(114., 225.);
        let levels = Rect::new(right - lw, r.y, lw, height);
        let space = levels.x - gap - r.x;
        let w = if count > 2 {
            (space - gap) * 0.49
        } else {
            space
        };
        let upper = Rect::new(r.x, r.y, w, height);
        let switches = if count > 2 {
            Rect::new(upper.right() + gap, r.y, space - w - gap, height)
        } else {
            Rect::default()
        };
        Self {
            stacked: true,
            upper,
            switches,
            levels,
            buttons,
            shortcuts,
            gap,
        }
    }

    pub fn hero(&self, count: usize, i: usize) -> Rect {
        if !self.stacked {
            return Self::cell(self.upper, self.gap, count, i);
        }
        let step = (self.upper.h + self.gap) / count as f32;
        Rect::new(
            self.upper.x,
            self.upper.y + step * i as f32,
            self.upper.w,
            step - self.gap,
        )
    }

    pub fn cell(r: Rect, gap: f32, count: usize, i: usize) -> Rect {
        let span = (r.w + gap) / count as f32;
        Rect::new(r.x + span * i as f32, r.y, span - gap, r.h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotated_phone_keeps_every_control_inside_its_own_column() {
        for (w, h) in [
            (568., 140.),
            (625., 205.),
            (812., 243.),
            (976., 322.),
            (1184., 546.),
        ] {
            let area = Rect::new(32., 104., w, h);
            for count in 1..=9 {
                for buttons in 0..=4 {
                    for pinned in [false, true] {
                        let grid = Grid::new(area, 22., count, buttons, pinned);
                        let mut boxes = alloc::vec::Vec::new();
                        for i in 0..count.min(2) {
                            boxes.push(grid.hero(count.min(2), i));
                        }
                        if count > 2 {
                            boxes.push(grid.switches);
                        }
                        if buttons > 0 {
                            boxes.push(grid.buttons);
                        }
                        if pinned {
                            boxes.push(grid.shortcuts);
                        }
                        for i in 0..2 {
                            boxes.push(Grid::cell(grid.levels, grid.gap * 0.55, 2, i));
                        }
                        for (i, b) in boxes.iter().enumerate() {
                            assert!(b.h >= 44. && b.w >= 44.);
                            assert!(b.x >= area.x && b.y >= area.y);
                            assert!(b.right() <= area.right() + 0.01);
                            assert!(b.bottom() <= area.bottom() + 0.01);
                            for other in &boxes[..i] {
                                assert!(other.intersect(b).is_empty());
                            }
                        }
                    }
                }
            }
        }
    }
}
