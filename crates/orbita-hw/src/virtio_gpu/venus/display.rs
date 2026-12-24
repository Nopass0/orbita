//! Persistent, single-queue compute state. Uploaded ranges are validated
//! against their own descriptor, never against the whole PCI aperture.

use super::*;
use crate::pci::{PciDevice, VirtioDeviceType};
use crate::virtio::VirtioPci;

/// Upper bound for the device-shared window included in the boot page tables.
pub const MAX_SHARED_BYTES: u64 = 64 * 1024 * 1024;

/// The host-visible portion of a virtio GPU BAR eligible for mapping.
/// Inspecting this range does not negotiate features or enable bus mastering.
pub fn shared_window(device: &PciDevice) -> Option<(u64, u64)> {
    if device.virtio_device_type != Some(VirtioDeviceType::Gpu) {
        return None;
    }
    let region = VirtioPci::shared_region(device)?;
    let size = region.size.min(MAX_SHARED_BYTES) & !4095;
    (region.id == 1
        && region.start >= 1 << 32
        && region.start % 4096 == 0
        && size >= WINDOW_BYTES
        && region.start.checked_add(size)? <= 1 << 47)
        .then_some((region.start, size))
}

/// Parameters chosen once by the kernel at device initialization.
#[derive(Clone, Copy)]
pub struct DisplayProgram {
    /// Trusted compute module produced by the kernel build.
    pub shader: &'static [u8],
    /// Sizes in bytes of the scene, texture and output bindings.
    pub sizes: [u32; 3],
}

#[derive(Clone, Copy)]
pub(super) struct Storage([u32; 3]);

impl Storage {
    pub(super) const SMALL: Self = Self([PLANE; 3]);

    pub(super) fn display(sizes: [u32; 3]) -> Result<Self, Error> {
        if sizes.iter().any(|v| *v < PLANE || *v % 4096 != 0)
            || sizes.iter().map(|n| u64::from(*n)).sum::<u64>() + 8192 > MAX_SHARED_BYTES
        {
            return Err(Error::Unsupported);
        }
        Ok(Self(sizes))
    }

    pub(super) fn bytes(self) -> u32 {
        self.offset(3) + 4096
    }

    pub(super) fn offset(self, plane: usize) -> u32 {
        self.0[..plane].iter().sum()
    }

    pub(super) fn size(self, plane: usize) -> u32 {
        self.0[plane]
    }

    fn range(self, plane: usize, offset: usize, len: usize) -> Result<usize, Error> {
        if plane >= 3
            || !offset
                .checked_add(len)
                .is_some_and(|end| end <= self.size(plane) as usize)
        {
            return Err(Error::Aperture);
        }
        Ok(self.offset(plane) as usize + offset)
    }
}

/// A byte range to replace in a read-only shader binding.
pub struct Write<'a> {
    /// Byte offset from the beginning of the binding.
    pub offset: usize,
    /// Fully initialized source bytes.
    pub data: &'a [u8],
}

/// A batch of workgroups and the pass selector pushed to the kernel shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dispatch {
    /// Number of workgroups in each dimension.
    pub groups: [u32; 2],
    /// Four bytes of pipeline push constants.
    pub selector: u32,
}

/// Scene updates for one display frame. The third storage binding is
/// writable only by the shader. Its prefix is copied to the scanout.
pub struct Render<'a> {
    /// Packed display list and tile offsets.
    pub scene: &'a [u32],
    /// Dirty rectangles from the wallpaper and atlases.
    pub texture: &'a [Write<'a>],
    /// Frame size and binding offsets.
    pub uniform: [u32; 8],
    /// Validated readback rectangle in pixels (x, y, width, height).
    pub update: [u32; 4],
    /// Draws in order, with a compute barrier between each pair.
    pub passes: &'a [Dispatch],
}

impl Render<'_> {
    fn validate(&self, storage: Storage, out: usize) -> Result<(), Error> {
        if self.passes.is_empty()
            || self.passes.len() > 128
            || self
                .passes
                .iter()
                .any(|p| p.groups.iter().any(|d| !(1..=1024).contains(d)))
            || self.scene.is_empty()
            || self.texture.len() > 8192
            || out == 0
        {
            return Err(Error::Unsupported);
        }
        storage.range(0, 0, core::mem::size_of_val(self.scene))?;
        for part in self.texture {
            storage.range(1, part.offset, part.data.len())?;
        }
        storage.range(2, 0, out)?;
        let [x, y, w, h] = self.update;
        let [width, height, ..] = self.uniform;
        if w == 0
            || h == 0
            || !x.checked_add(w).is_some_and(|v| v <= width)
            || !y.checked_add(h).is_some_and(|v| v <= height)
            || width
                .checked_mul(height)
                .and_then(|n| n.checked_mul(4))
                .map(|b| b as usize)
                != Some(out)
        {
            return Err(Error::Aperture);
        }
        Ok(())
    }
}

/// What may be read after returning from a display submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum RenderStatus {
    /// The requested pixels are in the supplied output buffer.
    Complete,
    /// Initial work still owns the shared memory. Use another compositor
    /// for this frame, then submit the latest scene with a full refresh.
    Pending,
}

pub(crate) struct Resident {
    pub(super) start: u64,
    pub(super) blob: u32,
    pub(super) memory_blob: u32,
    pub(super) storage: Storage,
    pub(super) recorded: Vec<Dispatch>,
    pub(super) pending: bool,
}

// Like memcpy, with explicit device-memory side effects. The control queue
// and Vulkan fences serialize access to this host-coherent, CPU-visible blob.
// No reference to host-owned memory is ever constructed.
unsafe fn transfer(src: *const u8, dst: *mut u8, bytes: usize) {
    if bytes == 0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!(
            "cld",
            "rep movsb",
            inout("rsi") src => _,
            inout("rdi") dst => _,
            inout("rcx") bytes => _,
            options(nostack)
        );
    }
    #[cfg(not(target_arch = "x86_64"))]
    for i in 0..bytes {
        unsafe {
            core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(src.add(i)));
        }
    }
}

fn record(passes: &[Dispatch], indirect: u32) -> Cmd {
    let mut stream = Cmd(Vec::with_capacity(48 + passes.len() * 44));
    let mut emit = |cmd: &mut Cmd| {
        cmd.0[1] = 0; // No reply for an infallible command inside a batch.
        stream.words(&cmd.0);
    };
    emit(
        Cmd::new(Op::CmdBindPipeline)
            .wide(CB)
            .words(&[1])
            .wide(PIPELINE),
    );
    emit(
        Cmd::new(Op::CmdBindDescriptorSets)
            .wide(CB)
            .words(&[1])
            .wide(LAYOUT)
            .words(&[0, 1])
            .wide(1)
            .wide(SET)
            .words(&[0, 0, 0]),
    );
    for (i, pass) in passes.iter().enumerate() {
        if i != 0 {
            emit(
                Cmd::new(Op::CmdPipelineBarrier)
                    .wide(CB)
                    .words(&[0x800, 0x800, 0, 1])
                    .wide(1)
                    .info(46)
                    .words(&[0x40, 0x60, 0, 0, 0, 0, 0, 0]),
            );
        }
        emit(
            Cmd::new(Op::CmdPushConstants)
                .wide(CB)
                .wide(LAYOUT)
                .words(&[COMPUTE, 0, 4])
                .wide(4)
                .words(&[pass.selector]),
        );
        emit(
            Cmd::new(Op::CmdDispatchIndirect)
                .wide(CB)
                .wide(BUFFER)
                .wide(indirect + i as u32 * 12),
        );
    }
    emit(
        Cmd::new(Op::CmdPipelineBarrier)
            .wide(CB)
            .words(&[0x800, 0x4000, 0, 1])
            .wide(1)
            .info(46)
            .words(&[0x40, 0x2000, 0, 0, 0, 0, 0, 0]),
    );
    stream
}

impl Session<'_> {
    fn draw(
        &mut self,
        frame: &Render<'_>,
        output: &mut [u32],
        rerecord: bool,
        cold: bool,
    ) -> Result<RenderStatus, Error> {
        let data = (self.start + u64::from(REPLY_BYTES)) as *mut u8;
        let indirect = self.storage.offset(3) + 32;
        // SAFETY: validate checked every length and offset against this layout.
        // The previous frame's fence completed before releasing the session.
        unsafe {
            transfer(
                frame.scene.as_ptr().cast(),
                data,
                core::mem::size_of_val(frame.scene),
            );
            let images = data.add(self.storage.offset(1) as usize);
            for part in frame.texture {
                transfer(part.data.as_ptr(), images.add(part.offset), part.data.len());
            }
            transfer(
                frame.uniform.as_ptr().cast(),
                data.add(self.storage.offset(3) as usize),
                32,
            );
            // Up to 128 VkDispatchIndirectCommand records occupy 1536
            // bytes following the separate 32-byte uniform in its page.
            let grid = data.add(indirect as usize).cast::<u32>();
            for (i, pass) in frame.passes.iter().enumerate() {
                core::ptr::write_volatile(grid.add(i * 3), pass.groups[0]);
                core::ptr::write_volatile(grid.add(i * 3 + 1), pass.groups[1]);
                core::ptr::write_volatile(grid.add(i * 3 + 2), 1);
            }
        }
        fence(Ordering::SeqCst);
        if rerecord {
            // The pool supports individual resets. Re-recording implicitly
            // resets the buffer, and does not use ONE_TIME_SUBMIT.
            self.success(
                Cmd::new(Op::BeginCommandBuffer)
                    .wide(CB)
                    .wide(1)
                    .info(42)
                    .words(&[0])
                    .wide(0),
                &[],
            )?;
            self.gpu.venus_command(&record(frame.passes, indirect).0)?;
            self.success(Cmd::new(Op::EndCommandBuffer).wide(CB), &[])?;
        }
        if cold {
            self.success(
                Cmd::new(Op::ResetFences)
                    .wide(DEVICE)
                    .words(&[1])
                    .wide(1)
                    .wide(FENCE),
                &[],
            )?;
            self.success(&submission(FENCE), &[])?;
            // A driver may JIT the desktop shader on first dispatch. Do not
            // pin the event loop to its compilation time. The shared buffer
            // remains device-owned until the matching fence signals.
            if !self.completed(2_000_000)? {
                return Ok(RenderStatus::Pending);
            }
        } else {
            // Timeline 1 is bound to this exact Vulkan queue by
            // VkDeviceQueueTimelineInfoMESA. Its transport fence retires
            // *after* vkQueueSubmit work, including the host-read barrier.
            let reply = self.synchronized(&submission(0), 2, 1)?;
            if reply[1] != 0 {
                return Err(Error::Vulkan(reply[1] as i32));
            }
        }
        fence(Ordering::SeqCst);
        let [x, y, w, h] = frame.update.map(|n| n as usize);
        let stride = frame.uniform[0] as usize;
        let (rows, row_bytes) = if stride == w {
            (1, w * h * 4)
        } else {
            (h, w * 4)
        };
        // SAFETY: successful wait, compute-to-host barrier and dimensions
        // checked against both the writable binding and CPU storage.
        unsafe {
            let src = data.add(self.storage.offset(2) as usize);
            for row in 0..rows {
                let dst = (y + row) * stride + x;
                transfer(
                    src.add(dst * 4),
                    output.as_mut_ptr().add(dst).cast(),
                    row_bytes,
                );
            }
        }
        Ok(RenderStatus::Complete)
    }
}

// An outstanding JIT submission owns every byte in the storage bindings.
// Neither a second submission nor releasing the layout may race that fence.
fn acquire(pending: &mut bool, poll: impl FnOnce() -> Result<bool, Error>) -> Result<bool, Error> {
    if *pending {
        if !poll()? {
            return Ok(false);
        }
        fence(Ordering::SeqCst);
        *pending = false;
    }
    Ok(true)
}

impl VirtioGpu {
    // Called between frames with a responsive control ring.
    // A failure takes the direct reset path without issuing further commands.
    pub(in crate::virtio_gpu) fn release_display(&mut self) -> Result<(), Error> {
        let Some(mut state) = self.compositor.take() else {
            return Ok(());
        };
        let mut session = Session {
            gpu: self,
            blob: state.blob,
            start: state.start,
            storage: state.storage,
            display: None,
            shader: &[],
        };
        if !acquire(&mut state.pending, || session.completed(0))? {
            // Shutdown goes directly to the PCI reset, without touching
            // live objects or unmapping a buffer still in use.
            return Err(Error::Vulkan(2));
        }
        session.destroy(Op::DestroyPipeline, PIPELINE)?;
        session.release_layout()?;
        session
            .gpu
            .expect_ok(request(UNMAP_BLOB, 0, &[state.memory_blob, 0]))?;
        session.gpu.resource_unref(state.memory_blob)?;
        session.destroy(Op::DestroyBuffer, BUFFER)?;
        session.destroy(Op::FreeMemory, MEMORY)?;
        session.call(Cmd::new(Op::DestroyDevice).wide(DEVICE).wide(0), 1)?;
        session.call(Cmd::new(Op::DestroyInstance).wide(INSTANCE).wide(0), 1)?;
        self.expect_ok(request(UNMAP_BLOB, 0, &[state.blob, 0]))?;
        self.expect_ok(request(DESTROY, CTX, &[]))?;
        self.resource_unref(state.blob)?;
        Ok(())
    }

    /// Is a persistent compositor available on this adapter?
    pub fn has_venus_display(&self) -> bool {
        self.compositor.is_some()
    }

    /// Poll the first submission without waiting for its shader to finish.
    /// On success the old pixels are discarded. Rebuild the latest frame
    /// before presenting because the scene may have changed in the meantime.
    pub fn poll_venus_display(&mut self) -> Result<bool, Error> {
        let state = self.compositor.as_ref().ok_or(Error::Unsupported)?;
        if !state.pending {
            return Ok(true);
        }
        let mut state = self.compositor.take().unwrap();
        let mut session = Session {
            gpu: self,
            blob: state.blob,
            start: state.start,
            storage: state.storage,
            display: None,
            shader: &[],
        };
        let ready = acquire(&mut state.pending, || session.completed(0))?;
        self.compositor = Some(state);
        Ok(ready)
    }

    /// Render a kernel-generated display list into an ordinary scanout buffer.
    /// When pending, the output is unchanged. The caller must refresh all
    /// textures and tiles before switching back from a fallback renderer.
    /// On device failure, retain all DMA resources and retire this pipeline.
    ///
    /// # Safety
    /// The input must follow the trusted shader's packed scene format. Storage
    /// offsets used by that shader and all dispatch limits must be valid.
    pub unsafe fn render_venus(
        &mut self,
        frame: Render<'_>,
        output: &mut [u32],
    ) -> Result<RenderStatus, Error> {
        if !self.poll_venus_display()? {
            return Ok(RenderStatus::Pending);
        }
        let state = self.compositor.as_ref().ok_or(Error::Unsupported)?;
        frame.validate(state.storage, core::mem::size_of_val(output))?;
        let mut state = self.compositor.take().unwrap();
        let rerecord = state
            .recorded
            .iter()
            .map(|p| p.selector)
            .ne(frame.passes.iter().map(|p| p.selector));
        let status = Session {
            gpu: self,
            blob: state.blob,
            start: state.start,
            storage: state.storage,
            display: None,
            shader: &[],
        }
        .draw(&frame, output, rerecord, state.recorded.is_empty())?;
        if rerecord {
            state.recorded.clear();
            state.recorded.extend_from_slice(frame.passes);
        }
        state.pending = status == RenderStatus::Pending;
        self.compositor = Some(state);
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_shader_cannot_reuse_memory_or_its_command_buffer_until_completion() {
        let mut pending = true;
        for _ in 0..120 {
            assert_eq!(acquire(&mut pending, || Ok(false)), Ok(false));
            assert!(pending);
        }
        assert_eq!(
            acquire(&mut pending, || Err(Error::Vulkan(-4))),
            Err(Error::Vulkan(-4))
        );
        assert!(pending);
        assert_eq!(acquire(&mut pending, || Ok(true)), Ok(true));
        assert!(!pending);
        assert_eq!(
            acquire(&mut pending, || panic!("no wait on warm frames")),
            Ok(true)
        );
    }

    #[test]
    fn first_dispatch_and_nonblocking_polls_use_the_same_vulkan_fence() {
        let wait = wait_for_submission(0).0;
        assert_eq!(wait[0], Op::WaitForFences as u32);
        assert_eq!(&wait[wait.len() - 5..], &[FENCE, 0, 1, 0, 0]);
        let mut initial = wait_for_submission(2_000_000).0;
        let last = initial.len() - 2;
        assert_eq!(initial[last], 2_000_000);
        initial[last] = 0;
        assert_eq!(initial, wait);
    }

    #[test]
    fn does_not_cross_plane_boundaries() {
        let s = Storage::display([PLANE, 2 * PLANE, 3 * PLANE]).unwrap();
        assert_eq!(s.bytes(), 6 * PLANE + 4096);
        assert_eq!(
            s.range(1, 2 * PLANE as usize - 1, 1),
            Ok(3 * PLANE as usize - 1)
        );
        for (plane, at, len) in [(0, 0, PLANE as usize + 1), (1, usize::MAX, 2), (3, 0, 1)] {
            assert_eq!(s.range(plane, at, len), Err(Error::Aperture));
        }
        assert!(Storage::display([u32::MAX; 3]).is_err());
        assert!(Storage::display([PLANE + 1; 3]).is_err());
        assert!(Storage::display([32 * 1024 * 1024; 3]).is_err());
    }

    #[test]
    fn validates_before_upload_and_bounds_dispatches() {
        let mut render = Render {
            scene: &[0],
            texture: &[],
            uniform: [1, 1, 0, 0, 0, 0, 0, 0],
            update: [0, 0, 1, 1],
            passes: &[Dispatch {
                selector: 0,
                groups: [1, 1],
            }],
        };
        assert_eq!(render.validate(Storage::SMALL, 4), Ok(()));
        for rect in [
            [1, 0, 1, 1],
            [0, 0, 0, 1],
            [0, u32::MAX, 1, 2],
            [0, 0, 1, 2],
        ] {
            render.update = rect;
            assert_eq!(render.validate(Storage::SMALL, 4), Err(Error::Aperture));
        }
        render.update = [0, 0, 1, 1];
        assert_eq!(
            render.validate(Storage::SMALL, PLANE as usize + 4),
            Err(Error::Aperture)
        );
        render.texture = &[Write {
            offset: PLANE as usize,
            data: &[1],
        }];
        assert_eq!(render.validate(Storage::SMALL, 4), Err(Error::Aperture));
        render.texture = &[];
        render.passes = &[Dispatch {
            selector: 0,
            groups: [0, 1],
        }];
        assert_eq!(render.validate(Storage::SMALL, 4), Err(Error::Unsupported));
    }
}
