//! Four independent noise samples. Coordinates and hashes wrap modulo
//! 2^32, and the division and opacity calculations match noise_color.
use super::{NOISE_X_STEP, shadow_sse::over_channels};
use core::arch::x86_64::*;

#[inline]
#[target_feature(enable = "sse2")]
fn indices(h: __m128i) -> __m128i {
    let v = _mm_xor_si128(h, _mm_srli_epi32::<13>(h));
    let k = _mm_set1_epi32(1_274_126_177);
    // SSE2 provides 32x32 -> 64 only on even lanes. Interleave the
    // low words of the two products to recover all wrapping products.
    let even = _mm_mul_epu32(v, k);
    let odd = _mm_mul_epu32(_mm_srli_si128::<4>(v), k);
    let product = _mm_unpacklo_epi64(
        _mm_unpacklo_epi32(even, odd),
        _mm_unpackhi_epi32(even, odd),
    );
    let mixed = _mm_xor_si128(product, _mm_srli_epi32::<16>(product));
    _mm_and_si128(mixed, _mm_set1_epi32(0xffff))
}

#[inline]
#[target_feature(enable = "sse2")]
fn blend(rgb: __m128i, values: __m128i, amount: f32) -> __m128i {
    let sample = _mm_div_ps(_mm_cvtepi32_ps(values), _mm_set1_ps(65535.));
    let n = _mm_sub_ps(sample, _mm_set1_ps(0.5));
    let a = _mm_mul_ps(_mm_andnot_ps(_mm_set1_ps(-0.), n), _mm_set1_ps(amount));
    let alpha = _mm_mul_ps(a, _mm_set1_ps(0.9));
    let src = _mm_and_ps(_mm_cmpgt_ps(n, _mm_setzero_ps()), alpha);
    over_channels(rgb, alpha, [src; 3])
}

/// Process complete groups only and leave the tail to the caller.
pub(super) fn draw(first: u32, row: u32, amount: f32, pixels: &mut [[u32; 4]]) {
    // SAFETY: this module requires SSE2. Each group is a disjoint
    // four-pixel block with no additional alignment requirement.
    unsafe {
        let seed = |i| first.wrapping_add(NOISE_X_STEP.wrapping_mul(i)) as i32;
        let mut columns = _mm_setr_epi32(seed(0), seed(1), seed(2), seed(3));
        let stride = _mm_set1_epi32(NOISE_X_STEP.wrapping_mul(4) as i32);
        let rows = _mm_set1_epi32(row as i32);
        for block in pixels {
            let values = indices(_mm_xor_si128(columns, rows));
            columns = _mm_add_epi32(columns, stride);
            let p = block.as_mut_ptr().cast();
            _mm_storeu_si128(p, blend(_mm_loadu_si128(p), values, amount));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{noise_color, noise_from_seeds, pack, unpack};

    fn reference(rgb: u32, sample: f32, amount: f32) -> u32 {
        let src = noise_color(sample, amount, 1.);
        if src.a <= 0.0005 { rgb } else { pack(src.over(unpack(rgb))) }
    }

    #[test]
    fn grain_blend_matches_all_sixteen_bit_samples() {
        for amount in [0., 0.0024, 0.012, 0.014, 0.026, 0.1, 0.99, 1.45] {
            for i in (0..65536_i32).step_by(4) {
                let mut words: [u32; 4] = core::array::from_fn(|j| {
                    (i as u32 + j as u32).wrapping_mul(0x2233_4557)
                });
                let expected: [u32; 4] = core::array::from_fn(|j| {
                    reference(words[j], (i as usize + j) as f32 / 65535., amount)
                });
                // SAFETY: this module requires SSE2 and words has four lanes.
                unsafe {
                    let indices = _mm_setr_epi32(i, i + 1, i + 2, i + 3);
                    let p = words.as_mut_ptr().cast();
                    _mm_storeu_si128(p, blend(_mm_loadu_si128(p), indices, amount));
                }
                assert_eq!(words, expected, "index {i} amount {amount}");
            }
        }
    }

    #[test]
    fn grain_wraps_seeds_and_preserves_unaligned_tail() {
        for first in [0, NOISE_X_STEP, u32::MAX - 3] {
            for row in [0, 12345678, u32::MAX] {
                let mut pixels: [u32; 260] =
                    core::array::from_fn(|i| (i as u32).wrapping_mul(0xaabb_ccdd));
                let mut expected = pixels;
                let mut column = first;
                for dst in &mut expected[1..257] {
                    *dst = reference(*dst, noise_from_seeds(column, row), 0.026);
                    column = column.wrapping_add(NOISE_X_STEP);
                }
                draw(first, row, 0.026, pixels[1..].as_chunks_mut::<4>().0);
                assert_eq!(pixels, expected, "first {first} row {row}");
            }
        }
    }
}
