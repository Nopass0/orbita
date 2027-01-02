//! Per-frame AP raster evidence for one confirmed Win64 result.
//! Ignore pointer-only updates and never infer the cost from interval maxima.
use super::{Presentation, fmt, valid};

/// The renderer coalesces its own damage list to at most twelve rectangles.
/// Keep the exact pre-cursor regions on the worker, without heap allocation.
#[derive(Clone, Copy)]
pub(in super::super) struct Damage {
    size: [u32; 2],
    rects: [[u32; 4]; 12],
    count: usize,
    pixels: usize,
}

impl Damage {
    /// Require the same integral screen-space bounds consumed by the painters.
    pub(in super::super) fn measure(
        size: [u32; 2],
        regions: impl Iterator<Item = [f32; 4]>,
    ) -> Option<Self> {
        let mut out = Self {
            size,
            rects: [[0; 4]; 12],
            count: 0,
            pixels: 0,
        };
        for rect in regions {
            let ints = rect.map(|n| n as u32);
            let [x, y, w, h] = ints;
            if ints.map(|n| n as f32) != rect
                || w == 0
                || h == 0
                || x.checked_add(w)? > size[0]
                || y.checked_add(h)? > size[1]
            {
                return None;
            }
            *out.rects.get_mut(out.count)? = ints;
            out.count += 1;
            out.pixels = out
                .pixels
                .checked_add((w as usize).checked_mul(h as usize)?)?;
        }
        (out.count > 0).then_some(out)
    }
}

/// A local copy taken when the BSP presents this exact raster job.
#[derive(Clone, Copy)]
pub(in super::super) struct Raster {
    pub(in super::super) frame: f64,
    pub(in super::super) marks: [f64; 8],
    pub(in super::super) dirty: Damage,
    pub(in super::super) pixels: usize,
    pub(in super::super) copies: usize,
    pub(in super::super) copy_pixels: usize,
    pub(in super::super) workers: usize,
    pub(in super::super) items: usize,
}

struct Record<'a>(&'a Presentation, Raster);

impl Presentation {
    /// Tie the AP phases to the confirmed output, rejecting partial records
    /// and incomparable clocks between CPU cores.
    pub(in super::super) fn raster(&self, cost: Raster) -> Option<impl fmt::Display> {
        if cost.frame.to_bits() != self.painted.output.frame.to_bits()
            || cost.pixels != cost.dirty.pixels
            || cost.copies < cost.dirty.count
            || cost.copy_pixels < cost.pixels
            || cost.workers == 0
            || cost.items == 0
        {
            return None;
        }
        let mut prior = self.painted.drawn;
        for at in cost.marks {
            if !valid(at) || at < prior || at > self.submitted {
                return None;
            }
            prior = at;
        }
        Some(Record(self, cost))
    }
}

impl fmt::Display for Record<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let us = |t: f64| (t * 1_000_000.) as u64;
        let request = self.0.painted.output.approval;
        let cost = &self.1;
        let [
            recorded,
            queued,
            start,
            prepared,
            painted,
            finished,
            copying,
            copied,
        ] = cost.marks.map(us);
        let dirty = &cost.dirty;
        let [width, height] = dirty.size;
        write!(
            f,
            "win-raster: window={} sequence={} frame_us={} recorded_us={recorded} queued_us={queued} start_us={start} prepared_us={prepared} painted_us={painted} finished_us={finished} copying_us={copying} copied_us={copied} submitted_us={} width={width} height={height} workers={} items={} regions={} pixels={} copies={} copy_pixels={}",
            request.window,
            request.sequence,
            us(cost.frame),
            us(self.0.submitted),
            cost.workers,
            cost.items,
            dirty.count,
            cost.pixels,
            cost.copies,
            cost.copy_pixels
        )?;
        for [x, y, w, h] in &dirty.rects[..dirty.count] {
            write!(f, " area={x},{y},{w},{h}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "cost_tests.rs"]
mod tests;
