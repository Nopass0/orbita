//! Center and stage the read-only screenshot viewer without device or file I/O.

use super::{CaptureBounds, CaptureError, CapturePreview};

/// Pointer sequence for a modal close button; input is relative to the button's hit box.
#[derive(Default)]
pub struct CloseGesture {
    down: bool,
    armed: bool,
}

impl CloseGesture {
    /// Consume the left-button state and return true only after an inside press
    /// followed by an inside release. A press starting outside, a drag release
    /// outside and duplicate events cannot close the viewer.
    pub fn update(&mut self, left_down: bool, inside: bool) -> bool {
        let released = self.down && !left_down && self.armed && inside;
        if self.down != left_down {
            self.armed = left_down && inside;
        }
        self.down = left_down;
        released
    }
}

const GUTTER: usize = 12;
const HEADER: usize = 28;
const EDGE: usize = 8;

/// Physical half-open placement data for a software screenshot viewer.
///
/// The panel includes a reserved header and edges. The image never exceeds
/// the original thumbnail dimensions; small viewports crop neither source nor
/// placement, but receive a resampled preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreviewPanel {
    panel: CaptureBounds,
    image: CaptureBounds,
    close: CaptureBounds,
    viewport: (usize, usize),
    source: (usize, usize),
}

impl PreviewPanel {
    /// Fit `preview` inside a viewport of physical `(width, height)`.
    ///
    /// Returns `None` if either axis is too small for the header, edges and
    /// at least one image pixel, or if it exceeds the supported 16-bit extent.
    ///
    /// ```
    /// use orbita_ui::screenshot::{CapturePreview, PreviewPanel, SoftwareFrame};
    /// let crop = SoftwareFrame::new(&[0x0033_6699], 1, 1, 1).unwrap()
    ///     .capture((0., 0.), (1., 1.), 1.).unwrap();
    /// let preview = CapturePreview::from_region(&crop, (128, 128)).unwrap();
    /// let panel = PreviewPanel::fit(&preview, (128, 128)).unwrap();
    /// assert_eq!(panel.image().right - panel.image().left, 1);
    /// ```
    pub fn fit(preview: &CapturePreview, (w, h): (usize, usize)) -> Option<Self> {
        if w > u16::MAX as usize || h > u16::MAX as usize { return None; }
        const MIN_INNER_WIDTH: usize = 16;
        let limit_w = w.checked_sub(2 * (GUTTER + EDGE))?;
        let limit_h = h.checked_sub(2 * (GUTTER + EDGE) + HEADER)?;
        if limit_w < MIN_INNER_WIDTH || limit_h == 0 { return None; }
        let source = preview.size();
        let (iw, ih) = super::preview::fit(source.0, source.1, limit_w, limit_h);
        let panel_w = iw.max(MIN_INNER_WIDTH) + 2 * EDGE;
        let panel_h = ih + 2 * EDGE + HEADER;
        let (left, top) = ((w - panel_w) / 2, (h - panel_h) / 2);
        let panel = at(left, top, panel_w, panel_h);
        let image = at((w - iw) / 2, top + EDGE + HEADER, iw, ih);
        let close = at(panel.right - EDGE - MIN_INNER_WIDTH, top + EDGE, MIN_INNER_WIDTH, 16);
        Some(Self { panel, image, close, viewport: (w, h), source })
    }

    /// Complete panel rectangle, also the exact raster damage.
    pub fn bounds(&self) -> CaptureBounds { self.panel }

    /// Image rectangle, excluding the header and decorative edges.
    pub fn image(&self) -> CaptureBounds { self.image }

    /// Reserved close-button rectangle, in the same viewport coordinates.
    pub fn close(&self) -> CaptureBounds { self.close }

    /// Draw this panel into a caller-owned XRGB/BGRA buffer.
    ///
    /// `stride` is measured in words. Only the bounds of this panel are
    /// written. The caller may stage this offscreen and decide whether/how to
    /// present it. No source pixels, clipboard or disk state are modified.
    ///
    /// # Errors
    /// Returns `CaptureError::Frame` without partial writes on mismatched
    /// source size or incoherent target extent.
    pub fn paint(&self, preview: &CapturePreview, target: &mut [u32], stride: usize)
        -> Result<(), CaptureError>
    {
        let (w, h) = self.viewport;
        if preview.size() != self.source || stride < w
            || stride.checked_mul(h).is_none_or(|len| len > target.len())
        {
            return Err(CaptureError::Frame);
        }
        for y in self.panel.top..self.panel.bottom {
            target[y * stride + self.panel.left..y * stride + self.panel.right].fill(0xff20_2530);
        }
        let (iw, ih) = (self.image.right - self.image.left, self.image.bottom - self.image.top);
        let (sw, sh) = self.source;
        for y in 0..ih {
            let sy = super::preview::centre(y, sh, ih);
            let row = (self.image.top + y) * stride + self.image.left;
            for (x, pixel) in target[row..row + iw].iter_mut().enumerate() {
                let sx = super::preview::centre(x, sw, iw);
                *pixel = 0xff00_0000 | preview.pixels()[sy * sw + sx];
            }
        }
        for y in self.close.top..self.close.bottom {
            let row = y * stride + self.close.left;
            target[row..row + 16].fill(0xff3d_4658);
            let d = y - self.close.top;
            if (4..12).contains(&d) {
                target[row + d] = 0xffec_f0f7;
                target[row + 15 - d] = 0xffec_f0f7;
            }
        }
        Ok(())
    }
}

fn at(left: usize, top: usize, w: usize, h: usize) -> CaptureBounds {
    CaptureBounds { left, top, right: left + w, bottom: top + h }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::RegionImage;

    #[test]
    fn close_requires_a_complete_inside_click_and_does_not_repeat() {
        let mut close = CloseGesture::default();
        assert!(!close.update(true, false));
        assert!(!close.update(false, true));
        assert!(!close.update(true, true));
        assert!(!close.update(true, false));
        assert!(!close.update(false, false));
        assert!(!close.update(true, true));
        assert!(close.update(false, true));
        assert!(!close.update(false, true));
    }

    #[test]
    fn only_panel_pixels_are_overwritten_and_exact_photo_is_opaque() {
        let image = RegionImage { width: 2, height: 1, rgb: alloc::vec![1, 2, 3, 9, 8, 7] };
        let preview = CapturePreview::from_region(&image, (100, 100)).unwrap();
        let panel = PreviewPanel::fit(&preview, (72, 80)).unwrap();
        let stride = 80;
        let mut target = [0xdeadbeef; 80 * 80];
        panel.paint(&preview, &mut target, stride).unwrap();
        let i = panel.image();
        assert_eq!(&target[i.top * stride + i.left..i.top * stride + i.right], &[0xff01_0203, 0xff09_0807]);
        for (y, row) in target.chunks_exact(stride).enumerate() {
            for (x, &pixel) in row.iter().enumerate() {
                let b = panel.bounds();
                assert_eq!(pixel != 0xdeadbeef, (b.top..b.bottom).contains(&y) && (b.left..b.right).contains(&x));
            }
        }
        assert_eq!(preview.pixels(), &[0x0001_0203, 0x0009_0807]);
    }

    #[test]
    fn scale_is_bounded_and_invalid_buffers_are_not_partially_drawn() {
        let image = RegionImage { width: 122, height: 80, rgb: alloc::vec![212; 122 * 80 * 3] };
        let preview = CapturePreview::from_region(&image, (512, 288)).unwrap();
        assert!(PreviewPanel::fit(&preview, (40, 80)).is_none());
        assert!(PreviewPanel::fit(&preview, (usize::MAX, 80)).is_none());
        let panel = PreviewPanel::fit(&preview, (80, 100)).unwrap();
        assert_eq!(panel.image().right - panel.image().left, 40);
        assert_eq!(panel.image().bottom - panel.image().top, 26);
        let mut target = [0xaabbccdd; 80 * 100 - 1];
        assert_eq!(panel.paint(&preview, &mut target, 80), Err(CaptureError::Frame));
        assert!(target.iter().all(|p| *p == 0xaabbccdd));
    }
}
