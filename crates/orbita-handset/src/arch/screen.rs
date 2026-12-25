//! Persistent BGRA resource and one clipped transfer per changed frame.
use super::{
    bus::{self, Memory, Port},
    smp::Pool,
    time::Clock,
};
use alloc::{vec, vec::Vec};
use orbita_handset::{
    panel::{Bounds, Panel},
    scanout::{Canvas, sink},
};
use orbita_ui::{
    Desktop, FrameInput,
    gfx::{
        Painter,
        soft::{RasterScratch, SoftRenderer},
    },
};
use orbita_video::outputs::Layout;
use virtio_drivers::device::gpu::{Rect, VirtIOGpu};

const ID: u32 = 1;

#[cfg(feature = "raster-probe")]
mod probe;

struct Bands<'a> {
    soft: &'a SoftRenderer,
    p: &'a Painter,
    dirty: Bounds,
    regions: &'a [orbita_ui::Rect],
    stride: usize,
}

pub struct Screen {
    // Reset the queue before the backing memory can go out of scope.
    device: VirtIOGpu<Memory, Port>,
    pixels: Vec<u32>,
    soft: SoftRenderer,
    scratch: RasterScratch,
    rotated: Vec<u32>,
    announce: bool,
    pub canvas: Canvas,
}

impl Screen {
    pub fn new(port: Port) -> virtio_drivers::Result<Self> {
        let mut device = VirtIOGpu::new(port)?;
        let (width, height) = device.resolution()?;
        let panel = Panel::new(width, height).expect("virtio-gpu requires a phone portrait mode");
        let pixels = vec![0; (width * height) as usize];
        device.resource_create_2d(ID, width, height)?;
        device.resource_attach_backing(ID, pixels.as_ptr() as u64, width * height * 4)?;
        device.set_scanout(
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            0,
            ID,
        )?;
        log!("virtio-gpu {}x{} BGRA8888", width, height);
        Ok(Self {
            device,
            pixels,
            soft: SoftRenderer::new(width, height),
            scratch: RasterScratch::default(),
            rotated: Vec::new(),
            announce: false,
            canvas: Canvas::portrait(panel),
        })
    }

    pub fn publish(&self, desktop: &mut Desktop) {
        let sinks = vec![sink(self.canvas.physical())];
        if let Ok(layout) = Layout::initial(&sinks) {
            desktop.attach_displays(sinks, layout);
        }
    }

    pub fn update(&mut self, desktop: &mut Desktop, frame: &mut FrameInput) -> bool {
        let Some(request) = desktop.take_display_request() else {
            return false;
        };
        let Some(view) = Canvas::layout(self.canvas.physical(), &request) else {
            desktop.display_failed();
            return false;
        };
        let area = view.logical();
        let count = if view.direct() {
            0
        } else {
            (area.width * area.height) as usize
        };
        if self
            .rotated
            .try_reserve_exact(count.saturating_sub(self.rotated.len()))
            .is_err()
        {
            desktop.display_failed();
            return false;
        }
        if view.angle() != self.canvas.angle() || area != self.canvas.logical() {
            // Equal extents can still change the underlying orientation, e.g.
            // 90 -> 270. Force the first full scene into the new backing.
            self.rotated.resize(count, 0);
            self.soft = SoftRenderer::new(area.width, area.height);
            self.scratch = RasterScratch::default();
            frame.width = area.width;
            frame.height = area.height;
            frame.mouse = None;
            self.announce = true;
        }
        log!("ARM64 panel rot={} fps={}", view.angle(), view.fps());
        self.canvas = view;
        desktop.display_applied(request, frame.time);
        true
    }

    pub fn draw(
        &mut self,
        p: &Painter,
        workers: &mut Pool,
        timer: &Clock,
        mut service: impl FnMut(),
    ) -> virtio_drivers::Result<usize> {
        let logical = self.canvas.logical();
        let stride = logical.width as usize;
        let image = if self.canvas.direct() {
            &mut self.pixels
        } else {
            &mut self.rotated
        };
        let regions = self.soft.plan(p.frame(), &p.fonts.atlas, |_| service());
        let Some(dirty) = logical.damage(regions.iter().map(|r| [r.x, r.y, r.right(), r.bottom()]))
        else {
            return Ok(0);
        };
        let bands = Bands {
            soft: &self.soft,
            p,
            dirty,
            regions: &regions,
            stride,
        };
        #[cfg(feature = "raster-probe")]
        if workers.count() > 1 {
            probe::compare(&bands, workers, timer);
        }
        bands.compose(image, &mut self.scratch, Some(workers), timer, &mut service);
        let b = self
            .canvas
            .present(&self.rotated, &mut self.pixels, dirty)
            .expect("validated display mapping");
        let offset = self
            .canvas
            .physical()
            .offset(b)
            .expect("damage outside framebuffer");
        let rect = Rect {
            x: b.x,
            y: b.y,
            width: b.w,
            height: b.h,
        };
        bus::sync();
        self.device.transfer_to_host_2d(rect, offset, ID)?;
        self.device.resource_flush(rect, ID)?;
        let _ = self.device.ack_interrupt();
        if self.announce {
            self.announce = false;
            log!(
                "ARM64 phone scanout={}x{} presented",
                logical.width,
                logical.height
            );
        }
        Ok((b.w * b.h) as usize)
    }
}

impl Bands<'_> {
    fn compose(
        &self,
        image: &mut [u32],
        scratch: &mut RasterScratch,
        workers: Option<&mut Pool>,
        timer: &Clock,
        mut service: impl FnMut(),
    ) {
        // On slow CPUs, a full-screen blur can outlast several device periods.
        // Present only after all strips of this same scene are complete.
        let Self {
            soft,
            p,
            dirty,
            regions,
            stride,
        } = *self;
        let start = dirty.y as usize;
        let end = (dirty.y + dirty.h) as usize;
        let cpus = workers.as_deref().map_or(1, Pool::count) as usize;
        let parallel = cpus > 1 && dirty.w * dirty.h >= 52_000 && dirty.h >= 96;
        let rows = if parallel {
            (end - start)
                .div_ceil(cpus * 4)
                .next_multiple_of(16)
                .clamp(16, 96)
        } else {
            96
        };
        let strips = image[start * stride..end * stride]
            .chunks_mut(rows * stride)
            .enumerate();
        let frame = p.frame();
        let atlas = &p.fonts.atlas;
        let compose = |(index, strip): (usize, &mut [u32]), scratch: &mut RasterScratch| {
            soft.compose_rows(
                frame,
                atlas,
                regions,
                start + index * rows,
                strip,
                stride,
                scratch,
            );
        };
        if parallel {
            // Borrow disjoint output slices. No lock is held while drawing.
            let queue = spin::Mutex::new(strips);
            let work = |scratch: &mut RasterScratch| {
                let next = queue.lock().next();
                let Some(strip) = next else {
                    return false;
                };
                compose(strip, scratch);
                true
            };
            workers.expect("parallel composition requires a pool").run(
                &work,
                scratch,
                timer,
                &mut service,
            );
        } else {
            for strip in strips {
                compose(strip, scratch);
                service();
            }
        }
    }
}
