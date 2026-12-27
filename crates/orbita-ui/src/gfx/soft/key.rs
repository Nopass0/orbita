//! Frame comparison keys for software rendering. No scene cache or
//! allocation, and every segment of a referenced path participates.
use super::{Instance, Kind};

/// Feed the fixed GPU fields in order without a run-time array of
/// references on the compositor's hot path.
pub(super) fn inst_hash(inst: &Instance, segs: &[[f32; 4]]) -> u64 {
    #[inline(always)]
    fn quad(h: u64, v: &[f32; 4]) -> u64 {
        // Keep the exact FNV-1a word order, including signed zeros and NaNs.
        const PRIME: u64 = 0x0100_0000_01b3;
        let h = (h ^ v[0].to_bits() as u64).wrapping_mul(PRIME);
        let h = (h ^ v[1].to_bits() as u64).wrapping_mul(PRIME);
        let h = (h ^ v[2].to_bits() as u64).wrapping_mul(PRIME);
        (h ^ v[3].to_bits() as u64).wrapping_mul(PRIME)
    }

    let path = inst.params[0] as u32 == Kind::Path as u32;
    let mut seg = inst.seg;
    if path {
        // Shifting a path in the segment arena does not change its geometry.
        seg[0] = 0.0;
    }
    let mut h = 0xcbf2_9ce4_8422_2325;
    h = quad(h, &inst.rect);
    h = quad(h, &inst.radii);
    h = quad(h, &inst.color0);
    h = quad(h, &inst.color1);
    h = quad(h, &inst.color2);
    h = quad(h, &inst.border);
    h = quad(h, &inst.params);
    h = quad(h, &inst.grad0);
    h = quad(h, &inst.grad1);
    h = quad(h, &inst.clip);
    h = quad(h, &inst.extra);
    h = quad(h, &inst.uv);
    h = quad(h, &seg);
    if path {
        let start = inst.seg[0] as usize;
        let available = segs.get(start..).unwrap_or_default();
        let count = (inst.seg[1] as usize).min(available.len());
        // Every segment participates, including the interior of complex icons.
        for segment in &available[..count] {
            h = quad(h, segment);
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(inst: &Instance, segments: &[[f32; 4]]) -> u64 {
        // Explicit field list ensures changes to the instance format
        // also require a decision about the renderer's comparison key.
        let Instance {
            rect,
            radii,
            color0,
            color1,
            color2,
            border,
            params,
            grad0,
            grad1,
            clip,
            extra,
            uv,
            mut seg,
        } = *inst;
        let path = params[0] as u32 == Kind::Path as u32;
        let start = seg[0] as usize;
        let count = if path {
            seg[0] = 0.;
            seg[1] as usize
        } else {
            0
        };
        [
            rect, radii, color0, color1, color2, border, params, grad0, grad1, clip, extra, uv, seg,
        ]
        .iter()
        .chain(segments.iter().skip(start).take(count))
        .flatten()
        .fold(0xcbf2_9ce4_8422_2325, |h, n| {
            (h ^ u64::from(n.to_bits())).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn exact_field_and_segment_order_including_truncation_and_float_bits() {
        let segments: [[f32; 4]; 43] =
            core::array::from_fn(|i| [i as f32, -0.0, f32::from_bits(0x7fc0_0001), 0.1]);
        let mut next = 0u32;
        let mut field = || {
            core::array::from_fn(|_| {
                next = next.wrapping_mul(1664525).wrapping_add(1013904223);
                f32::from_bits(next)
            })
        };
        let mut inst = Instance {
            rect: field(),
            radii: field(),
            color0: field(),
            color1: field(),
            color2: field(),
            border: field(),
            params: field(),
            grad0: field(),
            grad1: field(),
            clip: field(),
            extra: field(),
            uv: field(),
            seg: field(),
        };
        for kind in [0., 1., 2., 3., 4., 5., -0.] {
            inst.params[0] = kind;
            for start in [0., 7., 42., 43., f32::MAX] {
                for count in [0., 1., 10., 43., 199., f32::MAX] {
                    inst.seg[0] = start;
                    inst.seg[1] = count;
                    assert_eq!(inst_hash(&inst, &segments), reference(&inst, &segments));
                }
            }
        }
    }

    #[test]
    fn relocating_a_path_preserves_key_until_one_interior_edge_moves() {
        let mut lines = [[1., 3., 9., 7.]; 20];
        let mut p = Instance::default();
        p.params[0] = Kind::Path as u32 as f32;
        p.seg[1] = 10.;
        let first = inst_hash(&p, &lines);
        p.seg[0] = 10.;
        assert_eq!(inst_hash(&p, &lines), first);
        lines[18][2] = 9.5;
        assert_ne!(inst_hash(&p, &lines), first);
    }
}
