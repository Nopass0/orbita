extern crate std;
use super::super::{TargetRows, unpack};
use super::*;
use alloc::vec;

fn gradient(width: usize, height: usize, horizontal: bool, drift: f32, stop: f32) -> Instance {
    let (x, y) = (
        if horizontal { width as f32 } else { drift },
        if horizontal { drift } else { height as f32 },
    );
    Instance {
        color0: [1., 0.1, 0., 1.],
        color1: [0.39, 0.98, 0.5, 1.],
        color2: [0.82, 0., 0.99, 1.],
        grad0: [1., 3.25, 1.5, stop],
        grad1: [x + 3.25, y + 1.5, 1., 0.],
        ..Default::default()
    }
}

fn generic(inst: &Instance, r: Rect, target: &mut [u32], stride: usize) {
    for y in r.y as usize..r.bottom() as usize {
        for x in r.x as usize..r.right() as usize {
            let i = y * stride + x;
            let src = paint_at(inst, x as f32 + 0.5, y as f32 + 0.5);
            target[i] = pack(src.over(unpack(target[i])));
        }
    }
}

#[test]
fn opaque_axes_match_generic_on_clipped_rows_and_column_remainders() {
    let w = 289;
    let h = 52;
    let stride = 301;
    let r = Rect::new(8., 3., 274., 45.);
    for horizontal in [false, true] {
        for drift in [0., -0.00032, 0.000015] {
            for stop in [0., 0.2, 0.53, 1.] {
                for reverse in [false, true] {
                    let mut i = gradient(w, h, horizontal, drift, stop);
                    if reverse {
                        core::mem::swap(&mut i.grad0[1], &mut i.grad1[0]);
                        core::mem::swap(&mut i.grad0[2], &mut i.grad1[1]);
                    }
                    let mut expected = vec![0x219faef2; stride * h];
                    let mut pixels = expected.clone();
                    generic(&i, r, &mut expected, stride);
                    // Worker sees only its own rows of the destination.
                    let mut out = TargetRows {
                        pixels: &mut pixels[3 * stride..48 * stride],
                        offset: 3 * stride,
                    };
                    assert!(fill(&i, r, &mut out, stride.into()));
                    assert_eq!(pixels, expected);
                }
            }
        }
    }
}

#[test]
fn translucent_radial_and_oblique_paints_are_left_to_the_generic_compositor() {
    let mut pixels = [0xa0306048; 32 * 32];
    let r = Rect::new(0., 0., 32., 32.);
    for which in 0..6 {
        let mut i = gradient(32, 32, true, 0., 0.5);
        match which {
            0 => i.grad0[0] = 2.,
            1 => i.grad1[1] += 6.,
            2 => i.color0[3] = 0.99999,
            3 => i.color1[3] = 0.,
            4 => i.color2[3] = 0.09,
            _ => i.grad1[0] = f32::INFINITY,
        }
        assert!(!fill(&i, r, &mut pixels[..], 32.into()));
        assert!(pixels.iter().all(|x| *x == 0xa0306048));
    }
}

#[test]
#[ignore = "manual CPU comparison for native software rendering"]
fn compare_opaque_gradients() {
    use core::hint::black_box;
    use std::time::Instant;
    for (w, h, horizontal, drift) in [
        (480, 228, false, 0.),
        (480, 1040, false, -0.00009),
        (640, 360, true, 0.00003),
        (1920, 1080, false, -0.00012),
    ] {
        let i = gradient(w, h, horizontal, drift, 0.52);
        let mut pixels = vec![0xff8191a1; w * h];
        let rect = Rect::new(0., 0., w as f32, h as f32);
        for optimized in [false, true] {
            let mut samples = [0u128; 9];
            for t in &mut samples {
                let start = Instant::now();
                if optimized {
                    assert!(fill(black_box(&i), rect, black_box(&mut pixels[..]), w.into()));
                } else {
                    generic(black_box(&i), rect, black_box(&mut pixels[..]), w);
                }
                *t = start.elapsed().as_nanos();
                black_box(&pixels);
            }
            samples.sort_unstable();
            std::println!("{w}x{h} optimized={optimized} median={} ns", samples[4]);
        }
    }
}
