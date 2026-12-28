//! Bounded region capture from an already-rendered, explicitly supplied software frame.
//!
//! This has no framebuffer access, global shortcut, clipboard or filesystem
//! effects. The caller owns permission and whether a frame is capturable.

use alloc::vec::Vec;
use crate::math::{ceil, floor};
mod bands;
pub use bands::collect_bands;
#[cfg(feature = "system")]
pub mod export;
mod interaction;
mod overlay;
pub use overlay::crosshair_bounds;
mod png;
mod preview;
pub use preview::CapturePreview;
mod selection;
mod viewer;
pub use viewer::{CloseGesture, PreviewPanel};

pub use interaction::CaptureInteraction;
pub use selection::{Selection, SelectionEvent};

/// Maximum memory in an individual captured RGB8 image.
pub const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

/// Why the frame or requested region could not be captured.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureError {
    /// Width, height, stride, or available pixels are inconsistent.
    Frame,
    /// Scale or a corner does not represent a finite position.
    Coordinates,
    /// The drag encloses no pixels within the source frame.
    Empty,
    /// The RGB crop or encoded output exceeds its byte limit.
    TooLarge,
    /// The allocator could not reserve space for the bounded result.
    Allocation,
}

/// A tight, top-to-bottom RGB8 crop. Pixels do not contain stride padding.
#[derive(Debug)]
pub struct RegionImage {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

impl RegionImage {
    /// Width in physical pixels.
    pub fn width(&self) -> usize { self.width }
    /// Height in physical pixels.
    pub fn height(&self) -> usize { self.height }
    /// Contiguous RGB8 rows, with no alpha byte or row padding.
    pub fn rgb(&self) -> &[u8] { &self.rgb }
}

/// Half-open physical bounds of a capturable software region.
///
/// Use the same bounds for the in-memory crop and for displaying its
/// border. No frame memory is accessed by calculating bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureBounds {
    /// Leftmost included pixel.
    pub left: usize,
    /// Topmost included row.
    pub top: usize,
    /// First column outside the region.
    pub right: usize,
    /// First row outside the region.
    pub bottom: usize,
}

impl CaptureBounds {
    /// Convert the logical corners into the pixels covered within the frame.
    ///
    /// `frame_size` is physical width and height; `scale` maps logical points
    /// to pixels. Drag order does not matter. The 8 MiB RGB8 limit is applied
    /// before allocating, so an outline does not promise an unavailable crop.
    ///
    /// # Errors
    /// Rejects unsupported dimensions, a non-positive/non-finite scale,
    /// a zero or nonoverlapping area, and regions over the size limit.
    pub fn between(
        start: (f32, f32), end: (f32, f32), scale: f32, frame_size: (usize, usize),
    ) -> Result<Self, CaptureError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(CaptureError::Coordinates);
        }
        let (width, height) = frame_size;
        if width == 0 || height == 0 || width > u16::MAX as usize || height > u16::MAX as usize {
            return Err(CaptureError::Frame);
        }
        let (left, right) = axis(start.0, end.0, scale, width)?;
        let (top, bottom) = axis(start.1, end.1, scale, height)?;
        let bounds = Self { left, top, right, bottom };
        bounds.byte_len()?;
        Ok(bounds)
    }

    fn byte_len(self) -> Result<usize, CaptureError> {
        (self.right - self.left).checked_mul(self.bottom - self.top)
            .and_then(|pixels| pixels.checked_mul(3))
            .filter(|&bytes| bytes <= MAX_CAPTURE_BYTES)
            .ok_or(CaptureError::TooLarge)
    }
}

/// A read-only view of an existing software framebuffer.
/// Each word uses 0xAARRGGBB as a number, independent of host endianness.
pub struct SoftwareFrame<'a> {
    pixels: &'a [u32],
    stride: usize,
    width: usize,
    height: usize,
}

impl<'a> SoftwareFrame<'a> {
    /// Validate a frame without copying it. Dimensions and stride are in pixels.
    /// The final row needs only its visible pixels. A zero dimension, insufficient
    /// stride, integer overflow or short input returns `CaptureError::Frame`.
    pub fn new(pixels: &'a [u32], width: usize, height: usize, stride: usize)
        -> Result<Self, CaptureError>
    {
        if width == 0 || height == 0 || stride < width
            || width > u16::MAX as usize || height > u16::MAX as usize
        {
            return Err(CaptureError::Frame);
        }
        let minimum = (height - 1).checked_mul(stride)
            .and_then(|offset| offset.checked_add(width)).ok_or(CaptureError::Frame)?;
        if pixels.len() < minimum {
            return Err(CaptureError::Frame);
        }
        Ok(Self { pixels, stride, width, height })
    }

    /// Capture the rectangle between logical corners, in either drag direction.
    ///
    /// The uniform physical/logical `scale` must be finite and positive.
    /// Coordinates are clipped to this frame; only partially covered edge
    /// pixels are rounded outward. A zero-width or zero-height drag stays
    /// empty. Unrepresentable coordinates, an empty intersection or an image
    /// above the byte limit are rejected before allocation.
    ///
    /// ```
    /// use orbita_ui::screenshot::SoftwareFrame;
    /// let frame = SoftwareFrame::new(&[0x00123456], 1, 1, 1).unwrap();
    /// assert_eq!(frame.capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap().rgb(), &[0x12, 0x34, 0x56]);
    /// ```
    pub fn capture(&self, start: (f32, f32), end: (f32, f32), scale: f32)
        -> Result<RegionImage, CaptureError>
    {
        let bounds = CaptureBounds::between(start, end, scale, (self.width, self.height))?;
        let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let len = bounds.byte_len()?;
        let mut rgb = Vec::new();
        rgb.try_reserve_exact(len).map_err(|_| CaptureError::Allocation)?;
        for y in bounds.top..bounds.bottom {
            let first = y * self.stride + bounds.left;
            for &pixel in &self.pixels[first..first+width] {
                rgb.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
            }
        }
        Ok(RegionImage { width, height, rgb })
    }
}

fn axis(a: f32, b: f32, scale: f32, size: usize) -> Result<(usize, usize), CaptureError> {
    let (a, b) = (a * scale, b * scale);
    if !a.is_finite() || !b.is_finite() {
        return Err(CaptureError::Coordinates);
    }
    let low = a.min(b).max(0.0);
    let high = a.max(b).min(size as f32);
    if high <= low {
        return Err(CaptureError::Empty);
    }
    Ok((floor(low) as usize, ceil(high) as usize))
}

#[cfg(test)]
pub(crate) mod tests;
