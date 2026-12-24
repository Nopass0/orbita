//! Vulkan computes the display list. The existing scanout and the VirGL
//! fallback share the same render target, even after a resize.
use super::*;
use orbita_hw::virtio_gpu::venus::{Dispatch, Render, Write};
use orbita_virgl::renderer::compute::{Outcome, Scene, Tiles};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Renderer {
    Firmware,
    Virtio2d,
    Virgl,
    Vulkan,
}

#[derive(Default)]
pub(super) struct Compositor {
    tiles: Tiles,
    passes: Vec<Dispatch>,
    output: Vec<u32>,
    attached: Option<u32>,
    refresh: bool,
    retired: bool,
    pub(super) adapter: Option<String>,
    /// Frames, skipped frames, readback pixels, transferred texture bytes.
    counters: [u64; 4],
}

impl Compositor {
    pub(super) fn take_counters(&mut self) -> [u64; 4] {
        core::mem::take(&mut self.counters)
    }

    pub(super) fn released(&mut self, res: u32, success: bool) {
        if self.attached == Some(res) {
            if !success {
                // A failed detach cannot transfer DMA ownership to the heap.
                core::mem::forget(core::mem::take(&mut self.output));
                self.retired = true;
            }
            self.attached = None;
        }
    }
}

impl VirglDevice {
    pub(super) fn compute(&mut self, target: u32, scene: Scene<'_>) -> Result<Outcome, String> {
        let state = &mut self.compositor;
        if state.retired || !self.gpu.has_venus_display() {
            return Ok(Outcome::Fallback);
        }
        if state.attached.is_none() || state.refresh {
            state.tiles.invalidate();
        }
        if !state.tiles.prepare(&scene) {
            state.refresh = true;
            return Ok(Outcome::Fallback);
        }
        let [w, h] = scene.size;
        if state
            .attached
            .is_some_and(|id| id != target || state.output.len() != (w * h) as usize)
        {
            state.retired = true;
            return Ok(Outcome::Fallback);
        }
        state.output.resize((w * h) as usize, 0);
        let [left, top, width, height] = state.tiles.update();
        if width == 0 || height == 0 {
            state.counters[1] += 1;
            return Ok(Outcome::Unchanged);
        }
        state.passes.clear();
        state
            .tiles
            .dispatches(|groups, selector| state.passes.push(Dispatch { groups, selector }));
        let mut writes = Vec::new();
        scene
            .images
            .uploads(state.attached.is_none() || state.refresh, |offset, data| {
                writes.push(Write { offset, data })
            });
        let frame = Render {
            scene: state.tiles.words(),
            texture: &writes,
            uniform: state.tiles.uniform(),
            update: state.tiles.update(),
            passes: &state.passes,
        };
        // SAFETY: only the checked tile builder and firmware-compiled shader
        // produce these layouts. The backing never changes during a transfer.
        let rendered = unsafe { self.gpu.render_venus(frame, &mut state.output) };
        if let Err(error) = rendered {
            state.retired = true;
            println!("Orbita OS: Venus frame failed: {error:?}");
            if error.lost_queue() {
                return Err(err(error));
            }
            return Ok(Outcome::Fallback);
        }
        if state.attached.is_none() {
            self.gpu
                .attach_backing(
                    target,
                    state.output.as_ptr() as u64,
                    (state.output.len() * 4) as u32,
                )
                .map_err(err)?;
            state.attached = Some(target);
        }
        state.counters[0] += 1;
        state.counters[2] += u64::from(width * height);
        state.counters[3] += writes.iter().map(|r| r.data.len() as u64).sum::<u64>();
        state.refresh = false;
        let offset = u64::from(top * w + left) * 4;
        self.upload(target, left, top, width, height, offset, w * 4)?;
        Ok(Outcome::Rendered)
    }
}
