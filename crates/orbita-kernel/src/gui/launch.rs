//! Early boot artwork. No timer, frame delays, heap or secondary framebuffer.
use orbita_ui::shell::logo::{self, TILE};
use orbita_video::{Color, Framebuffer};

const ART: &[u8; TILE * TILE * 4] = include_bytes!(concat!(env!("OUT_DIR"), "/boot-logo"));

/// Last displayed boot milestone. Only its small planet patch needs restoring.
pub(crate) struct Splash {
    last: usize,
}

/// Clear GOP and show the mark prepared at build time.
pub(crate) fn splash_begin(fb: &mut Framebuffer) -> Splash {
    fb.fill(Color::rgb(ART[2], ART[1], ART[0]));
    let mut row = [Color::BLACK; TILE];
    let (w, h) = (TILE.min(fb.width()), TILE.min(fb.height()));
    let (left, top) = ((fb.width() - w) / 2, (fb.height() - h) / 2);
    for y in 0..h {
        let offset = ((y + (TILE - h) / 2) * TILE + (TILE - w) / 2) * 4;
        for (dst, px) in row[..w].iter_mut().zip(ART[offset..].chunks_exact(4)) {
            *dst = Color::rgb(px[2], px[1], px[0]);
        }
        fb.write_row(left, top + y, &row[..w]);
    }
    planet(fb, 0, true);
    Splash { last: 0 }
}

fn planet(fb: &mut Framebuffer, percent: usize, visible: bool) {
    if fb.width() < TILE || fb.height() < TILE {
        return;
    }
    let (p, radius) = logo::planet(logo::SIZE, logo::progress_angle(percent));
    let (cx, cy) = (TILE as f32 * 0.5 + p.x, TILE as f32 * 0.5 + p.y);
    let (left, top) = ((fb.width() - TILE) / 2, (fb.height() - TILE) / 2);
    let x0 = (cx - radius - 1.) as usize;
    let x1 = ((cx + radius + 2.) as usize).min(TILE);
    let mut row = [Color::BLACK; TILE];
    for y in (cy - radius - 1.) as usize..((cy + radius + 2.) as usize).min(TILE) {
        for x in x0..x1 {
            let i = (y * TILE + x) * 4;
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let alpha = if visible {
                (radius + 0.5 - orbita_ui::math::sqrt(dx * dx + dy * dy)).clamp(0., 1.)
            } else {
                0.
            };
            let mix = |value: u8, target: f32| {
                (value as f32 * (1. - alpha) + 255. * target * alpha + 0.5) as u8
            };
            row[x] = Color::rgb(
                mix(ART[i + 2], logo::PLANET.r),
                mix(ART[i + 1], logo::PLANET.g),
                mix(ART[i], logo::PLANET.b),
            );
        }
        fb.write_row(left + x0, top + y, &row[x0..x1]);
    }
}

impl Splash {
    /// Advance on completed work. Never move backwards for a skipped phase.
    pub(crate) fn advance(&mut self, fb: &mut Framebuffer, percent: usize) {
        let percent = percent.min(100);
        if percent <= self.last {
            return;
        }
        planet(fb, self.last, false);
        planet(fb, percent, true);
        self.last = percent;
        let w = fb.width().min(168);
        let x = (fb.width() - w) / 2;
        let y = fb.height() / 2 + 123;
        if y + 3 > fb.height() {
            return;
        }
        let mut row = [Color::rgb(38, 48, 66); 168];
        row[..w * percent / 100].fill(Color::rgb(112, 228, 255));
        for dy in 0..3 {
            fb.write_row(x, y + dy, &row[..w]);
        }
    }
}
