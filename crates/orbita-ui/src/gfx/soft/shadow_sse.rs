//! Four independent exterior shadow samples. Preserve the scalar order of
//! operations including byte conversion and the four weighted additions.
use super::{Px, ShadowRow};
use core::arch::x86_64::*;

#[inline]
#[target_feature(enable = "sse2")]
fn erf(x: __m128) -> __m128 {
    let one = _mm_set1_ps(1.);
    let sign = _mm_or_ps(
        one,
        _mm_and_ps(_mm_cmplt_ps(x, _mm_setzero_ps()), _mm_set1_ps(-0.)),
    );
    let a = _mm_andnot_ps(_mm_set1_ps(-0.), x);
    let t = _mm_add_ps(
        _mm_set1_ps(0.230389),
        _mm_mul_ps(_mm_set1_ps(0.078108), _mm_mul_ps(a, a)),
    );
    let t = _mm_add_ps(_mm_set1_ps(0.278393), _mm_mul_ps(t, a));
    let t = _mm_add_ps(one, _mm_mul_ps(t, a));
    let t = _mm_mul_ps(t, t);
    _mm_sub_ps(sign, _mm_div_ps(sign, _mm_mul_ps(t, t)))
}

#[inline]
#[target_feature(enable = "sse2")]
fn integral(x: __m128, extent: f32, scale: f32) -> __m128 {
    let half = _mm_set1_ps(0.5);
    let edge = |dx| {
        _mm_add_ps(
            half,
            _mm_mul_ps(half, erf(_mm_mul_ps(dx, _mm_set1_ps(scale)))),
        )
    };
    let d = _mm_set1_ps(extent);
    _mm_sub_ps(edge(_mm_add_ps(x, d)), edge(_mm_sub_ps(x, d)))
}

#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn normalized(bytes: __m128i) -> __m128 {
    // 341 * 255 < 2^24. The first product is exact and the rounded
    // reciprocal of 86955 gives the same f32 as byte / 255 for every
    // byte. A single multiplication by 1/255 is not equivalent.
    let scaled = _mm_mul_ps(_mm_cvtepi32_ps(bytes), _mm_set1_ps(341.));
    _mm_mul_ps(scaled, _mm_set1_ps(1. / (341. * 255.)))
}

#[inline]
#[target_feature(enable = "sse2")]
fn over(rgb: __m128i, density: __m128, color: Px) -> __m128i {
    let unit = _mm_set1_ps(255.);
    let alpha = _mm_mul_ps(_mm_set1_ps(color.a), density);
    let keep = _mm_sub_ps(_mm_set1_ps(1.), alpha);
    let channel = |bytes, c| {
        let v = _mm_and_si128(bytes, _mm_set1_epi32(255));
        let dst = normalized(v);
        let src = _mm_mul_ps(_mm_set1_ps(c), density);
        let mixed = _mm_add_ps(src, _mm_mul_ps(dst, keep));
        let rounded = _mm_add_ps(_mm_mul_ps(mixed, unit), _mm_set1_ps(0.5));
        _mm_cvttps_epi32(_mm_min_ps(unit, _mm_max_ps(rounded, _mm_setzero_ps())))
    };
    let b = channel(rgb, color.b);
    let g = _mm_slli_epi32::<8>(channel(_mm_srli_epi32::<8>(rgb), color.g));
    let r = _mm_slli_epi32::<16>(channel(_mm_srli_epi32::<16>(rgb), color.r));
    let out = _mm_or_si128(
        _mm_set1_epi32(-0x1000000),
        _mm_or_si128(r, _mm_or_si128(g, b)),
    );
    let skip = _mm_castps_si128(_mm_cmple_ps(alpha, _mm_set1_ps(0.0005)));
    _mm_or_si128(_mm_and_si128(skip, rgb), _mm_andnot_si128(skip, out))
}

pub(super) fn exterior(
    row: &ShadowRow,
    color: Px,
    straight: f32,
    start: usize,
    columns: &[f32],
    dst: &mut [u32],
    save: Option<&mut [f32]>,
) {
    // SAFETY: this module is compiled only on x86-64 targets with SSE2.
    unsafe { shade(row, color, straight, start, columns, dst, save) }
}

/// Blend a translated mask against this frame's pixels, in four-pixel groups.
pub(super) fn blend(color: Px, weights: &[f32], pixels: &mut [u32]) {
    for (w, dst) in weights.chunks_exact(4).zip(pixels.chunks_exact_mut(4)) {
        // SAFETY: both chunks hold four lanes and the module requires SSE2.
        unsafe {
            let density = _mm_loadu_ps(w.as_ptr());
            let p = dst.as_mut_ptr().cast();
            _mm_storeu_si128(p, over(_mm_loadu_si128(p), density, color));
        }
    }
}

#[target_feature(enable = "sse2")]
fn shade(
    row: &ShadowRow,
    color: Px,
    straight: f32,
    start: usize,
    columns: &[f32],
    dst: &mut [u32],
    mut save: Option<&mut [f32]>,
) {
    let mut remember = |index: usize, density: __m128| {
        if let Some(saved) = save.as_deref_mut() {
            let group = &mut saved[index * 4..][..4];
            // SAFETY: the checked slice has four f32 lanes. No alignment required.
            unsafe { _mm_storeu_ps(group.as_mut_ptr(), density) };
        }
    };
    debug_assert_eq!(columns.len(), dst.len());
    debug_assert_eq!(columns.len() % 4, 0);
    let step = _mm_set1_ps(row.step);
    let weights = row.weight.map(|w| _mm_set1_ps(w));
    if row.uniform_extent && row.extent[0] == straight {
        for (j, (col, pixels)) in columns
            .chunks_exact(4)
            .zip(dst.chunks_exact_mut(4))
            .enumerate()
        {
            // SAFETY: one four-float input and four disjoint output words.
            unsafe {
                let horizontal = _mm_loadu_ps(col.as_ptr());
                let mut density = _mm_setzero_ps();
                for weight in weights {
                    density = _mm_add_ps(density, _mm_mul_ps(_mm_mul_ps(horizontal, weight), step));
                }
                remember(j, density);
                let p = pixels.as_mut_ptr().cast();
                _mm_storeu_si128(p, over(_mm_loadu_si128(p), density, color));
            }
        }
        return;
    }
    for (j, (col, pixels)) in columns
        .chunks_exact(4)
        .zip(dst.chunks_exact_mut(4))
        .enumerate()
    {
        // SAFETY: the two exact chunks contain four initialized lanes each.
        // Unaligned loads and stores have no pointer alignment requirement.
        let flat = unsafe { _mm_loadu_ps(col.as_ptr()) };
        let mut density = _mm_setzero_ps();
        let px = _mm_add_ps(
            _mm_set1_ps((start + j * 4) as f32),
            _mm_set_ps(3.5, 2.5, 1.5, 0.5),
        );
        let x = _mm_sub_ps(px, _mm_set1_ps(row.center_x));
        for (i, weight) in weights.iter().enumerate() {
            let h = if row.extent[i] == straight {
                flat
            } else {
                integral(x, row.extent[i], row.erf_scale)
            };
            density = _mm_add_ps(density, _mm_mul_ps(_mm_mul_ps(h, *weight), step));
        }
        remember(j, density);
        // SAFETY: pixels is an exclusive four-word chunk, still in bounds.
        unsafe {
            let p = pixels.as_mut_ptr().cast();
            _mm_storeu_si128(p, over(_mm_loadu_si128(p), density, color));
        }
    }
}

#[cfg(test)]
#[test]
fn every_normalized_byte_matches_scalar_division_exactly() {
    for base in (0i32..256).step_by(4) {
        let mut values = [0f32; 4];
        // SAFETY: this module requires SSE2. The destination has four floats.
        unsafe {
            let v = _mm_setr_epi32(base, base + 1, base + 2, base + 3);
            _mm_storeu_ps(values.as_mut_ptr(), normalized(v));
        }
        for (i, v) in values.into_iter().enumerate() {
            assert_eq!(v.to_bits(), (((base + i as i32) as f32) / 255.).to_bits());
        }
    }
}
