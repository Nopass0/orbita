//! Capture UEFI surfaces while the firmware drivers can still query them.
//! No allocation from the kernel heap, NVRAM edits or firmware calls later.
use orbita_std::println;
use orbita_video::{
    FramebufferInfo, PixelFormat, boot_mode,
    firmware::{self, Panel},
    outputs::MAX_HEADS,
};
use uefi::{
    Handle, Identify, Status,
    boot::{self, ScopedProtocol, SearchType},
    proto::console::gop::{GraphicsOutput, ModeInfo, PixelFormat as Format},
};

type Gop = ScopedProtocol<GraphicsOutput>;

fn format(info: &ModeInfo) -> Option<PixelFormat> {
    match info.pixel_format() {
        Format::Rgb => Some(PixelFormat::Rgb),
        Format::Bgr => Some(PixelFormat::Bgr),
        Format::Bitmask => {
            let m = info.pixel_bitmask()?;
            if m.green != 0xff00 || m.reserved != 0xff000000 {
                return None;
            }
            match (m.red, m.blue) {
                (0xff0000, 0xff) => Some(PixelFormat::Bgr),
                (0xff, 0xff0000) => Some(PixelFormat::Rgb),
                _ => None,
            }
        }
        Format::BltOnly => None,
    }
}

fn usable(info: &ModeInfo) -> bool {
    let (w, h) = info.resolution();
    w > 0 && h > 0 && info.stride() >= w && format(info).is_some()
}

fn get(handle: Handle) -> Option<Gop> {
    let gop = boot::open_protocol_exclusive::<GraphicsOutput>(handle).ok()?;
    let current = gop.get()?.current_mode_info();
    (usable(&current) || gop.modes().any(|m| usable(m.info()))).then_some(gop)
}

pub(crate) fn open_graphics_output() -> Result<Gop, Status> {
    let handles = boot::locate_handle_buffer(SearchType::ByProtocol(&GraphicsOutput::GUID))
        .map_err(|e| e.status())?;
    let primary = handles
        .iter()
        .take(32)
        .copied()
        .rev()
        .max_by_key(|&h| firmware::priority(h))
        .ok_or(Status::NOT_FOUND)?;
    get(primary)
        .or_else(|| {
            handles
                .iter()
                .take(32)
                .copied()
                .filter(|&h| h != primary)
                .find_map(get)
        })
        .ok_or(Status::UNSUPPORTED)
}

#[cfg(not(any(feature = "phone", feature = "server")))]
fn from_menu() -> bool {
    use uefi::proto::loaded_image::LoadedImage;
    boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle()).is_ok_and(|img| {
        img.load_options_as_cstr16()
            .is_ok_and(|s| s == firmware::KEEP_MODE)
    })
}

fn select(gop: &mut GraphicsOutput, heap: usize, panel: &Panel, primary: bool) {
    let current = gop.current_mode_info();
    let active = current.resolution();
    let preferred = if cfg!(feature = "phone") {
        None
    } else {
        panel.preferred()
    };
    if primary {
        println!("Orbita OS: available GOP modes:");
        for mode in gop.modes() {
            let info = mode.info();
            let (w, h) = info.resolution();
            let label = match info.pixel_format() {
                Format::Rgb => "rgb",
                Format::Bgr => "bgr",
                Format::Bitmask => "bitmask",
                Format::BltOnly => "blt-only",
            };
            println!("  {}x{} stride={} format={}", w, h, info.stride(), label);
        }
        println!("Orbita OS: firmware GOP mode {}x{}", active.0, active.1);
        #[cfg(not(any(feature = "phone", feature = "server")))]
        {
            if from_menu() && usable(&current) && boot_mode::fits(active, heap) {
                println!(
                    "Orbita OS: selected GOP mode {}x{} (setup F8)",
                    active.0, active.1
                );
                return;
            }
            if let Some(size) = super::requested_mode() {
                if boot_mode::fits(size, heap)
                    && let Some(m) = gop
                        .modes()
                        .find(|m| usable(m.info()) && m.info().resolution() == size)
                    && ((active == size && usable(&current)) || gop.set_mode(&m).is_ok())
                    && gop.current_mode_info().resolution() == size
                {
                    println!(
                        "Orbita OS: selected GOP mode {}x{} (orbita-mode.txt)",
                        size.0, size.1
                    );
                    return;
                }
                println!(
                    "Orbita OS: requested GOP mode {}x{} unavailable, using auto",
                    size.0, size.1
                );
            }
        }
    }
    // Try the next ranked size when SetMode rejects a listed timing.
    // Do not reset an active matching framebuffer just to clear it.
    let mut ceiling = None;
    for _ in 0..8 {
        let best = gop
            .modes()
            .filter(|m| usable(m.info()))
            .filter(|m| {
                let size = m.info().resolution();
                ceiling.is_none_or(|limit| {
                    boot_mode::rank(size, active, preferred, heap)
                        < boot_mode::rank(limit, active, preferred, heap)
                })
            })
            .max_by_key(|m| boot_mode::rank(m.info().resolution(), active, preferred, heap));
        let Some(mode) = best else { break };
        let size = mode.info().resolution();
        if (size == active && usable(&current) && gop.current_mode_info() == current)
            || (gop.set_mode(&mode).is_ok() && gop.current_mode_info().resolution() == size)
        {
            if primary {
                println!("Orbita OS: selected GOP mode {}x{}", size.0, size.1);
            }
            return;
        }
        println!("Orbita OS: rejected GOP mode {}x{}", size.0, size.1);
        ceiling = Some(size);
    }
}

fn framebuffer(gop: &mut GraphicsOutput) -> Option<FramebufferInfo> {
    let info = gop.current_mode_info();
    let format = format(&info)?;
    let (width, height) = info.resolution();
    let mut buffer = gop.frame_buffer();
    let fb = FramebufferInfo {
        base: buffer.as_mut_ptr(),
        size_bytes: buffer.size(),
        width,
        height,
        stride: info.stride(),
        bytes_per_pixel: 4,
        format,
    };
    fb.valid_aperture().then_some(fb)
}

/// Immutable metadata only. Only the BSP writes these buffers.
#[derive(Clone, Copy)]
pub(crate) struct Head {
    pub(crate) fb: FramebufferInfo,
    pub(crate) panel: Panel,
    /// Optional user-supplied physical panel size, not a framebuffer mode.
    pub(crate) shape: Option<(usize, usize)>,
}

/// Active GOP surfaces with non-overlapping apertures. Physical connector
/// count can exceed the number the firmware chooses to expose.
pub(crate) struct FirmwareOutputs([Option<Head>; MAX_HEADS]);
impl FirmwareOutputs {
    pub(crate) fn empty() -> Self {
        Self([None; MAX_HEADS])
    }

    pub(crate) fn heads(&self) -> impl Iterator<Item = &Head> {
        self.0.iter().flatten()
    }

    fn unique(&self, fb: FramebufferInfo) -> bool {
        self.heads().all(|h| !fb.overlaps(h.fb))
    }

    pub(crate) fn capture(
        &mut self,
        primary: &mut Gop,
        heap: usize,
    ) -> Result<FramebufferInfo, Status> {
        let first = primary.open_params().handle;
        let panel = firmware::identify(first);
        println!("Orbita OS: GOP monitor 1 preferred={:?}", panel.preferred());
        #[cfg(not(any(feature = "phone", feature = "server")))]
        let shape = if crate::vm::active() || from_menu() {
            None
        } else {
            super::requested_dimensions(uefi::cstr16!("orbita-panel.txt"))
        };
        #[cfg(any(feature = "phone", feature = "server"))]
        let shape = None;
        select(primary, heap, &panel, true);
        let mut fb = framebuffer(primary).ok_or(Status::UNSUPPORTED)?;
        self.0[0] = Some(Head { fb, panel, shape });
        if !cfg!(feature = "phone")
            && !crate::vm::active()
            && let Ok(handles) =
                boot::locate_handle_buffer(SearchType::ByProtocol(&GraphicsOutput::GUID))
        {
            let mut scanouts = [None; MAX_HEADS];
            let mut n = 1;
            for &handle in handles.iter().take(32) {
                if n == MAX_HEADS {
                    break;
                }
                if handle == first {
                    continue;
                }
                // Exclude pathless console splitters. Never set a mode on
                // another view of an already bound display.
                let (_, connected, physical) = firmware::priority(handle);
                if !physical && !connected {
                    continue;
                }
                let Some(mut gop) = get(handle) else { continue };
                let Some(initial) = framebuffer(&mut gop) else {
                    continue;
                };
                if !self.unique(initial) {
                    continue;
                }
                let panel = firmware::identify(handle);
                select(&mut gop, heap, &panel, false);
                let Some(next) = framebuffer(&mut gop) else {
                    continue;
                };
                if !self.unique(next) || !boot_mode::fits((next.width, next.height), heap) {
                    continue;
                }
                println!(
                    "Orbita OS: GOP monitor {} mode={}x{} preferred={:?}",
                    n + 1,
                    next.width,
                    next.height,
                    panel.preferred()
                );
                scanouts[n] = Some(handle);
                self.0[n] = Some(Head {
                    fb: next,
                    panel,
                    shape: None,
                });
                n += 1;
            }
            // Some multi-head firmware may remap the console while setting
            // a child mode. Never keep stale addresses in this case.
            let final_fb = framebuffer(primary).ok_or(Status::UNSUPPORTED)?;
            if final_fb != fb {
                fb = final_fb;
                self.0 = [None; MAX_HEADS];
                self.0[0] = Some(Head { fb, panel, shape });
                println!("Orbita OS: GOP console remapped, using primary only");
            } else {
                // Firmware for a third connector can also reassign the
                // second aperture. Validate each captured child after the
                // *last* SetMode, while the protocols are still available.
                for (head, handle) in self.0.iter_mut().zip(scanouts).skip(1) {
                    let Some(handle) = handle else { break };
                    let final_head = get(handle).and_then(|mut gop| framebuffer(&mut gop));
                    if final_head != head.map(|old| old.fb) {
                        *head = None;
                        println!("Orbita OS: skipped remapped GOP output");
                    }
                }
            }
            println!(
                "Orbita OS: GOP handles={} independent={}",
                handles.len(),
                self.heads().count()
            );
        }
        Ok(fb)
    }
}
