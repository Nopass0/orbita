//! Exact four-pixel source-over for large fades. Use integer coefficients
//! only if they reproduce the existing byte lookup table in its entirety.
use core::arch::x86_64::*;

pub(super) struct Blend {
    scale: [i16; 4],
    bias: [i16; 4],
}

impl Blend {
    pub(super) fn fit(alpha: f32, map: &[u32; 256]) -> Option<Self> {
        let guess = ((1. - alpha) * 65536. + 0.5) as u16;
        // The output alpha byte is always 255 regardless of the input.
        let mut out = Self {
            scale: [0; 4],
            bias: [0, 0, 0, -256],
        };
        for c in 0..3 {
            let candidates = [guess, guess.saturating_sub(1), guess.saturating_add(1)];
            let (scale, bias) = candidates.into_iter().find_map(|scale| {
                let (mut min, mut max) = (i32::MAX, i32::MIN);
                for (x, &pixel) in map.iter().enumerate() {
                    // mulhi(x << 8, scale) = floor(x * scale / 256). The
                    // high byte after adding the bias must equal this
                    // channel's lookup value, for every possible input.
                    let want = ((pixel >> (8 * c)) & 255) as i32;
                    let delta = (want << 8) - ((x as i32 * scale as i32) >> 8);
                    min = min.min(delta);
                    max = max.max(delta);
                }
                // Each input permits an inclusive bias range [delta, delta+255].
                // Choosing their largest lower bound also proves that all
                // sums are in 0..=65535 and the 16-bit add cannot wrap.
                (max <= min + 255).then_some((scale, max))
            })?;
            out.scale[c] = scale as i16;
            out.bias[c] = bias as i16;
        }
        Some(out)
    }

    #[inline]
    pub(super) fn row<'a>(&self, row: &'a mut [u32]) -> &'a mut [u32] {
        self.apply(row, None)
    }

    #[inline]
    pub(super) fn row_from<'a>(&self, row: &'a mut [u32], src: &[u32]) -> &'a mut [u32] {
        assert_eq!(row.len(), src.len());
        self.apply(row, Some(src))
    }

    #[inline]
    fn apply<'a>(&self, row: &'a mut [u32], src: Option<&[u32]>) -> &'a mut [u32] {
        let (blocks, tail) = row.as_chunks_mut::<4>();
        // SAFETY: compiled only on SSE2 targets. Every input and output
        // block spans exactly 16 bytes. Unaligned reads and writes are
        // allowed, including the in-place case (load before store).
        unsafe {
            let repeat = |[b, g, r, a]: [i16; 4]| _mm_set_epi16(a, r, g, b, a, r, g, b);
            let scale = repeat(self.scale);
            let bias = repeat(self.bias);
            let zero = _mm_setzero_si128();
            let mix =
                |v: __m128i| _mm_srli_epi16::<8>(_mm_add_epi16(_mm_mulhi_epu16(v, scale), bias));
            let blend = |bytes: __m128i| {
                let lo = mix(_mm_unpacklo_epi8(zero, bytes));
                let hi = mix(_mm_unpackhi_epi8(zero, bytes));
                _mm_packus_epi16(lo, hi)
            };
            if let Some(input) = src {
                for (out, from) in blocks.iter_mut().zip(input.as_chunks::<4>().0) {
                    let bytes = _mm_loadu_si128(from.as_ptr().cast());
                    _mm_storeu_si128(out.as_mut_ptr().cast(), blend(bytes));
                }
            } else {
                for block in blocks {
                    let p = block.as_mut_ptr().cast::<__m128i>();
                    _mm_storeu_si128(p, blend(_mm_loadu_si128(p)));
                }
            }
        }
        tail
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Px, pack, solid_blend_map, unpack};
    use super::Blend;

    #[test]
    fn solid_fades_match_every_channel_and_preserve_unaligned_tails() {
        for rgba in [[3, 9, 23, 101], [20, 39, 75, 51], [255, 167, 0, 255]] {
            let mut matched = 0;
            for step in 1..=255 {
                let mut tint = rgba.map(|v| v as f32 / 255.);
                tint[3] *= step as f32 / 255.;
                let src = Px::premul(tint);
                let Some(blend) = Blend::fit(src.a, &solid_blend_map(src)) else {
                    continue;
                };
                matched += 1;
                let mut got = [0; 260];
                for (i, pixel) in got.iter_mut().enumerate() {
                    *pixel = (i as u32).wrapping_sub(1).wrapping_mul(0x0101_0101) ^ 0x557e_3dc2;
                }
                let mut expected = got;
                for pixel in &mut expected[1..257] {
                    *pixel = pack(src.over(unpack(*pixel)));
                }
                let mut copied = [0xaabb_ccdd; 262];
                assert_eq!(blend.row_from(&mut copied[3..], &got[1..]).len(), 3);
                assert_eq!(&copied[3..259], &expected[1..257]);
                assert_eq!(copied[..3], [0xaabb_ccdd; 3]);
                assert_eq!(copied[259..], [0xaabb_ccdd; 3]);
                assert_eq!(blend.row(&mut got[1..]).len(), 3);
                assert_eq!(got, expected, "{rgba:?} step {step}");
            }
            assert!(matched > 200);
        }
        let mut incompatible = [0xff01_0203; 256];
        incompatible[117] ^= 0x0000_ff00;
        assert!(Blend::fit(0.99, &incompatible).is_none());
    }
}
