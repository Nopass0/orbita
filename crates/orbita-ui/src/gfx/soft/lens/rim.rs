//! On the straight section of a lens rim the normal is axial. Retain
//! the displaced sample, caustic and reflection, shading four pixels
//! together. The scalar sampler still handles the curved ends and AA.
use super::super::{BLUR_DOWN, sample_blur, shadow_sse::normalized, unpack};
use super::{Instance, Px};
use core::arch::x86_64::*;
use core::ops::{Add, Div, Mul, Range, Sub};

#[derive(Clone, Copy)]
struct V(__m128);

// SSE2 is a compile-time requirement of this module. All vector arithmetic
// is lane-wise, with the same operation order as sample().
macro_rules! op {
    ($trait:ident, $name:ident, $intrinsic:ident) => {
        impl $trait for V {
            type Output = Self;
            #[inline(always)]
            fn $name(self, rhs: V) -> V {
                // SAFETY: this module requires SSE2.
                unsafe { V($intrinsic(self.0, rhs.0)) }
            }
        }
    };
}
op!(Add, add, _mm_add_ps);
op!(Sub, sub, _mm_sub_ps);
op!(Mul, mul, _mm_mul_ps);
op!(Div, div, _mm_div_ps);

/// Along the upper and lower straight rims only the vertical coordinate
/// moves. At quarter resolution four consecutive pixel centres starting at
/// 4*k + 2 use the same two columns. Keep the scalar interpolation order.
#[inline]
fn horizontal((sky, w, h): (&[u32], u32, u32), first: usize, y: f32) -> [V; 3] {
    let x0 = (first / 4).min(w as usize - 1);
    let x1 = (x0 + 1).min(w as usize - 1);
    let fy = super::math::clamp(y * 0.25 - 0.5, 0., (h - 1) as f32);
    let lower = fy as u32;
    let upper = (lower + 1).min(h - 1);
    let points = |row| {
        let offset = (row * w) as usize;
        [unpack(sky[offset + x0]), unpack(sky[offset + x1])]
    };
    let [a, b] = points(lower);
    let [c, d] = points(upper);
    // SAFETY: only register arithmetic on an SSE2 target.
    unsafe {
        let s = |x| V(_mm_set1_ps(x));
        let tx = V(_mm_setr_ps(0.125, 0.375, 0.625, 0.875));
        let ty = s(fy - lower as f32);
        let lerp = |a, b, c, d| {
            let above = s(a) + s(b - a) * tx;
            let below = s(c) + s(d - c) * tx;
            above + (below - above) * ty
        };
        [
            lerp(a.r, b.r, c.r, d.r),
            lerp(a.g, b.g, c.g, d.g),
            lerp(a.b, b.b, c.b, d.b),
        ]
    }
}

/// Return the span already painted, relative to this strip. A failed
/// eligibility check leaves all pixels untouched.
pub(super) fn paint(
    i: &Instance,
    row: &mut [u32],
    x0: usize,
    py: f32,
    tint: Px,
    blur: (&[u32], u32, u32),
) -> Range<usize> {
    let [x, y, w, h] = i.rect;
    let r = i.radii[0];
    let [l, t, right, b] = i.clip;
    if row.len() < 8
        || blur.0.is_empty()
        || blur.1 == 0
        || blur.2 == 0
        || w < 128.
        || h < 96.
        || i.extra[0] != 0.
        || !(0.0005..=1.).contains(&i.color0[3])
        || !i.rect.iter().chain(&i.clip).all(|v| v.abs() <= 65536.)
        || !(0. ..=w.min(h) * 0.5).contains(&r)
        || !(0.001..=1.).contains(&i.extra[3])
        || py < t
        || py > b
    {
        return 0..0;
    }
    let hx = w * 0.5;
    let hy = h * 0.5;
    let dy = py - (y + hy);
    let qy = dy.abs() - hy + r;
    // A pixel of slack keeps the normal exact, full coverage and
    // positive refraction even for a fractional transform.
    let inset = r.min(1. / i.extra[3]);
    let (start, end, nx, ny) = if qy > 0. && dy.abs() < hy - 1. && dy.abs() > hy - inset + 1. {
        (x + r + 1., x + w - r - 1., 0., 1f32.copysign(dy))
    } else if qy <= 0. {
        if x0 as f32 > x + hx {
            (x + w - inset + 1., x + w - 1., 1., 0.)
        } else {
            (x + 1., x + inset - 1., -1., 0.)
        }
    } else {
        return 0..0;
    };
    let first = (super::math::ceil(start.max(l)) as usize).saturating_sub(x0);
    let last = (super::math::floor(end.min(right)) as usize)
        .saturating_sub(x0)
        .min(row.len());
    if last <= first + 7 {
        return 0..0;
    }
    let aligned = BLUR_DOWN == 4 && nx == 0. && last - first >= 16;
    let first = if aligned {
        first + (6 - (x0 + first) % 4) % 4
    } else {
        first
    };
    let end = first + (last - first) / 4 * 4;
    // SAFETY: SSE2 is required. Chunks are four initialized words; all
    // memory operations use their exact byte count and allow unaligned data.
    unsafe {
        let s = |v| V(_mm_set1_ps(v));
        let cap = |v: V| V(_mm_min_ps(_mm_max_ps(v.0, s(0.).0), s(1.).0));
        let one = s(1.);
        let [lx, ly, reaction, _] = i.grad0;
        let light = lx * nx + ly * ny;
        let strength = s(i.params[2]);
        let lum = |r: V, g: V, b: V| s(0.2126) * r + s(0.7152) * g + s(0.0722) * b;
        for (j, pixels) in row[first..end]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let px = s((x0 + first + 4 * j) as f32) + V(_mm_setr_ps(0.5, 1.5, 2.5, 3.5));
            let dx = px - s(x + hx);
            let distance = if nx == 0. {
                s(qy - r)
            } else {
                (dx * s(nx) - s(hx) + s(r)) - s(r)
            };
            let edge = cap(one + distance * s(i.extra[3]));
            let curve = edge * edge;
            let shift = curve * (s(2.2) - s(1.2) * curve) * s(i.extra[2]);
            let y = py - ny * _mm_cvtss_f32(shift.0);
            let [red, green, blue] = if aligned {
                horizontal(blur, x0 + first + 4 * j, y)
            } else {
                let mut columns = [0.; 4];
                _mm_storeu_ps(columns.as_mut_ptr(), (px - s(nx) * shift).0);
                let [mut r, mut g, mut b, mut a] = columns.map(|x| {
                    let p = sample_blur(blur.0, blur.1, blur.2, x, y);
                    _mm_setr_ps(p.r, p.g, p.b, p.a)
                });
                _MM_TRANSPOSE4_PS(&mut r, &mut g, &mut b, &mut a);
                [V(r), V(g), V(b)]
            };
            let l = lum(red, green, blue);
            let k = one - s(0.23) * curve * strength;
            let glass = |channel: V, ink| {
                let body = cap(l + (channel - l) * s(i.extra[1]));
                s(ink) * k + body * (one - s(tint.a) * k)
            };
            let r = glass(red, tint.r);
            let g = glass(green, tint.g);
            let b = glass(blue, tint.b);
            let along = (dx / s(hx) * s(lx) + s(dy / hy * ly)) * s(0.705);
            let spec = s(light * 0.64) + along * s(0.36);
            let spec = V(_mm_min_ps(_mm_max_ps(spec.0, s(-1.).0), one.0));
            let square = spec * spec;
            let sixth = square * square * square;
            let rim = cap(s(1.35) + distance * s(i.params[1]));
            let offset = curve - (s(0.49) + s(0.10) * spec + s(0.08 * reaction));
            let band = V(_mm_max_ps((one - s(10.5) * offset * offset).0, s(0.).0));
            let focus = s(i.grad1[1]) * square * band * band;
            let shine = strength
                * s(i.grad1[0])
                * s(1. + 0.32 * reaction)
                * (rim * (s(0.062) + s(0.29) * square + s(0.71) * sixth)
                    + curve * (s(0.009) + s(0.056) * square + s(0.035) * spec)
                    + focus);
            let shine = V(_mm_min_ps(shine.0, s(0.96).0));
            let contrast = one + s(3.1 * (1. - tint.a)) * lum(r, g, b);
            let shade = strength
                * contrast
                * (s(0.087) * curve * (one - curve) + s(0.076) * rim * (one - square));
            let gain = (one - shine) * (one - shade);
            let p = pixels.as_mut_ptr().cast::<__m128i>();
            let input = _mm_loadu_si128(p);
            let channel = |color: V, light: V, bytes| {
                let under = V(normalized(_mm_and_si128(bytes, _mm_set1_epi32(255))));
                let alpha = s(i.color0[3]);
                let mixed = (color * gain + shine * light) * alpha + under * (one - alpha);
                let value = mixed * s(255.) + s(0.5);
                _mm_cvttps_epi32(_mm_min_ps(s(255.).0, _mm_max_ps(value.0, s(0.).0)))
            };
            let b = channel(b, s(0.974) + s(0.026) * spec, input);
            let g = _mm_slli_epi32::<8>(channel(g, s(0.985), _mm_srli_epi32::<8>(input)));
            let r = _mm_slli_epi32::<16>(channel(
                r,
                s(0.958) - s(0.042) * spec,
                _mm_srli_epi32::<16>(input),
            ));
            let rgb = _mm_or_si128(r, _mm_or_si128(g, b));
            _mm_storeu_si128(p, _mm_or_si128(_mm_set1_epi32(-0x1000000), rgb));
        }
    }
    first..end
}

#[cfg(test)]
mod tests {
    use super::super::super::pack;
    use super::super::{sample, tint};
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn horizontal_block_matches_every_displaced_sample_up_to_clamped_borders() {
        let sky = (0u32..37 * 19)
            .map(|x| x.wrapping_mul(0x351a_9185))
            .collect::<Vec<_>>();
        for x in (2..=154).step_by(4) {
            for row in -12..=112 {
                let y = row as f32 * 0.735;
                let rgb = horizontal((&sky, 37, 19), x, y);
                let channels = rgb.map(|v| {
                    let mut out = [0.; 4];
                    // SAFETY: the destination holds all four floats.
                    unsafe { _mm_storeu_ps(out.as_mut_ptr(), v.0) };
                    out
                });
                for lane in 0..4 {
                    let p = sample_blur(&sky, 37, 19, (x + lane) as f32 + 0.5, y);
                    assert_eq!(channels.map(|row| row[lane]), [p.r, p.g, p.b]);
                }
            }
        }
    }

    #[test]
    fn axial_refraction_matches_the_shader_on_all_four_sides_and_partial_rows() {
        let sky = (0u32..106 * 73)
            .map(|n| n.wrapping_mul(0x87d1_b3a5))
            .collect::<Vec<_>>();
        let bg = |x, y| sample_blur(&sky, 106, 73, x, y);
        for k in 1..=48 {
            let f = k as f32 / 48.;
            let mut i = Instance {
                rect: [9.1 + f, 6.27 + f, 394.75, 272.125],
                clip: [10.5, 6., 403., 280.],
                radii: [29.48; 4],
                grad0: [-0.35 + f, 0.7 - f, f, 0.34],
                grad1: [0.86, 0.19, 0., 0.],
                extra: [0., 1. + 0.28 * f, 42. * f, 1. / (17. + 2. * f)],
                params: [4., 0.98, f, 12.],
                color0: [1., 1., 1., f],
                color1: [0.83, 0.07, 0.19, f],
                color2: [0.13, 0.44, 0.60, 0.7],
                ..Default::default()
            };
            for (x0, n, y) in [
                (4, 408, 9.5),
                (2, 35, 114.5),
                (378, 31, 168.5),
                (22, 369, 272.5),
            ] {
                let color = tint(&i, y);
                let mut got: Vec<_> = (0..n + 3)
                    .map(|j| (j as u32).wrapping_mul(0x43fc_af0d))
                    .collect();
                let mut expected = got.clone();
                let painted = paint(&i, &mut got[1..=n], x0, y, color, (&sky, 106, 73));
                assert!(painted.len() >= 8 && painted.len().is_multiple_of(4));
                for j in painted {
                    let src = sample(&i, (x0 + j) as f32 + 0.5, y, color, &bg);
                    expected[j + 1] = pack(src.over(unpack(expected[j + 1])));
                }
                assert_eq!(got, expected, "step {k} at {x0}, {y}");
            }
            i.extra[0] = 4.5;
            let mut untouched = [0x1234; 408];
            assert!(paint(&i, &mut untouched, 4, 9.5, tint(&i, 9.5), (&sky, 106, 73)).is_empty());
            assert_eq!(untouched, [0x1234; 408]);
        }
    }
}
