//! Thin lens with an undistorted center. Only the curved edge moves the
//! sampling point. Reconstructing the normal from a rounded rectangle keeps
//! the glass circular on buttons and independent of aspect ratio on docks.
use super::{
    Destination, Instance, Px, Rect, backdrop_color, clip_coverage, coverage, math, pack, unpack,
};
use alloc::vec::Vec;

#[inline]
pub(super) fn tint(i: &Instance, y: f32) -> Px {
    let t = ((y - i.rect[1]) / i.rect[3]).clamp(0., 1.);
    Px::premul(i.color1).mix(Px::premul(i.color2), t)
}

#[inline]
pub(super) fn sample(
    i: &Instance,
    x: f32,
    y: f32,
    tint: Px,
    background: &(impl Fn(f32, f32) -> Px + ?Sized),
) -> Px {
    let hx = i.rect[2] * 0.5;
    let hy = i.rect[3] * 0.5;
    let dx = x - (i.rect[0] + hx);
    let dy = y - (i.rect[1] + hy);
    let r = i.radii[0];
    let qx = dx.abs() - hx + r;
    let qy = dy.abs() - hy + r;
    let ax = qx.max(0.);
    let ay = qy.max(0.);
    let round = if ax == 0. || ay == 0. {
        ax + ay
    } else {
        math::sqrt(ax * ax + ay * ay)
    };
    // L2 with a smooth fourth-order correction. The core stays straight
    // and circular controls have zero correction.
    let product = if round > 0. {
        (ax * ay) / (round * round)
    } else {
        0.
    };
    let bend = i.grad0[3] * product;
    let distance = round * (1. - bend * product) + qx.max(qy).min(0.) - r;
    let mask = coverage(distance) * i.color0[3];
    if mask <= 0. {
        return Px::default();
    }
    let edge = (1. + distance * i.extra[3]).clamp(0., 1.);
    if edge <= 0. {
        return tint
            .over(backdrop_color(background(x, y), i.extra[1], 1.))
            .scale(mask);
    }
    let (nx, ny) = if round > 0. {
        let slope = 1. + 3. * bend * product;
        let vx = ax * slope - 2. * bend * ay;
        let vy = ay * slope - 2. * bend * ax;
        let length = if bend > 0. {
            math::sqrt(vx * vx + vy * vy)
        } else {
            round
        };
        (vx / length, vy / length)
    } else if qx > qy {
        (1., 0.)
    } else {
        (0., 1.)
    };
    let nx = nx.copysign(dx);
    let ny = ny.copysign(dy);
    let curve = edge * edge;
    let shift = curve * (2.2 - 1.2 * curve) * i.extra[2];
    let body = backdrop_color(background(x - nx * shift, y - ny * shift), i.extra[1], 1.);
    let strength = i.params[2];
    let glass = tint.scale(1. - 0.19 * curve * strength).over(body);
    // Light catches two opposing arcs. Its broad reflection follows the
    // local normal while the narrow glint also varies along a flat side.
    let lx = i.grad0[0];
    let ly = i.grad0[1];
    let light = lx * nx + ly * ny;
    let along = (dx / hx * lx + dy / hy * ly) * 0.705;
    let spec = (light * 0.64 + along * 0.36).clamp(-1., 1.);
    let square = spec * spec;
    let sixth = square * square * square;
    let rim = (1.35 + distance * i.params[1]).clamp(0., 1.);
    let shine = (strength
        * (1. + 0.24 * i.grad0[2])
        * (rim * (0.045 + 0.16 * square + 0.66 * sixth)
            + curve * (0.018 + 0.10 * square + 0.046 * spec)))
        .min(0.96);
    let shade = strength * (0.17 * curve * (1. - curve) + 0.064 * curve * (1. - square));
    let gain = 1. - shine - shade;
    Px {
        r: glass.r * gain + shine * 0.97,
        g: glass.g * gain + shine * 0.99,
        b: glass.b * gain + shine,
        a: 1.,
    }
    .scale(mask)
}

// Tint is constant down the scanline. Fast central spans skip SDF and clip
// math entirely. Sides and partially covered pixels use the reference sampler.
pub(super) fn draw(
    i: &Instance,
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    background: &(impl Fn(f32, f32) -> Px + ?Sized),
) {
    raster(i, area, target, stride, background, None, None);
}

fn raster(
    i: &Instance,
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    background: &(impl Fn(f32, f32) -> Px + ?Sized),
    mut save: Option<&mut Vec<u32>>,
    patch: Option<&Patch>,
) {
    let x0 = area.x as usize;
    let x1 = area.right() as usize;
    let inset = (1. / i.extra[3]).max(i.radii[0]).max(1.) + 1.;
    let l = (i.rect[0] + inset).max(i.clip[0] + i.extra[0] + 1.);
    let r = (i.rect[0] + i.rect[2] - inset).min(i.clip[2] - i.extra[0] - 1.);
    let top = (i.rect[1] + inset).max(i.clip[1] + i.extra[0] + 1.);
    let bottom = (i.rect[1] + i.rect[3] - inset).min(i.clip[3] - i.extra[0] - 1.);
    for y in area.y as usize..area.bottom() as usize {
        let py = y as f32 + 0.5;
        let color = tint(i, py);
        let row = &mut target[y * stride + x0..y * stride + x1];
        let saved = patch.map(|p| (y - p.y) * p.w + (x0 - p.x));
        for (x, dst) in (x0..x1).zip(row) {
            if let (Some(p), Some(offset)) = (patch, saved) {
                let pixel = p.pixels[offset + (x - x0)];
                if pixel != 0 {
                    *dst = pixel;
                    continue;
                }
            }
            let px = x as f32 + 0.5;
            let src = if px >= l && px < r && py >= top && py < bottom {
                color
                    .over(backdrop_color(background(px, py), i.extra[1], 1.))
                    .scale(i.color0[3])
            } else {
                let clip = clip_coverage(i, px, py);
                if clip <= 0. {
                    if let Some(data) = &mut save {
                        data.push(0);
                    }
                    continue;
                }
                sample(i, px, py, color, background).scale(clip)
            };
            let opaque = if src.a == 1. { pack(src) } else { 0 };
            if let Some(data) = &mut save {
                data.push(opaque);
            }
            if opaque != 0 {
                *dst = opaque;
            } else if src.a > 0.0005 {
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

// Per worker, independent of the target stride. A zero marker requires
// compositing against the live destination (anti-aliased corners). No window
// contents or underlying label can be copied from one frame into another.
const LIMIT: usize = 512 * 1024;
const SLOTS: usize = 64;
struct Patch {
    key: Instance,
    age: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    pixels: Vec<u32>,
}

#[derive(Default)]
pub(super) struct Cache {
    generation: usize,
    age: usize,
    patches: Vec<Patch>,
    allocated: usize,
}

impl Cache {
    pub(super) fn paint(
        &mut self,
        generation: usize,
        i: &Instance,
        area: Rect,
        target: &mut (impl Destination + ?Sized),
        stride: usize,
        background: &impl Fn(f32, f32) -> Px,
    ) {
        let x = area.x as usize;
        let y = area.y as usize;
        let w = (area.right() as usize).saturating_sub(x);
        let h = (area.bottom() as usize).saturating_sub(y);
        let count = w.saturating_mul(h);
        if i.color0[3] != 1. || generation == 0 || !(256..=LIMIT).contains(&count) {
            return draw(i, area, target, stride, background);
        }
        if self.generation != generation {
            self.generation = generation;
            self.allocated = 0;
            self.patches.clear();
        }
        self.age = self.age.wrapping_add(1);
        if let Some(index) = self.patches.iter().position(|p| p.key == *i) {
            let mut p = self.patches.swap_remove(index);
            p.age = self.age;
            if p.x <= x
                && p.y <= y
                && x + w <= p.x + p.w
                && y + h <= p.y + p.h
                && !p.pixels.is_empty()
            {
                raster(i, area, target, stride, background, None, Some(&p));
                self.patches.push(p);
                return;
            }
            // A small repaint must not evict a more valuable large patch.
            if count < p.pixels.len() {
                self.patches.push(p);
                return draw(i, area, target, stride, background);
            }
            self.allocated -= p.pixels.capacity();
            p.pixels.clear();
            let requested = p.pixels.capacity().max(count);
            while self.allocated + requested > LIMIT {
                if !self.evict() {
                    return draw(i, area, target, stride, background);
                }
            }
            if p.pixels.try_reserve_exact(count).is_err()
                || self.allocated + p.pixels.capacity() > LIMIT
            {
                return draw(i, area, target, stride, background);
            }
            p.x = x;
            p.y = y;
            p.w = w;
            p.h = h;
            raster(
                i,
                area,
                target,
                stride,
                background,
                Some(&mut p.pixels),
                None,
            );
            self.allocated += p.pixels.capacity();
            self.patches.push(p);
            return;
        }
        // Only remember the key of a moving lens. Allocate pixels after
        // seeing the same geometry, tint and clipping a second time.
        if self.patches.len() >= SLOTS {
            self.evict();
        }
        if self.patches.try_reserve(1).is_ok() {
            self.patches.push(Patch {
                key: *i,
                age: self.age,
                x,
                y,
                w,
                h,
                pixels: Vec::new(),
            });
        }
        draw(i, area, target, stride, background);
    }
    fn evict(&mut self) -> bool {
        let Some((index, _)) = self
            .patches
            .iter()
            .enumerate()
            .max_by_key(|(_, p)| self.age.wrapping_sub(p.age))
        else {
            return false;
        };
        self.allocated -= self.patches.swap_remove(index).pixels.capacity();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color,
        gfx::{Paint, Painter},
    };
    fn source(x: f32, y: f32) -> Px {
        Px {
            r: x / 128.,
            g: y / 128.,
            b: 0.42,
            a: 1.,
        }
    }
    fn lens(p: &mut Painter, x: f32) {
        p.lens(
            Rect::new(x, 7., 54., 76.),
            12.,
            [Color::BLACK.fade(0.4), Color::WHITE.fade(0.25)],
            0.85,
        );
    }
    #[test]
    fn separated_icons_and_their_glyphs_share_one_capture_and_refraction_stays_inside() {
        let mut p = Painter::new();
        p.begin_frame(128, 96, 1., Color::BLACK);
        lens(&mut p, 2.);
        p.rect(
            Rect::new(20., 30., 20., 20.),
            2.,
            Paint::Solid(Color::WHITE),
        );
        lens(&mut p, 67.);
        let f = p.end_frame();
        assert_eq!(f.batches.iter().filter(|b| b.capture != 0).count(), 1);
        let i = &f.instances[0];
        let read = core::cell::Cell::new((0., 0.));
        let bg = |x, y| {
            read.set((x, y));
            source(x, y)
        };
        let pixel = |x, y| sample(i, x, y, tint(i, y), &bg);
        assert_eq!(pixel(2.5, 7.5).a, 0.);
        assert_eq!(pixel(26.5, 36.5).a, 1.);
        assert_eq!(read.get(), (26.5, 36.5));
        pixel(3.5, 40.5);
        assert!(read.get().0 > 6. && read.get().0 < 27.);
        pixel(55.5, 40.5);
        assert!(read.get().0 < 51. && read.get().0 > 27.);
    }
    #[test]
    fn warm_repaint_resamples_edges_not_app_contents_and_respects_generation() {
        let mut p = Painter::new();
        p.begin_frame(128, 96, 1., Color::BLACK);
        lens(&mut p, 3.5);
        let mut i = p.end_frame().instances[0];
        let mut cache = Cache::default();
        for (round, generation, color) in [
            (0, 1, 0xff663344u32),
            (1, 1, 0xff678000),
            (2, 1, 0xff000099),
            (3, 1, 0xffffbbcc),
            (4, 2, 0xffffffff),
            (5, 2, 0xff133666),
        ] {
            let mut actual = alloc::vec![color;131*96];
            let mut expected = actual.clone();
            let area = if round == 3 {
                Rect::new(12., 14., 25., 50.)
            } else {
                Rect::new(3., 7., 54., 76.)
            };
            if round == 5 {
                i.color1[1] = 0.85;
            }
            let calls = core::cell::Cell::new(0);
            let bg = |x, y| {
                calls.set(calls.get() + 1);
                source(x, y + 14. * generation as f32)
            };
            cache.paint(generation, &i, area, &mut actual[..], 131, &bg);
            if round == 2 {
                assert!(calls.get() < 300);
            }
            if round == 3 {
                assert_eq!(calls.get(), 0);
            }
            if round >= 4 {
                assert!(calls.get() > 3000);
            }
            draw(&i, area, &mut expected[..], 131, &bg);
            assert_eq!(actual, expected);
            assert!(cache.allocated <= LIMIT);
        }
    }

    #[test]
    fn clipped_partial_band_matches_full_shader_including_corners() {
        let mut p = Painter::new();
        p.begin_frame(128, 96, 1., Color::BLACK);
        p.push_clip(Rect::new(6.25, 9., 100., 82.), 9.);
        p.push_opacity(0.81);
        lens(&mut p, 3.5);
        let i = p.end_frame().instances[0];
        let mut actual = alloc::vec![0xff132136;128*96];
        let mut expected = actual.clone();
        let area = Rect::new(6., 9., 52., 65.);
        draw(&i, area, &mut actual[..], 128, &source);
        super::super::draw_sampled(
            &i,
            &[],
            &p.fonts.atlas,
            area,
            &mut expected[..],
            128,
            &source,
        );
        assert_eq!(actual, expected);
    }
}
