//! A single GOP surface. Keyboard-only machines never show a pointer.
//! A pointer move by itself costs at most two 16 x 22 blits.
use super::*;
use core::slice;
use orbita_setup::ui::Screen;
use orbita_video::{
    boot_mode::{self, setup_fits},
    firmware,
};
use uefi::Identify;
use uefi::{
    boot::ScopedProtocol,
    proto::console::gop::{BltOp, BltPixel, BltRegion, GraphicsOutput},
};

pub(super) struct Display {
    gop: ScopedProtocol<GraphicsOutput>,
    pub screen: Screen,
    pub width: usize,
    pub height: usize,
    cursor: Option<(usize, usize)>,
    saved: bool,
    manual: bool,
}
impl Display {
    pub(super) fn open() -> Result<Self> {
        let handles =
            boot::locate_handle_buffer(boot::SearchType::ByProtocol(&GraphicsOutput::GUID))
                .map_err(|_| Error::Unsupported)?;
        // Keep the first device on equal priority, just as the kernel does.
        let handle = handles
            .iter()
            .take(32)
            .copied()
            .rev()
            .max_by_key(|&h| firmware::priority(h))
            .ok_or(Error::Unsupported)?;
        let preferred = firmware::identify(handle).preferred();
        // SAFETY: the single setup loop owns GOP access. No parallel writes
        // through the text console. Drop it before starting the demo kernel.
        let mut gop = unsafe { borrow::<GraphicsOutput>(handle) }.ok_or(Error::Unsupported)?;
        let current = gop.current_mode_info().resolution();
        trace!(
            "firmware {}x{} preferred {preferred:?}",
            current.0, current.1
        );
        // A wide active mode carries information even when the firmware
        // exposes no EDID protocol. Do not reset it to a 16:10 canvas.
        if preferred.is_some() || !setup_fits(current) || current.0 < 960 {
            let next = gop
                .modes()
                .filter(|m| setup_fits(m.info().resolution()))
                .max_by_key(|m| {
                    boot_mode::rank(m.info().resolution(), current, preferred, usize::MAX)
                });
            if let Some(mode) = next
                && mode.info().resolution() != current
            {
                let _ = gop.set_mode(&mode);
            }
        }
        let (width, height) = gop.current_mode_info().resolution();
        if !setup_fits((width, height)) {
            return Err(Error::Unsupported);
        }
        let screen = Screen::new(width, height)?;
        let saved = uefi::system::with_stdout(|out| {
            let prior = out.cursor_visible();
            let _ = out.enable_cursor(false);
            prior
        });
        trace!("display {width}x{height}");
        Ok(Self {
            gop,
            screen,
            width,
            height,
            cursor: None,
            saved,
            manual: false,
        })
    }

    /// Switch only to a mode advertised by this handle. Allocate before
    /// changing GOP so exhausted memory never leaves a stale hit-test map.
    pub(super) fn next_mode(&mut self) -> Result<bool> {
        let current = (self.width, self.height);
        let mut cursor = current;
        for _ in 0..self.gop.modes().len().min(128) {
            let Some(mode) = self
                .gop
                .modes()
                .filter(|m| {
                    let size = m.info().resolution();
                    size != cursor && setup_fits(size)
                })
                .max_by_key(|m| boot_mode::cycle(m.info().resolution(), cursor))
            else {
                break;
            };
            let requested = mode.info().resolution();
            if requested == current {
                break;
            }
            cursor = requested;
            let Ok(screen) = Screen::new(requested.0, requested.1) else {
                continue;
            };
            let _ = self.gop.set_mode(&mode);
            let actual = self.gop.current_mode_info().resolution();
            if actual == current {
                continue;
            }
            self.screen = if actual == requested {
                screen
            } else {
                Screen::new(actual.0, actual.1)?
            };
            (self.width, self.height) = actual;
            self.manual = true;
            self.cursor = None;
            trace!("manual display {}x{}", self.width, self.height);
            return Ok(true);
        }
        Ok(false)
    }

    /// Mark only a deliberate F8 selection for this one launch. No NVRAM
    /// change or disk write. The child cannot outlive its static option.
    pub(super) fn inherit(&self, image: Handle) {
        if self.manual
            && let Ok(mut loaded) =
                boot::open_protocol_exclusive::<uefi::proto::loaded_image::LoadedImage>(image)
        {
            let marker = firmware::KEEP_MODE;
            // SAFETY: a static, aligned, null-terminated UCS-2 string held
            // by the parent for the entire synchronous StartImage call.
            unsafe {
                loaded.set_load_options(marker.as_ptr().cast(), marker.num_bytes() as u32);
            }
        }
    }

    fn paint(&mut self, [x, y, w, h]: [usize; 4]) -> Result<()> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        let pixels = self.screen.pixels();
        // SAFETY: BltPixel is repr(C) four bytes of B,G,R,padding. On the
        // x86-64 target this is the little-endian layout of 0xAARRGGBB.
        // It permits every bit pattern, has alignment one and is only read.
        const _: () = assert!(size_of::<BltPixel>() == 4 && align_of::<BltPixel>() == 1);
        let buffer =
            unsafe { slice::from_raw_parts(pixels.as_ptr().cast::<BltPixel>(), pixels.len()) };
        self.gop
            .blt(BltOp::BufferToVideo {
                buffer,
                src: BltRegion::SubRectangle {
                    coords: (x, y),
                    px_stride: self.width,
                },
                dest: (x, y),
                dims: (w, h),
            })
            .map_err(|_| Error::Unsupported)
    }

    pub(super) fn present(&mut self, cursor: Option<(usize, usize)>, changed: bool) -> Result<()> {
        if let Some((x, y)) = self.cursor.filter(|_| cursor != self.cursor) {
            self.paint([x, y, 16.min(self.width - x), 22.min(self.height - y)])?
        }
        if changed {
            self.paint(self.screen.bounds())?
        }
        self.cursor = cursor;
        if let Some((x, y)) = cursor {
            let w = 16.min(self.width - x);
            let h = 22.min(self.height - y);
            let mut buf = [BltPixel::new(255, 255, 255); 16 * 22];
            for j in 0..h {
                for i in 0..w {
                    let value = CURSOR[j].as_bytes().get(i).copied();
                    buf[j * w + i] = match value {
                        Some(b'#') => BltPixel::new(18, 26, 48),
                        Some(b'+') => BltPixel::new(248, 251, 255),
                        _ => BltPixel::from(self.screen.pixels()[(y + j) * self.width + x + i]),
                    };
                }
            }
            self.gop
                .blt(BltOp::BufferToVideo {
                    buffer: &buf,
                    src: BltRegion::Full,
                    dest: (x, y),
                    dims: (w, h),
                })
                .map_err(|_| Error::Unsupported)?
        }
        Ok(())
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        uefi::system::with_stdout(|out| {
            let _ = out.enable_cursor(self.saved);
        });
    }
}

const CURSOR: [&str; 22] = [
    "##",
    "#+#",
    "#++#",
    "#+++#",
    "#++++#",
    "#+++++#",
    "#++++++#",
    "#+++++++#",
    "#++++++++#",
    "#+++++++++#",
    "#++++++++++#",
    "#+++++++++++#",
    "#++++++++++++#",
    "#+++++++++++++#",
    "#++++++++######",
    "#++++#+++#",
    "#++## #+++#",
    "#+#   #+++#",
    "##     #+++#",
    "       #+++#",
    "        ###",
    "",
];
