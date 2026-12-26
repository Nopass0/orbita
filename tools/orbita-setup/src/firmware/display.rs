//! A single GOP surface. Keyboard-only machines never show a pointer.
//! A pointer move by itself costs at most two 16 x 22 blits.
use super::*;
use core::slice;
use orbita_setup::ui::Screen;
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
}
fn valid((x, y): (usize, usize)) -> bool {
    (640..=1920).contains(&x) && (480..=1200).contains(&y) && x >= y
}

impl Display {
    pub(super) fn open() -> Result<Self> {
        let handle =
            boot::get_handle_for_protocol::<GraphicsOutput>().map_err(|_| Error::Unsupported)?;
        // SAFETY: the single setup loop owns GOP access. No parallel writes
        // through the text console. Drop it before starting the demo kernel.
        let mut gop = unsafe { borrow::<GraphicsOutput>(handle) }.ok_or(Error::Unsupported)?;
        let current = gop.current_mode_info().resolution();
        if !valid(current) || current.0 < 960 || current.0 > 1600 {
            let next = gop
                .modes()
                .filter(|m| valid(m.info().resolution()))
                .min_by_key(|m| {
                    let (x, y) = m.info().resolution();
                    x.abs_diff(1280) + y.abs_diff(800)
                });
            if let Some(mode) = next
                && mode.info().resolution() != current
            {
                let _ = gop.set_mode(&mode);
            }
        }
        let (width, height) = gop.current_mode_info().resolution();
        if !valid((width, height)) {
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
        })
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
