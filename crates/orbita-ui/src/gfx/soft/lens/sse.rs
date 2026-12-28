//! Composite four backdrop or lens interior pixels at a time. Edges use
//! the usual displaced samples, including any partially covered pixels.
use super::super::shadow_sse::normalized;
use super::Px;
use core::arch::x86_64::*;

#[inline]
pub(super) fn center(
    lower: &[Px],
    upper: &[Px],
    dst: &mut [u32],
    ty: f32,
    sat: f32,
    tint: Px,
    alpha: f32,
) -> usize {
    if dst.len() < 32
        || !(0. ..=1.).contains(&alpha)
        || !(0. ..=1.).contains(&tint.a)
        || !(0. ..=4.).contains(&sat)
    {
        return 0;
    }
    // SAFETY: the entire module requires SSE2. Each load and store below
    // is unaligned and covers exactly one complete block of four pixels.
    unsafe {
        let (lo, _) = lower.as_chunks::<4>();
        let (hi, _) = upper.as_chunks::<4>();
        let (out, _) = dst.as_chunks_mut::<4>();
        let width = out.len().min(lo.len()).min(hi.len()) * 4;
        let splat = |x| _mm_set1_ps(x);
        let zero = _mm_setzero_ps();
        let one = splat(1.);
        let unit = splat(255.);
        let weight = splat(1. - tint.a);
        let keep = splat(1. - (tint.a + (1. - tint.a)) * alpha);
        let rgba = |p: Px| _mm_setr_ps(p.r, p.g, p.b, p.a);
        let mix = |a, b| {
            let a = rgba(a);
            _mm_add_ps(a, _mm_mul_ps(_mm_sub_ps(rgba(b), a), splat(ty)))
        };
        for ((a, b), pixels) in lo.iter().zip(hi).zip(out) {
            // Interpolate RGBA exactly as Px::mix before switching to
            // one channel per register for the luminance calculation.
            let mut r = mix(a[0], b[0]);
            let mut g = mix(a[1], b[1]);
            let mut blue = mix(a[2], b[2]);
            let mut unused = mix(a[3], b[3]);
            _MM_TRANSPOSE4_PS(&mut r, &mut g, &mut blue, &mut unused);
            let lum = _mm_add_ps(
                _mm_add_ps(_mm_mul_ps(r, splat(0.2126)), _mm_mul_ps(g, splat(0.7152))),
                _mm_mul_ps(blue, splat(0.0722)),
            );
            let channel = |v, ink, packed| {
                let adjusted = _mm_add_ps(lum, _mm_mul_ps(_mm_sub_ps(v, lum), splat(sat)));
                let back = _mm_min_ps(one, _mm_max_ps(zero, adjusted));
                let color = _mm_add_ps(splat(ink), _mm_mul_ps(back, weight));
                let mixed = if alpha == 1. {
                    color
                } else {
                    let under = normalized(_mm_and_si128(packed, _mm_set1_epi32(255)));
                    _mm_add_ps(_mm_mul_ps(color, splat(alpha)), _mm_mul_ps(under, keep))
                };
                let value = _mm_add_ps(_mm_mul_ps(mixed, unit), splat(0.5));
                _mm_cvttps_epi32(_mm_min_ps(unit, _mm_max_ps(value, zero)))
            };
            let p = pixels.as_mut_ptr().cast::<__m128i>();
            let input = _mm_loadu_si128(p);
            let b = channel(blue, tint.b, input);
            let g = _mm_slli_epi32::<8>(channel(g, tint.g, _mm_srli_epi32::<8>(input)));
            let r = _mm_slli_epi32::<16>(channel(r, tint.r, _mm_srli_epi32::<16>(input)));
            let rgb = _mm_or_si128(r, _mm_or_si128(g, b));
            _mm_storeu_si128(p, _mm_or_si128(_mm_set1_epi32(-0x1000000), rgb));
        }
        width
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Px, backdrop_color, pack, unpack};
    use super::center;
    use alloc::vec::Vec;

    #[test]
    fn untinted_backdrop_and_opaque_lens_match_scalar_over_every_tail() {
        let row = |seed: u32| -> Vec<_> {
            (0u32..264)
                .map(|i| unpack(i.wrapping_mul(seed)))
                .collect()
        };
        let lo = row(0x731f_bbc5);
        let hi = row(0x6f85_bea1);
        let color = Px::premul([0.76, 0.42, 0.19, 0.69]);
        for (tint, alpha) in [
            (Px::default(), 0.0006),
            (Px::default(), 0.5249),
            (Px::default(), 1.),
            (color, 1.),
        ] {
            for k in 0..40 {
                let n = 256 + (k % 4);
                let sat = [0., 1., 1.16, 1.35, 4.][k % 5];
                let ty = ((k % 8) as f32 + 0.5) / 8.;
                let mut got: Vec<_> = (0u32..264).map(|i| i.wrapping_mul(0xcf83_6d95)).collect();
                let mut want = got.clone();
                for ((a, b), dst) in lo.iter().zip(&hi).zip(&mut want[1..257]) {
                    let source = if tint == Px::default() {
                        backdrop_color(a.mix(*b, ty), sat, alpha)
                    } else {
                        tint.over(backdrop_color(a.mix(*b, ty), sat, 1.))
                    };
                    *dst = if alpha == 1. { pack(source) } else { pack(source.over(unpack(*dst))) };
                }
                assert_eq!(center(&lo, &hi, &mut got[1..1 + n], ty, sat, tint, alpha), 256);
                assert_eq!(got, want, "tint={tint:?} alpha={alpha} k={k}");
            }
        }
    }

    #[test]
    fn translucent_centers_match_scalar_saturation_rounding_and_partial_rows() {
        let sample = |x: u32| unpack(x.wrapping_mul(0x8a39_77ef));
        let a: Vec<_> = (0..264).map(sample).collect();
        let b: Vec<_> = (0..264).map(|x| sample(x ^ 0xa5a5)).collect();
        for k in 1..=96 {
            let alpha = k as f32 / 97.;
            let ty = ((k % 8) as f32 + 0.5) / 8.;
            let sat = [0., 1., 1.2408, 1.28, 1.9][k % 5];
            let tint = Px::premul([0.92, 0.15, 0.58, (k % 13) as f32 / 12.]);
            let n = 256 + k % 4;
            let mut got: Vec<_> = (0..264u32)
                .map(|v| v.wrapping_mul(0x0101_0101) ^ 0xb0cd_87e1)
                .collect();
            let mut want = got.clone();
            for ((a, b), dst) in a.iter().zip(&b).zip(&mut want[1..257]) {
                let src = tint
                    .over(backdrop_color(a.mix(*b, ty), sat, 1.))
                    .scale(alpha);
                *dst = pack(src.over(unpack(*dst)));
            }
            assert_eq!(
                center(&a, &b, &mut got[1..1 + n], ty, sat, tint, alpha),
                256
            );
            assert_eq!(got, want, "step {k}");
        }
    }
}
