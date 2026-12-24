//! Persistent BGRA resource and one clipped transfer per changed frame.
use super::bus::{self, Memory, Port};
use alloc::{vec, vec::Vec};
use orbita_handset::panel::Panel;
use orbita_ui::{Desktop, gfx::soft::SoftRenderer};
use virtio_drivers::device::gpu::{Rect, VirtIOGpu};

const ID: u32 = 1;

pub struct Screen {
    // Reset the queue before the backing memory can go out of scope.
    device: VirtIOGpu<Memory, Port>,
    pixels: Vec<u32>,
    soft: SoftRenderer,
    pub panel: Panel,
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
            panel,
        })
    }

    pub fn draw(&mut self, desktop: &Desktop) -> virtio_drivers::Result<usize> {
        let p = &desktop.ui.p;
        let regions = self.soft.render(
            p.frame(),
            &p.fonts.atlas,
            &mut self.pixels,
            self.panel.width as usize,
        );
        let Some(b) = self
            .panel
            .damage(regions.iter().map(|r| [r.x, r.y, r.right(), r.bottom()]))
        else {
            return Ok(0);
        };
        let offset = self.panel.offset(b).expect("damage outside framebuffer");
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
        Ok((b.w * b.h) as usize)
    }
}
