//! Internal prototype for bounded surface updates, not a shipped syscall ABI.
//!
//! A future compositor consumes opaque BGRX8888 tiles; guest applications
//! never receive a framebuffer pointer. This module validates geometry only.
//! Process ownership, user memory validation and frame publication are separate.

use core::ops::Range;

/// Maximum extent on one axis in the first prototype.
pub const MAX_SURFACE_EDGE: u32 = 2048;
/// Maximum readable guest span for a single tile upload.
pub const MAX_TILE_BYTES: u32 = 64 * 1024;
const BYTES_PER_PIXEL: u32 = 4;

/// One destination rectangle in surface-local pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tile {
    /// Left edge, zero based.
    pub x: u32,
    /// Top edge, zero based.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Checked source and destination row geometry for one upload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UploadPlan {
    source_pitch: u32,
    source_len: u32,
    dest_pitch: u32,
    dest_start: u32,
    row_bytes: u32,
    rows: u32,
}

/// Validation failure categories, internal until the syscall version is set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    /// Empty or out-of-policy surface dimensions.
    InvalidSurface,
    /// Empty or out-of-bounds rectangle.
    InvalidTile,
    /// Invalid source pitch or more bytes than the per-call budget.
    InvalidPitchOrSize,
    /// Supplied source region ends before the last row.
    ShortSource,
}

impl UploadPlan {
    /// Number of tile rows containing pixels, excluding trailing padding.
    pub const fn rows(self) -> u32 { self.rows }

    /// Minimum readable source span including padding only between rows.
    pub const fn source_len(self) -> u32 { self.source_len }

    /// Source and destination byte intervals for row `index`.
    ///
    /// Offsets are relative to the start of the respective buffers. Returns
    /// `None` for an index outside this plan. These intervals do not authorize
    /// either memory access.
    pub fn row(self, index: u32) -> Option<(Range<u32>, Range<u32>)> {
        if index >= self.rows {
            return None;
        }
        let src = index * self.source_pitch;
        let dst = self.dest_start + index * self.dest_pitch;
        Some((src..src + self.row_bytes, dst..dst + self.row_bytes))
    }
}

/// Validate a BGRX8888 tile before staging a future compositor update.
///
/// `width` and `height` describe the host surface, `tile` is the
/// destination, and `source_pitch` and `available` are guest byte counts.
/// No pointers are accepted or accessed. The maximum read span is 64 KiB,
/// regardless of the guest's claimed buffer length.
///
/// ```
/// use orbita_abi::surface_draft::{plan_upload, Tile};
/// let tile = Tile { x: 2, y: 1, width: 3, height: 2 };
/// let upload = plan_upload(10, 5, tile, 16, 28).unwrap();
/// assert_eq!(upload.row(1), Some((16..28, 88..100)));
/// ```
pub fn plan_upload(
    width: u32,
    height: u32,
    tile: Tile,
    source_pitch: u32,
    available: u32,
) -> Result<UploadPlan, LayoutError> {
    use LayoutError::*;
    if width == 0 || height == 0 || width > MAX_SURFACE_EDGE || height > MAX_SURFACE_EDGE {
        return Err(InvalidSurface);
    }
    // Subtraction after checking the origins avoids overflow at raw call widths.
    if tile.width == 0 || tile.height == 0 || tile.x >= width || tile.y >= height
        || tile.width > width - tile.x || tile.height > height - tile.y
    {
        return Err(InvalidTile);
    }
    let row_bytes = tile.width * BYTES_PER_PIXEL;
    if source_pitch < row_bytes || source_pitch > MAX_TILE_BYTES || source_pitch % 4 != 0 {
        return Err(InvalidPitchOrSize);
    }
    let source_len = (tile.height - 1)
        .checked_mul(source_pitch)
        .and_then(|n| n.checked_add(row_bytes))
        .filter(|n| *n <= MAX_TILE_BYTES)
        .ok_or(InvalidPitchOrSize)?;
    if available < source_len {
        return Err(ShortSource);
    }
    let dest_pitch = width * BYTES_PER_PIXEL;
    Ok(UploadPlan {
        source_pitch,
        source_len,
        dest_pitch,
        dest_start: tile.y * dest_pitch + tile.x * BYTES_PER_PIXEL,
        row_bytes,
        rows: tile.height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_edge_and_padding_do_not_include_a_trailing_stride() {
        let tile = Tile { x: 7, y: 3, width: 3, height: 2 };
        let plan = plan_upload(10, 5, tile, 16, 28).unwrap();
        assert_eq!(plan.rows(), 2);
        assert_eq!(plan.source_len(), 28);
        assert_eq!(plan.row(0), Some((0..12, 148..160)));
        assert_eq!(plan.row(1), Some((16..28, 188..200)));
        assert_eq!(plan.row(2), None);
        assert_eq!(plan_upload(10, 5, tile, 16, 27), Err(LayoutError::ShortSource));
    }

    #[test]
    fn rejects_invalid_geometry_and_limits_the_per_call_span() {
        let tile = Tile { x: 0, y: 0, width: 128, height: 128 };
        assert_eq!(plan_upload(1920, 1080, tile, 512, u32::MAX).unwrap().source_len(), 65536);
        assert_eq!(plan_upload(1920, 1080, tile, 516, u32::MAX), Err(LayoutError::InvalidPitchOrSize));
        assert_eq!(plan_upload(1920, 1080, tile, 511, u32::MAX), Err(LayoutError::InvalidPitchOrSize));
        assert_eq!(plan_upload(u32::MAX, 1080, tile, 512, 65536), Err(LayoutError::InvalidSurface));
        assert_eq!(plan_upload(1920, 1080, Tile { x: u32::MAX, ..tile }, 512, 65536), Err(LayoutError::InvalidTile));
        assert_eq!(plan_upload(1920, 1080, Tile { width: u32::MAX, ..tile }, 512, 65536), Err(LayoutError::InvalidTile));
    }
}
