//! Copy one completed software frame only when a modal operation needs it.

use super::CaptureError;
use alloc::vec::Vec;
use core::ops::Range;

/// Join consecutive, tightly packed strips from a single finished frame.
/// The caller must own the renderer and have restored its hardware pointer.
/// No partial frame is returned on invalid pitch, missing rows, or allocation failure.
pub fn collect_bands<'a>(
    width: usize,
    height: usize,
    bands: impl IntoIterator<Item = (Range<usize>, &'a [u32])>,
) -> Result<Vec<u32>, CaptureError> {
    let count = width
        .checked_mul(height)
        .filter(|&n| n != 0)
        .ok_or(CaptureError::Frame)?;
    let mut pixels = Vec::new();
    let mut next = 0;
    for (rows, source) in bands {
        if rows.start != next
            || rows.end > height
            || rows.is_empty()
            || source.len() != rows.len() * width
        {
            return Err(CaptureError::Frame);
        }
        if next == 0 {
            pixels
                .try_reserve_exact(count)
                .map_err(|_| CaptureError::Allocation)?;
        }
        pixels.extend_from_slice(source);
        next = rows.end;
    }
    if next != height {
        return Err(CaptureError::Frame);
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::SoftwareFrame;

    #[test]
    fn selection_crosses_a_band_boundary_without_aliasing_the_renderer() {
        let mut upper = [0x00112233; 4];
        let lower = [0x00aabbcc; 2];
        let scene = collect_bands(2, 3, [(0..2, upper.as_slice()), (2..3, &lower)]).unwrap();
        upper.fill(0);
        let crop = SoftwareFrame::new(&scene, 2, 3, 2)
            .unwrap()
            .capture((1., 1.), (2., 3.), 1.)
            .unwrap();
        assert_eq!(crop.rgb(), [0x11, 0x22, 0x33, 0xaa, 0xbb, 0xcc]);
    }

    #[test]
    fn incomplete_reordered_and_wrong_stride_strips_never_escape() {
        let line = [0u32, 1];
        let row = line.as_slice();
        for broken in [
            [(1..2, row), (0..1, row)],
            [(0..1, row), (0..1, row)],
            [(0..1, row), (1..1, row)],
            [(0..1, row), (1..2, &row[..1])],
            [(0..1, row), (2..3, row)],
            [(0..1, row), (1..3, row)],
        ] {
            assert_eq!(collect_bands(2, 2, broken), Err(CaptureError::Frame));
        }
        for (w, h) in [(0, 2), (2, 0), (2, 2), (usize::MAX, 2)] {
            assert_eq!(collect_bands(w, h, [(0..1, row)]), Err(CaptureError::Frame));
        }
    }
}
