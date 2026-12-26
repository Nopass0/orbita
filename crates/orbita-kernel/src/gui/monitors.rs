//! CPU composition into independent virtio-gpu 2D or firmware scanouts.
//! Only the BSP touches these buffers. A transfer batch completes before
//! further CPU writes. Never free DMA memory on an unacknowledged reset.
use super::*;
use orbita_video::{
    Rect,
    outputs::{Aspect, Blit, Damage, Layout, MAX_HEADS, Role, Screen, Sink},
};

struct Buffer {
    res: u32,
    screen: Screen,
    pixels: Vec<u32>,
    map: Blit,
    damage: Damage,
}

impl Buffer {
    fn new(screen: Screen, map: Blit) -> Option<Self> {
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(map.pixels()).ok()?;
        pixels.resize(map.pixels(), 0xff000000);
        Some(Self {
            res: 0,
            screen,
            pixels,
            map,
            damage: Damage::default(),
        })
    }

    fn bind(&self, gpu: &mut VirtioGpu) -> Result<(), GpuError> {
        gpu.set_scanout(
            self.screen.id.into(),
            self.res,
            self.screen.mode.width,
            self.screen.mode.height,
        )
    }

    fn transfer(&mut self, gpu: &mut VirtioGpu, now: f64) -> Result<bool, GpuError> {
        let Some(r) = self.damage.due(now, self.screen.limit()) else {
            return Ok(false);
        };
        let offset = (r.y * self.screen.mode.width as usize + r.x) * 4;
        let (x, y, w, h) = (r.x as u32, r.y as u32, r.width as u32, r.height as u32);
        gpu.transfer_to_host_2d(self.res, x, y, w, h, offset as u64)?;
        gpu.flush_rect(self.res, x, y, w, h)?;
        Ok(true)
    }
}

pub(super) struct Monitors {
    gpu: Option<VirtioGpu>,
    // Only the firmware presenter has fixed, non-DMA targets. There are
    // no protocol handles left here after the switch to kernel page tables.
    firmware: Vec<Framebuffer>,
    requested: u8,
    sinks: Vec<Sink>,
    live: Layout,
    buffers: Vec<Buffer>,
    retired: Vec<Buffer>,
    lost: bool,
    last_poll: f64,
    needs_frame: bool,
}

impl Monitors {
    pub(super) fn start(gpu: VirtioGpu, desktop: &mut Desktop, requested: u8) -> Option<Self> {
        let mut host = Self {
            gpu: Some(gpu),
            firmware: Vec::new(),
            requested,
            sinks: Vec::new(),
            live: Layout::default(),
            buffers: Vec::new(),
            retired: Vec::new(),
            lost: false,
            last_poll: now_s(),
            needs_frame: true,
        };
        match host.discover(desktop) {
            Ok(true) => Some(host),
            problem => {
                println!("Orbita OS: virtio-gpu output startup {problem:?}, using GOP");
                host.stop();
                None
            }
        }
    }

    /// Keep the single-head GOP fast path. In a group all heads use the
    /// existing compositor and its shared layout, damage and input mapping.
    pub(super) fn start_firmware(
        records: &crate::boot::FirmwareOutputs,
        desktop: &mut Desktop,
    ) -> Option<Self> {
        if records.heads().next().is_none() {
            return None;
        }
        let mut firmware = Vec::new();
        let mut sinks = Vec::new();
        for head in records.heads() {
            let fb = head.fb;
            let mut sink = Sink::gop(
                sinks.len() as u8,
                fb.width as u32,
                fb.height as u32,
                head.panel.bytes(),
            )?;
            if let Some((x, y)) = head.shape {
                sink.aspect = Aspect::recommended(sink.native, x as u32, y as u32);
            }
            sinks.push(sink);
            firmware.push(Framebuffer::new(fb));
        }
        let mut host = Self {
            gpu: None,
            firmware,
            requested: 0,
            sinks: Vec::new(),
            live: Layout::default(),
            buffers: Vec::new(),
            retired: Vec::new(),
            lost: false,
            last_poll: now_s(),
            needs_frame: true,
        };
        let normal = Layout::initial(&sinks)
            .or_else(|_| {
                // Never lose a working panel because extending the corrected
                // canvas would exceed the multi-head budget.
                for sink in &mut sinks {
                    sink.aspect = Aspect::Native;
                }
                Layout::initial(&sinks)
            })
            .ok()?;
        let preferred = desktop.preferred_displays(&sinks);
        let mut selected = None;
        for plan in preferred
            .into_iter()
            .chain(core::iter::once(normal.clone()))
        {
            if host.configure(&sinks, &plan) {
                selected = Some(plan);
                break;
            }
        }
        // Low-memory systems can keep both outputs lit by sharing the
        // primary desktop. The existing blitter preserves aspect ratio.
        if selected.is_none() {
            let mut clone = normal;
            for screen in &mut clone.screens {
                if screen.id != clone.primary {
                    screen.x = 0;
                    screen.y = 0;
                    screen.role = Role::Mirror;
                }
            }
            if host.configure(&sinks, &clone) {
                selected = Some(clone);
            }
        }
        if selected.is_none() && host.firmware.len() == 1 {
            sinks[0].aspect = Aspect::Native;
            let plan = Layout::initial(&sinks).ok()?;
            if host.configure(&sinks, &plan) {
                selected = Some(plan);
            }
        }
        let applied = selected?;
        host.sinks = sinks;
        desktop.attach_displays(host.sinks.clone(), applied);
        Some(host)
    }

    pub(super) fn is_firmware(&self) -> bool {
        self.gpu.is_none()
    }

    /// One untransformed firmware output still presents directly into
    /// the mapped GOP with no intermediate buffer or extra copy.
    pub(super) fn direct_gop(&self) -> bool {
        self.firmware.len() == 1 && self.buffers.is_empty()
    }

    pub(super) fn stop(self) {
        let Some(gpu) = self.gpu else { return };
        let reset = gpu.shutdown();
        if !reset {
            core::mem::forget((self.buffers, self.retired));
        }
        println!("Orbita OS: virtio-gpu 2D retired reset={reset}");
    }

    pub(super) fn lost(&self) -> bool {
        self.lost || self.gpu.as_ref().is_some_and(|gpu| gpu.timed_out())
    }

    pub(super) fn dimensions(&self) -> (u32, u32) {
        self.live.size()
    }

    pub(super) fn tablet_output(&self, panel: Option<u8>) -> Option<u8> {
        self.live.tablet_output(panel)
    }

    pub(super) fn project(&self, id: u8, x: f32, y: f32) -> Option<Vec2> {
        let target = self.buffers.iter().find(|b| b.screen.id == id)?;
        let (u, v) = target.map.pointer(x, y)?;
        Some(Vec2::new(u as f32, v as f32))
    }

    fn discover(&mut self, desktop: &mut Desktop) -> Result<bool, GpuError> {
        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(false);
        };
        if cfg!(feature = "phone") {
            // Never resize a phone to match a desktop EDID or host window.
            // A display event must not disturb an in-progress touch either.
            if !self.sinks.is_empty() || gpu.scanouts == 0 {
                return Ok(false);
            }
            let panel = Sink::fixed(
                "Orbita Phone",
                orbita_video::outputs::Driver::Virtio,
                480,
                1040,
            );
            let sinks = vec![panel];
            let Ok(layout) = Layout::initial(&sinks) else {
                return Ok(false);
            };
            if !self.configure(&sinks, &layout) {
                return Ok(false);
            }
            self.sinks = sinks;
            desktop.attach_displays(self.sinks.clone(), layout);
            return Ok(true);
        }
        let mut sinks = Vec::new();
        let mut ports = gpu.scanout_info()?;
        // A headless or SDL QEMU session often starts with just head zero
        // enabled. The VM can request additional virtual scanouts at boot
        // by explicitly binding panel tablets. Never infer them from the
        // device maximum. Once a port reports live geometry, follow hotplug.
        for slot in 0..gpu.scanouts.min(MAX_HEADS as u32) {
            if ports.iter().any(|p| p.slot == slot) {
                self.requested &= !(1 << slot);
            } else if self.requested & (1 << slot) != 0 {
                ports.push(orbita_hw::virtio_gpu::Scanout {
                    slot,
                    x: 0,
                    y: 0,
                    width: 1024,
                    height: 768,
                });
                println!("Orbita OS: VM requested virtual output {slot}");
            }
        }
        ports.sort_unstable_by_key(|p| p.slot);
        for port in ports {
            let edid = match gpu.monitor_edid(port.slot) {
                Ok(data) => data,
                Err(GpuError::Device(_)) => None,
                Err(error) => return Err(error),
            };
            if let Some(sink) =
                Sink::virtio(port.slot as u8, port.width, port.height, edid.as_deref())
            {
                println!(
                    "Orbita OS: monitor port={} name={} native={}x{} hz={} edid={} hdr10={} path=SDR",
                    port.slot,
                    sink.name,
                    port.width,
                    port.height,
                    sink.native.refresh_hz,
                    edid.is_some(),
                    sink.hdr10
                );
                sinks.push(sink);
                if sinks.len() == MAX_HEADS {
                    break;
                }
            }
        }
        // Some hosts signal a temporarily empty set while resizing. Keep
        // the previous resource alive until another valid head appears.
        if sinks.is_empty() || sinks == self.sinks {
            return Ok(false);
        }
        let Ok(default) = Layout::initial(&sinks) else {
            return Ok(false);
        };
        let preferred = desktop
            .preferred_displays(&sinks)
            .unwrap_or_else(|| default.clone());
        let applied = if self.configure(&sinks, &preferred) {
            preferred
        } else if !self.lost() && preferred != default && self.configure(&sinks, &default) {
            default
        } else {
            return Ok(false);
        };
        self.sinks = sinks;
        desktop.attach_displays(self.sinks.clone(), applied);
        Ok(true)
    }

    /// Run only after the previous AP job has been acquired. No scene can
    /// still refer to the previous dimensions when this returns true.
    pub(super) fn poll(&mut self, desktop: &mut Desktop, time: f64) -> bool {
        if time - self.last_poll >= 0.20 {
            self.last_poll = time;
            if self.gpu.as_mut().is_some_and(|gpu| gpu.display_changed()) {
                match self.discover(desktop) {
                    Ok(true) => return true,
                    Ok(false) => {}
                    Err(err) => {
                        println!("Orbita OS: display probe failed {err:?}");
                        return false;
                    }
                }
            }
        }
        if let Some(next) = desktop.take_display_request() {
            let sinks = self.sinks.clone();
            if self.configure(&sinks, &next) {
                desktop.display_applied(next, time);
                return true;
            }
            desktop.display_failed();
        }
        false
    }

    /// Prepare backing before switching. Existing resources are reused when
    /// their dimensions are unchanged, including rearrangements and mirroring.
    fn configure(&mut self, sinks: &[Sink], next: &Layout) -> bool {
        if next.validate(sinks).is_err() || self.lost() {
            return false;
        }
        let (w, h) = next.size();
        if self.firmware.len() == 1
            && let [screen] = next.screens.as_slice()
            && screen.role == Role::Extend
            && screen.rotation == 0
            && screen.scale == 100
            && screen.fps == 0
            && screen.aspect == Aspect::Native
        {
            self.buffers.clear();
            self.live = next.clone();
            self.needs_frame = false;
            println!("Orbita OS: direct GOP canvas={w}x{h}");
            return true;
        }
        let mut additions = Vec::new();
        let mut plans = Vec::new();
        let per_pixel = if self.is_firmware() { 20 } else { 10 };
        let mut reserve = w as usize * h as usize * per_pixel + 14 * 1024 * 1024;
        for &screen in next.screens.iter().filter(|s| s.role != Role::Off) {
            let Some(map) = Blit::new(screen, next.source(screen.id).unwrap()) else {
                return false;
            };
            if !self
                .buffers
                .iter()
                .any(|b| b.screen.id == screen.id && b.screen.mode == screen.mode)
            {
                reserve += map.pixels() * 4;
            }
            plans.push((screen, map));
        }
        let free = crate::ALLOCATOR.stats().free_bytes;
        if reserve > free {
            println!("Orbita OS: display memory budget rejected need={reserve} free={free}");
            return false;
        }
        let mut reused = Vec::new();
        for (screen, map) in plans {
            if self
                .buffers
                .iter()
                .any(|b| b.screen.id == screen.id && b.screen.mode == screen.mode)
            {
                reused.push((screen, map));
            } else if let Some(buf) = Buffer::new(screen, map) {
                additions.push(buf);
            } else {
                return false;
            }
        }
        if let Err(err) = self.switch(next, &mut additions) {
            println!("Orbita OS: display switch failed {err:?}");
            if self.lost() || self.rebind(&additions).is_err() {
                self.lost = true;
            }
            self.retired.extend(additions);
            self.release_retired();
            return false;
        }
        for (screen, map) in reused {
            let i = self
                .buffers
                .iter()
                .position(|b| b.screen.id == screen.id)
                .unwrap();
            let mut target = self.buffers.swap_remove(i);
            target.damage = Damage::default();
            target.map = map;
            target.screen = screen;
            target.pixels.fill(0xff000000);
            additions.push(target);
        }
        self.retired.append(&mut self.buffers);
        self.buffers = additions;
        self.release_retired();
        self.live = next.clone();
        self.needs_frame = true;
        println!(
            "Orbita OS: desktop outputs={} primary={} canvas={w}x{h} scanout={}",
            self.buffers.len(),
            next.primary,
            if self.is_firmware() {
                "gop"
            } else {
                "virtio-2d"
            }
        );
        for b in &self.buffers {
            let s = b.screen;
            println!(
                "Orbita OS: head {} {:?} {}x{} at {},{} rot={} scale={} cap={} aspect={}",
                s.id,
                s.role,
                s.mode.width,
                s.mode.height,
                s.x,
                s.y,
                s.rotation,
                s.scale,
                s.limit(),
                s.aspect.label(false)
            );
        }
        true
    }

    fn switch(&mut self, next: &Layout, new: &mut [Buffer]) -> Result<(), GpuError> {
        let Some(gpu) = self.gpu.as_mut() else {
            // An inactive GOP has no DPMS API after ExitBootServices.
            // Clear its surface once, then stop submitting frames to it.
            for (slot, fb) in self.firmware.iter_mut().enumerate() {
                if next.source(slot as u8).is_none() {
                    fb.clear();
                }
            }
            return Ok(());
        };
        for b in new.iter_mut() {
            let m = b.screen.mode;
            // VIRTIO_GPU_FORMAT_B8G8R8X8_UNORM. A heap allocation on this
            // kernel is identity-mapped and contiguous until its owner drops.
            b.res = gpu.resource_create_2d(2, m.width, m.height)?;
            gpu.attach_backing(b.res, b.pixels.as_ptr() as u64, (b.pixels.len() * 4) as u32)?;
        }
        for b in new {
            b.bind(gpu)?;
        }
        for old in &self.buffers {
            if next.source(old.screen.id).is_none() {
                gpu.set_scanout(old.screen.id.into(), 0, 0, 0)?;
            }
        }
        Ok(())
    }

    fn rebind(&mut self, new: &[Buffer]) -> Result<(), GpuError> {
        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(());
        };
        for b in &self.buffers {
            b.bind(gpu)?;
        }
        for b in new
            .iter()
            .filter(|b| b.res != 0 && self.live.source(b.screen.id).is_none())
        {
            gpu.set_scanout(b.screen.id.into(), 0, 0, 0)?;
        }
        Ok(())
    }

    fn release_retired(&mut self) {
        if self.lost() {
            return;
        }
        let Some(gpu) = self.gpu.as_mut() else {
            self.retired.clear();
            return;
        };
        while let Some(b) = self.retired.pop() {
            if b.res != 0 && gpu.resource_unref(b.res).is_err() {
                // Don't release unacknowledged guest backing.
                self.retired.push(b);
                self.lost = true;
                break;
            }
        }
    }

    pub(super) fn rows(
        &mut self,
        pixels: &[u32],
        stride: u32,
        first: usize,
        next: &[u32],
        damage: &[orbita_ui::Rect],
    ) {
        if self.lost() || stride != self.live.size().0 || damage.is_empty() {
            return;
        }
        for b in &mut self.buffers {
            if self.needs_frame {
                b.damage.mark(Rect::new(
                    0,
                    0,
                    b.screen.mode.width as usize,
                    b.screen.mode.height as usize,
                ));
            }
            for r in damage {
                let (x, y) = (r.x as usize, r.y as usize);
                let rect = Rect::new(
                    x,
                    y,
                    (r.right() as usize).saturating_sub(x),
                    (r.bottom() as usize).saturating_sub(y),
                );
                if let Some(out) =
                    b.map
                        .copy_band(pixels, stride as usize, first, next, rect, &mut b.pixels)
                {
                    b.damage.mark(out);
                }
            }
        }
    }

    /// Poll even during input idle: an output with a lower cap might still
    /// be waiting for its final update after the last source frame.
    pub(super) fn flush(&mut self, time: f64) {
        if self.lost() {
            return;
        }
        match self.send(time) {
            Ok(true) if self.needs_frame => {
                self.needs_frame = false;
                if cfg!(feature = "phone") {
                    let (w, h) = self.dimensions();
                    println!("Orbita OS: phone scanout={w}x{h} presented");
                }
                println!(
                    "Orbita OS: {} presented {} heads",
                    if self.is_firmware() {
                        "gop"
                    } else {
                        "virtio-2d"
                    },
                    self.buffers.len()
                );
            }
            Ok(_) => {}
            Err(error) => {
                self.lost = true;
                println!("Orbita OS: 2D present failed {error:?}");
            }
        }
    }

    pub(super) fn report(&mut self) {
        for b in &mut self.buffers {
            let (frames, pixels, interval) = b.damage.take_stats();
            if frames > 0 {
                println!(
                    "Orbita OS: scanout {} cap={} submits={frames} pixels={pixels} min_us={}",
                    b.screen.id,
                    b.screen.limit(),
                    interval.unwrap_or(0)
                );
            }
        }
    }

    fn send(&mut self, time: f64) -> Result<bool, GpuError> {
        let mut changed = false;
        if let Some(gpu) = &mut self.gpu {
            for b in &mut self.buffers {
                changed |= b.transfer(gpu, time)?;
            }
            if changed {
                gpu.wait()?
            }
        } else {
            for b in &mut self.buffers {
                let Some(rect) = b.damage.due(time, b.screen.limit()) else {
                    continue;
                };
                let fb = &mut self.firmware[b.screen.id as usize];
                let stride = fb.width();
                let start = rect.y * stride + rect.x;
                let end = (rect.bottom() - 1) * stride + rect.right();
                // SAFETY: BOOTX64 checked size, format, pitch and disjoint
                // addresses before handoff. Only the BSP presents and the
                // source is an independent, complete RAM surface.
                unsafe {
                    fb.write_bgra_rect(rect.x, rect.y, &b.pixels[start..end], stride, rect.width);
                }
                changed = true;
            }
        }
        Ok(changed)
    }
}
