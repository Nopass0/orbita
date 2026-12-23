//! Explicitly opt-in, synchronous scanout checks for headless VirGL tests.
//! Neither pixel readback nor its scratch allocation is built into release
//! kernels unless they opt into the virgl-readback-smoke test feature.

use super::{FLAG_FENCE, GpuError, Vec, VirtioGpu, hdr, put};

const CMD_RESOURCE_DETACH_BACKING: u32 = 0x0107;
const CMD_TRANSFER_FROM_HOST_3D: u32 = 0x0206;

/// Measurements of three exact RGB colors in the finished BGRA8 texture.
/// Only counts and bounds leave the driver, never the framebuffer bytes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FixturePixels {
    /// Width of the longest span delimited by runs of the first marker.
    pub width: usize,
    /// Rows from the first to the last such span, inclusive.
    pub height: usize,
    /// Number of exact matches of each RGB marker, alpha ignored.
    pub counts: [usize; 3],
}

/// Opaque equality comparison for a pair of finished test scenes. Width and
/// every BGRA byte participate; callers cannot export the underlying pixels.
#[derive(PartialEq, Eq)]
pub struct FixtureScene {
    width: u32,
    pixels: Vec<u32>,
}

fn pixel_len(w: u32, h: u32) -> Option<usize> {
    if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || w * h > 4096 * 2160 {
        return None;
    }
    Some((w * h) as usize)
}

fn transfer(ctx: u32, res: u32, w: u32, h: u32, fence: u64) -> Vec<u8> {
    let mut req = Vec::with_capacity(72);
    hdr(&mut req, CMD_TRANSFER_FROM_HOST_3D, FLAG_FENCE, fence, ctx);
    put(&mut req, &[0, 0, 0, w, h, 1]);
    req.extend_from_slice(&0u64.to_le_bytes());
    put(&mut req, &[res, 0, w * 4, 0]);
    req
}

fn measure(pixels: &[u32], width: usize, colors: [u32; 3]) -> FixturePixels {
    let mut out = FixturePixels::default();
    let mut top = None;
    for (y, row) in pixels.chunks_exact(width).enumerate() {
        let mut start = None;
        let mut last = 0;
        let mut run = 0;
        for (x, pixel) in row.iter().enumerate() {
            let rgb = pixel & 0x00ff_ffff;
            if rgb == colors[0] {
                out.counts[0] += 1;
                run += 1;
                // Require runs at both edges so that stray matching pixels
                // in the wallpaper cannot widen the measured media plane.
                if run >= 8 {
                    start.get_or_insert(x + 1 - run);
                    last = x + 1;
                }
            } else {
                run = 0;
                out.counts[1] += usize::from(rgb == colors[1]);
                out.counts[2] += usize::from(rgb == colors[2]);
            }
        }
        if let Some(left) = start.filter(|&left| last - left > 240) {
            out.width = out.width.max(last - left);
            out.height = y + 1 - *top.get_or_insert(y);
        }
    }
    out
}

impl VirtioGpu {
    /// Probe an otherwise unbacked BGRA8 scene after the renderer has finished.
    /// Use exclusively in a test guest. A failed probe must not be retried:
    /// loss of device ownership can require pinning the single scratch buffer.
    pub fn probe_scene(
        &mut self,
        ctx: u32,
        res: u32,
        w: u32,
        h: u32,
        colors: [u32; 3],
    ) -> Result<FixturePixels, &'static str> {
        let frame = self.fixture_scene(ctx, res, w, h)?;
        Ok(measure(&frame.pixels, w as usize, colors))
    }

    /// Capture one unbacked BGRA8 test scene for an exact comparison with
    /// a subsequent reference render. Never retry after a failed transfer.
    pub fn fixture_scene(
        &mut self,
        ctx: u32,
        res: u32,
        w: u32,
        h: u32,
    ) -> Result<FixtureScene, &'static str> {
        let n = pixel_len(w, h).ok_or("dimensions")?;
        self.wait().map_err(|_| "drain")?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(n).map_err(|_| "allocation")?;
        pixels.resize(n, 0u32);
        let transfer = transfer(ctx, res, w, h, self.fence);
        self.fence += 1;
        let mut detach = Vec::with_capacity(32);
        hdr(&mut detach, CMD_RESOURCE_DETACH_BACKING, 0, 0, 0);
        put(&mut detach, &[res, 0]);
        if let Err(error) = self.attach_backing(res, pixels.as_mut_ptr() as u64, (n * 4) as u32) {
            // A device rejection (e.g. resource already backed) must never
            // cause a detach of somebody else's live resource.
            if !matches!(error, GpuError::Device(_)) {
                core::mem::forget(pixels);
            }
            return Err("attach");
        }
        let result = self.expect_ok(transfer).map_err(|_| "transfer");
        // Even a timeout can leave the host using the backing. Do not free
        // or inspect it until a detach has been positively acknowledged.
        if self.expect_ok(detach).is_err() {
            core::mem::forget(pixels);
            return Err("detach");
        }
        result?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
        Ok(FixtureScene { width: w, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::virtio_gpu::alloc::vec;

    #[test]
    fn limits_scratch_and_encodes_fenced_full_bgra_texture() {
        for (w, h) in [(0, 2), (1, 0), (u32::MAX, 1), (4096, 2161), (4097, 1)] {
            assert_eq!(pixel_len(w, h), None);
        }
        assert_eq!(pixel_len(3440, 1440), Some(3440 * 1440));
        let wire = transfer(13, 27, 3440, 1440, 0x1_0000_0002);
        let words: Vec<_> = wire
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        assert_eq!(
            words,
            [
                0x206, 1, 2, 1, 13, 0, 0, 0, 0, 3440, 1440, 1, 0, 0, 27, 0, 13760, 0
            ]
        );
    }

    #[test]
    fn reference_comparison_covers_every_channel_order_and_dimensions() {
        let scene = |width, pixels| FixtureScene { width, pixels };
        let original = scene(2, vec![0x40112233, 0x40112244]);
        assert!(original == scene(2, vec![0x40112233, 0x40112244]));
        assert!(original != scene(1, vec![0x40112233, 0x40112244]));
        assert!(original != scene(2, vec![0x40112244, 0x40112233]));
        assert!(original != scene(2, vec![0x40112233, 0x41112244]));
        assert!(original != scene(2, vec![0x40112233, 0x40112245]));
    }

    #[test]
    fn background_alone_never_confirms_style_and_script() {
        let colors = [0x101c34, 0x1b3154, 0x50bd79];
        let mut scene = vec![0u32; 400 * 40];
        for row in scene.chunks_exact_mut(400).take(38).skip(3) {
            row[0..7].fill(colors[0]);
            row[15..346].fill(colors[0] | 0xff00_0000);
        }
        let blank = measure(&scene, 400, colors);
        assert_eq!((blank.width, blank.height), (331, 35));
        assert_eq!(blank.counts, [338 * 35, 0, 0]);
        for row in scene.chunks_exact_mut(400).take(30).skip(10) {
            row[40..120].fill(colors[1]);
            row[125..225].fill(colors[2]);
        }
        let full = measure(&scene, 400, colors);
        assert_eq!((full.width, full.height), (331, 35));
        assert_eq!(full.counts, [338 * 35 - 3600, 1600, 2000]);
    }
}
