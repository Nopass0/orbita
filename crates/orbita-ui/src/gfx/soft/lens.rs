//! Thin lens with an undistorted center. Only the curved edge moves the
//! sampling point. Reconstructing the normal from a rounded rectangle keeps
//! the glass circular on buttons and independent of aspect ratio on docks.
use super::{
    BackdropRows, Destination, Instance, Px, Rect, backdrop_color, clip_coverage, coverage, math,
    pack, unpack,
};
use alloc::vec::Vec;

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod sse;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod rim;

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
    let glass = tint.scale(1. - 0.23 * curve * strength).over(body);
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
    // A small, sharp reflection runs inside a broader, translucent rim.
    // The longer tail on the illuminated arc is cooler. On the opposite
    // side it picks up a warmer bounce. Keep neutral areas achromatic.
    // Caustic just inside the outside reflection. As the light swings
    // around or the user presses, it travels across the curved section.
    // One background sample still suffices. The flat interior never changes.
    let offset = curve - (0.49 + 0.10 * spec + 0.08 * i.grad0[2]);
    let band = (1. - 10.5 * offset * offset).max(0.);
    let focus = i.grad1[1] * square * band * band;
    let shine = (strength
        * i.grad1[0]
        * (1. + 0.32 * i.grad0[2])
        * (rim * (0.062 + 0.29 * square + 0.71 * sixth)
            + curve * (0.009 + 0.056 * square + 0.035 * spec)
            + focus))
        .min(0.96);
    // On white or sunlit scenery there is little headroom for an additive
    // reflection. Preserve its outline with a narrow dark return on the
    // other arc. Suppress it on opaque artwork and dark, unlit surfaces.
    let luma = 0.2126 * glass.r + 0.7152 * glass.g + 0.0722 * glass.b;
    let contrast = 1. + 3.1 * (1. - tint.a) * luma;
    let shade = strength * contrast
        * (0.087 * curve * (1. - curve) + 0.076 * rim * (1. - square));
    let gain = (1. - shine) * (1. - shade);
    Px {
        r: glass.r * gain + shine * (0.958 - 0.042 * spec),
        g: glass.g * gain + shine * 0.985,
        b: glass.b * gain + shine * (0.974 + 0.026 * spec),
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

// The rounded lens uses a circular distance minus a non-negative
// superellipse correction. An inset circle is therefore a conservative
// bound even at its four corners. Leave an additional eighth pixel for
// coordinate rounding and the reciprocal in the edge falloff.
#[inline]
fn inset(y: f32, top: f32, h: f32, radius: f32, margin: f32) -> Option<f32> {
    let half = h * 0.5;
    let side = half - (y - (top + half)).abs();
    if side < margin {
        return None;
    }
    if side >= radius || radius <= margin {
        return Some(margin);
    }
    let u = radius - margin;
    let v = radius - side;
    Some(radius - math::sqrt((u * u - v * v).max(0.)))
}

#[inline]
fn interior(i: &Instance, y: f32, x0: usize, x1: usize) -> Option<(usize, usize)> {
    let [x, t, w, h] = i.rect;
    let [l, a, r, b] = i.clip;
    let margin = (1. / i.extra[3]).max(0.5) + 0.125;
    let pad = inset(y, t, h, i.radii[0], margin)?;
    let clip = if i.extra[0] <= 0. {
        if y < a || y > b {
            return None;
        }
        0.
    } else {
        inset(
            y,
            a,
            b - a,
            i.extra[0].min((r - l) * 0.5).min((b - a) * 0.5),
            0.625,
        )?
    };
    // Round into the proven span. The two omitted half pixels still use
    // full coverage, composition and refraction through the edge path.
    let left = (((x + pad).max(l + clip) + 0.5) as usize).max(x0);
    let right = (((x + w - pad).min(r - clip) + 0.5) as usize).min(x1);
    (left < right).then_some((left, right))
}

#[inline]
fn edges(
    i: &Instance,
    row: &mut [u32],
    x0: usize,
    y: f32,
    color: Px,
    background: &impl Fn(f32, f32) -> Px,
    _blur: (&[u32], u32, u32),
) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    let done = rim::paint(i, row, x0, y, color, _blur);
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    let done = 0..0;
    let (left, rest) = row.split_at_mut(done.start);
    let right = &mut rest[done.len()..];
    for (x, dst) in (x0..).zip(left).chain((x0 + done.end..).zip(right)) {
        let px = x as f32 + 0.5;
        let clip = clip_coverage(i, px, y);
        if clip > 0. {
            let src = sample(i, px, y, color, background).scale(clip);
            if src.a == 1. {
                *dst = pack(src);
            } else if src.a > 0.0005 {
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

/// Draw a full-coverage run of interpolated background pixels. An empty
/// tint is the ordinary backdrop used by a newly opening window. Keep
/// the caller's scalar path for the last few pixels and unsupported CPUs.
pub(super) fn flat_span(
    lower: &[Px], upper: &[Px], dst: &mut [u32], ty: f32, sat: f32, color: Px, alpha: f32,
) -> usize {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        sse::center(lower, upper, dst, ty, sat, color, alpha)
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    {
        let _ = (lower, upper, dst, ty, sat, color, alpha);
        0
    }
}

pub(super) fn moving(
    i: &Instance,
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    background: &impl Fn(f32, f32) -> Px,
    blur: (&[u32], u32, u32),
    scratch: &mut BackdropRows,
) {
    let x0 = area.x as usize;
    let x1 = area.right() as usize;
    let alpha = i.color0[3];
    let sat = i.extra[1];
    if blur.0.is_empty()
        || !(24..=4096).contains(&x1.saturating_sub(x0))
        || area.h < 4.
        || alpha <= 0.0005
        || !(0.0..=0.34).contains(&i.grad0[3])
    {
        return draw(i, area, target, stride, background);
    }
    scratch.visit(area, blur, |y, lower, upper, ty| {
        let py = y as f32 + 0.5;
        let color = tint(i, py);
        let row = &mut target[y * stride + x0..y * stride + x1];
        let Some((l, r)) = interior(i, py, x0, x1) else {
            return edges(i, row, x0, py, color, background, blur);
        };
        let (left, rest) = row.split_at_mut(l - x0);
        let (center, right) = rest.split_at_mut(r - l);
        edges(i, left, x0, py, color, background, blur);
        edges(i, right, r, py, color, background, blur);
        let span = l - x0..r - x0;
        let (lo, hi) = (&lower[span.clone()], &upper[span]);
        let n = flat_span(lo, hi, center, ty, sat, color, alpha);
        let tail = lo[n..].iter().zip(&hi[n..]).zip(&mut center[n..]);
        if alpha == 1. {
            for ((a, b), dst) in tail {
                *dst = pack(color.over(backdrop_color(a.mix(*b, ty), sat, 1.)));
            }
        } else {
            for ((a, b), dst) in tail {
                let src = color
                    .over(backdrop_color(a.mix(*b, ty), sat, 1.))
                    .scale(alpha);
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    });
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
    /// Return false on a moving or uncached lens. The caller handles that
    /// case with the row-interpolating rasterizer.
    pub(super) fn paint(
        &mut self,
        generation: usize,
        i: &Instance,
        area: Rect,
        target: &mut (impl Destination + ?Sized),
        stride: usize,
        background: &impl Fn(f32, f32) -> Px,
    ) -> bool {
        let x = area.x as usize;
        let y = area.y as usize;
        let w = (area.right() as usize).saturating_sub(x);
        let h = (area.bottom() as usize).saturating_sub(y);
        let count = w.saturating_mul(h);
        if i.color0[3] != 1. || generation == 0 || !(256..=LIMIT).contains(&count) {
            return false;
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
                return true;
            }
            // A small repaint must not evict a more valuable large patch.
            if count < p.pixels.len() {
                self.patches.push(p);
                return false;
            }
            self.allocated -= p.pixels.capacity();
            p.pixels.clear();
            let requested = p.pixels.capacity().max(count);
            while self.allocated + requested > LIMIT {
                if !self.evict() {
                    return false;
                }
            }
            if p.pixels.try_reserve_exact(count).is_err()
                || self.allocated + p.pixels.capacity() > LIMIT
            {
                return false;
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
            return true;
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
        false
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
    fn inner_highlight_moves_with_the_light_and_never_reaches_the_flat_center() {
        let mut p = Painter::new();
        p.begin_frame(128, 128, 1., Color::BLACK);
        p.glass_focus = 1.;
        p.lens(Rect::new(4., 4., 116., 116.), 26., [Color::BLACK; 2], 1.);
        let mut i = p.end_frame().instances[0];
        let peak = |i: &Instance| {
            let mut base = *i;
            base.grad1[1] = 0.;
            let mut strongest = (0, 0.);
            for offset in 0..=55 {
                let y = 4. + offset as f32;
                let value = |inst: &Instance| sample(inst, 62., y, tint(inst, y), &source);
                let delta = value(i).g - value(&base).g;
                if offset > 13 { assert_eq!(delta, 0.); }
                if delta > strongest.1 { strongest = (offset, delta); }
            }
            strongest
        };
        i.grad0[0] = 0.;
        i.grad0[1] = -1.;
        let a = peak(&i);
        i.grad0[1] = 1.;
        let b = peak(&i);
        assert!(a.1 > 0.05 && b.1 > 0.05 && a.0 < b.0, "{a:?} {b:?}");
        i.grad1[0] = 0.;
        assert_eq!(peak(&i), (0, 0.));
    }

    #[test]
    fn transparent_return_on_white_wallpaper_preserves_the_flat_body_and_opaque_art() {
        let mut p = Painter::new();
        p.begin_frame(128, 128, 1., Color::WHITE);
        p.lens(Rect::new(4., 4., 116., 116.), 26., [Color::WHITE.fade(0.12); 2], 0.86);
        let mut i = p.end_frame().instances[0];
        // Normal to the light, outside the caustic. White *opaque* tile
        // still has a subtle contour, while clear glass separates from white.
        i.grad0[0] = 0.;
        i.grad0[1] = 1.;
        let paper = |_: f32, _: f32| Px::premul(Color::WHITE.to_array());
        let rim = |inst: &Instance| sample(inst, 4.5, 62., tint(inst, 62.), &paper).g;
        let glass = rim(&i);
        assert!(glass > 0.70 && glass < 0.87, "{glass}");
        assert_eq!(sample(&i, 62., 62., tint(&i, 62.), &paper).g, 1.);
        i.color1[3] = 1.;
        i.color2[3] = 1.;
        let solid = rim(&i);
        assert!(solid > glass + 0.11 && solid < 0.97, "{solid} {glass}");
        let black = |_: f32, _: f32| Px::premul(Color::BLACK.to_array());
        i.color1 = Color::BLACK.to_array();
        i.color2 = Color::BLACK.to_array();
        i.grad1[0] = 0.;
        assert_eq!(sample(&i, 4.5, 62., tint(&i, 62.), &black).g, 0.);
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
            if !cache.paint(generation, &i, area, &mut actual[..], 131, &bg) {
                draw(&i, area, &mut actual[..], 131, &bg);
            }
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
    fn moving_lenses_match_every_pixel_including_border_rows_and_rotated_slices() {
        use super::super::sample_blur;
        let mut p = Painter::new();
        let mut scratch = BackdropRows::default();
        let sky = (0..37 * 31)
            .map(|k: u32| k.wrapping_mul(0x891492ab))
            .collect::<Vec<_>>();
        let sample = |x, y| sample_blur(&sky, 37, 31, x, y);
        let stride = 151;
        for (seed, w, h, radius, clip) in [
            (0, 132., 98., 32., 0.),
            (1, 91., 90., 45., 30.),
            (2, 64., 135., 32., 35.),
            (3, 111., 51., 0., 135.),
            (4, 143., 84., 6., 0.2),
        ] {
            for (alpha, scale) in [(0.147, 1.), (1., 1.), (0.754, 1.25), (1., 0.75)] {
                p.begin_frame(148, 124, scale, Color::BLACK);
                p.push_opacity(alpha);
                p.push_clip(Rect::new(3.5 + seed as f32, 4.71, 130., 129.), clip);
                p.lens(
                    Rect::new(-0.5, 1.68, w, h),
                    radius,
                    [Color::BLACK.fade(0.13), Color::WHITE.fade(0.85)],
                    0.86,
                );
                let i = p.end_frame().instances[0];
                for area in [
                    Rect::new(0., 0., 148., 124.),
                    Rect::new(1., 22., 48., 11.),
                    Rect::new(51., 34., 88., 68.),
                    Rect::new(65., 45., 34., 19.),
                ] {
                    let mut actual = alloc::vec![0xff953f16;stride*124];
                    let mut expected = actual.clone();
                    moving(
                        &i,
                        area,
                        &mut actual[..],
                        stride,
                        &sample,
                        (&sky, 37, 31),
                        &mut scratch,
                    );
                    super::super::draw_sampled(
                        &i,
                        &[],
                        &p.fonts.atlas,
                        area,
                        &mut expected[..],
                        stride.into(),
                        &sample,
                    );
                    if let Some(pixel) = actual.iter().zip(&expected).position(|(a, b)| a != b) {
                        panic!(
                            "lens {seed} {alpha} x{scale} area={area:?} at {}x{} got {:x} reference {:x}",
                            pixel % stride,
                            pixel / stride,
                            actual[pixel],
                            expected[pixel]
                        );
                    }
                }
            }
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
            128.into(),
            &source,
        );
        assert_eq!(actual, expected);
    }
}
