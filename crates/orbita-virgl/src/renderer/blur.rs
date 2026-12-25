//! Back-propagate the visible glass bounds through all three downsample
//! passes. Texture coordinates and the viewport stay full size, so clipping
//! a draw never changes the bilinear footprint of the remaining fragments.
use super::{Instance, Kind};

/// Source texture at level zero and render targets at levels one to three.
pub(super) type Regions = [[u32; 4]; 4];

fn source_bounds(rect: [u32; 4], dst: [u32; 2], src: [u32; 2]) -> [u32; 4] {
    // The final glass shader shifts by six screen pixels (<= 0.75 texel
    // at 1/8 scale). Each downsample shifts by one source texel. Include
    // another texel for linear filtering and one for raster roundoff.
    const PAD: u32 = 3;
    let mut out = [0; 4];
    for axis in 0..2 {
        let (from, to) = (dst[axis], src[axis]);
        out[axis] = (rect[axis] * to / from).saturating_sub(PAD);
        out[axis + 2] = ((rect[axis + 2] * to).div_ceil(from) + PAD).min(to);
    }
    out
}

/// Return no clipping plan if the target is outside the scissor protocol,
/// the display list is malformed or the entire screen is already covered.
pub(super) fn regions(w: u32, h: u32, draws: &[Instance]) -> Option<Regions> {
    if !(1..=65535).contains(&w) || !(1..=65535).contains(&h) {
        return None;
    }
    let mut glass = [w, h, 0, 0];
    for inst in draws.iter().filter(|i| i.params[0] == Kind::Backdrop as u32 as f32) {
        if !inst.rect.iter().chain(&inst.clip).all(|x| x.is_finite()) {
            return None;
        }
        let [x, y, width, height] = inst.rect;
        let [l, t, r, b] = inst.clip;
        // The UI shader pads its quads and anti-aliases clip edges.
        // A refracting edge can read further than the ordinary four
        // downsample taps. Include the maximum c*(2.2 - 1.2*c) plus AA.
        let pad = if inst.params[2] > 0. {
            let depth = inst.extra[2];
            if !(0.0..=8192.).contains(&depth) { return None; }
            1. + libm::ceilf(depth * 1.01)
        } else { 1. };
        let x0 = (x.max(l) - pad) as u32;
        let y0 = (y.max(t) - pad) as u32;
        let x1 = (((x + width).min(r) + pad + 1.) as u32).min(w);
        let y1 = (((y + height).min(b) + pad + 1.) as u32).min(h);
        if x0 < x1 && y0 < y1 {
            glass = [glass[0].min(x0), glass[1].min(y0), glass[2].max(x1), glass[3].max(y1)];
        }
    }
    if glass[0] >= glass[2] || glass[1] >= glass[3] {
        return None;
    }
    let sizes = [1, 2, 4, 8].map(|d| [(w / d).max(1), (h / d).max(1)]);
    let mut bounds = [[0; 4]; 4];
    bounds[3] = source_bounds(glass, sizes[0], sizes[3]);
    for i in (0..3).rev() {
        bounds[i] = source_bounds(bounds[i + 1], sizes[i + 1], sizes[i]);
    }
    (bounds[0] != [0, 0, w, h]).then_some(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(rect: [f32; 4]) -> Instance {
        let mut inst = Instance::default();
        inst.params[0] = Kind::Backdrop as u32 as f32;
        inst.rect = rect;
        inst.clip = [0., 0., 65535., 65535.];
        inst
    }

    #[test]
    fn covers_odd_pyramids_and_all_bilinear_taps_near_edges() {
        for (w, h) in [(3440, 1440), (1919, 1079), (641, 401), (65535, 65535)] {
            let right = w as f32;
            let draws = [panel([0., -8., 80., 40.]), panel([right - 140.5, 10., 166., 42.])];
            let bounds = regions(w, h, &draws).unwrap();
            assert_eq!(bounds[0][0], 0);
            assert_eq!(bounds[0][2], w);
            assert!(bounds[0][3] < h / 2, "{bounds:?}");
            let sizes = [1, 2, 4, 8].map(|d| [(w / d).max(1), (h / d).max(1)]);
            for axis in 0..2 {
                for (level, output) in [(3, [0, 0, w, 53]), (2, bounds[3]), (1, bounds[2]), (0, bounds[1])] {
                    let from = sizes[(level + 1) % 4][axis] as f64;
                    let to = sizes[level][axis] as f64;
                    let step = if level == 3 { 6. * to / from } else { 1. };
                    for pos in [output[axis], output[axis + 2] - 1] {
                        for shift in [-step, step] {
                            let coord = (pos as f64 + 0.5) * to / from - 0.5 + shift;
                            for tap in [coord.floor(), coord.floor() + 1.] {
                                let texel = tap.clamp(0., to - 1.) as u32;
                                assert!((bounds[level][axis]..bounds[level][axis + 2]).contains(&texel));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn refracting_edges_expand_all_capture_levels() {
        let mut control = panel([702., 454., 154., 62.]);
        let ordinary = regions(1920, 1080, &[control]).unwrap();
        control.params[2] = 1.;
        control.extra[2] = 42.;
        let optical = regions(1920, 1080, &[control]).unwrap();
        for i in 0..4 {
            assert!(optical[i][0] < ordinary[i][0]);
            assert!(optical[i][1] < ordinary[i][1]);
            assert!(optical[i][2] > ordinary[i][2]);
            assert!(optical[i][3] > ordinary[i][3]);
        }
        control.extra[2] = f32::NAN;
        assert!(regions(1920, 1080, &[control]).is_none());
    }

    #[test]
    fn falls_back_for_unrepresentable_and_full_captures() {
        let full = panel([0., 0., 3440., 1440.]);
        assert!(regions(3440, 1440, &[full]).is_none());
        assert!(regions(3440, 1440, &[]).is_none());
        assert!(regions(65536, 1440, &[full]).is_none());
        assert!(regions(0, 1440, &[full]).is_none());
        let mut clipped = full;
        clipped.clip = [920., 570., 1190., 640.];
        let [l, t, r, b] = regions(3440, 1440, &[clipped]).unwrap()[0];
        assert!(l > 0 && t > 0 && r < 1440 && b < 850);
        clipped.rect[2] = f32::NAN;
        assert!(regions(3440, 1440, &[clipped]).is_none());
    }
}
