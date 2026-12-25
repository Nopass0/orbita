//! Alternate single / parallel order in the same guest. No frame upload,
//! planning or framebuffer comparisons are in the measured interval.
use super::{Bands, Clock, Pool, RasterScratch};
use crate::arch::time::ticks;
use alloc::vec;
use core::sync::atomic::{AtomicBool, Ordering};

static COMPLETE: AtomicBool = AtomicBool::new(false);
const WARM: usize = 4;
const COUNT: usize = 24;

pub(super) fn compare(bands: &Bands<'_>, workers: &mut Pool, clock: &Clock) {
    if COMPLETE.swap(true, Ordering::Relaxed) {
        return;
    }
    let frame = bands.p.frame();
    let area = (frame.width * frame.height) as usize;
    let mut baseline = vec![0u32; area];
    let mut parallel = vec![0u32; area];
    let mut plain = RasterScratch::default();
    let mut shared = RasterScratch::default();
    let mut samples = [[0u64; COUNT]; 2];
    assert_eq!(bands.dirty.w * bands.dirty.h, frame.width * frame.height);
    log!("ARM64 raster start cpus={} pixels={area}", workers.count());
    for n in 0..WARM + COUNT {
        // Different sentinel values also detect skipped spans.
        baseline.fill(0x00551293);
        parallel.fill(0x00aaf90d);
        for pass in 0..2 {
            let mode = (pass + n) % 2;
            let before = ticks();
            if mode == 0 {
                bands.compose(&mut baseline, &mut plain, None, clock, || {});
            } else {
                bands.compose(&mut parallel, &mut shared, Some(workers), clock, || {});
            }
            let elapsed = ticks() - before;
            if n >= WARM {
                samples[mode][n - WARM] = elapsed.saturating_mul(1_000_000) / clock.hz;
            }
        }
        if baseline != parallel {
            let index = baseline
                .iter()
                .zip(&parallel)
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "raster mismatch pass={n} pixel={index} one={:08x} many={:08x}",
                baseline[index], parallel[index]
            );
        }
    }
    for (mode, values) in ["one", "parallel"].iter().zip(&mut samples) {
        log!("ARM64 raster {mode} us={values:?}");
    }
    log!("ARM64_RASTER_PASS count={COUNT} warm={WARM} pixels={area}");
}
