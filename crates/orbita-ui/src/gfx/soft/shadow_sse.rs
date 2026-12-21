//! Four independent exterior shadow samples. Preserve the scalar order of
//! operations including division by 255 and the four weighted additions.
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
fn over(rgb: __m128i, density: __m128, color: Px) -> __m128i {
    let unit = _mm_set1_ps(255.);
    let alpha = _mm_mul_ps(_mm_set1_ps(color.a), density);
    let keep = _mm_sub_ps(_mm_set1_ps(1.), alpha);
    let channel = |bytes, c| {
        let v = _mm_and_si128(bytes, _mm_set1_epi32(255));
        let dst = _mm_div_ps(_mm_cvtepi32_ps(v), unit);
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
) {
    // SAFETY: this module is compiled only on x86-64 targets with SSE2.
    unsafe { shade(row, color, straight, start, columns, dst) }
}

#[target_feature(enable = "sse2")]
fn shade(
    row: &ShadowRow,
    color: Px,
    straight: f32,
    start: usize,
    columns: &[f32],
    dst: &mut [u32],
) {
    debug_assert_eq!(columns.len(), dst.len());
    debug_assert_eq!(columns.len() % 4, 0);
    let step = _mm_set1_ps(row.step);
    let weights = row.weight.map(|w| _mm_set1_ps(w));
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
        // SAFETY: pixels is an exclusive four-word chunk, still in bounds.
        unsafe {
            let p = pixels.as_mut_ptr().cast();
            _mm_storeu_si128(p, over(_mm_loadu_si128(p), density, color));
        }
    }
}
