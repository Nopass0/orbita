//! Integer cursor damage, independent of scene drawing.

use super::CaptureBounds;

const RADIUS: usize = 6;

/// Clip a one-pixel crosshair centred at the logical cursor to the frame.
///
/// `cursor` holds logical points, `scale` converts them to physical pixels,
/// and `frame` is the physical width and height. Returns horizontal then
/// vertical half-open strips, or `None` for invalid or off-screen positions.
/// Both old strips can be restored from the same clean frame before painting
/// updated overlays; they are never part of the captured crop.
///
/// ```
/// use orbita_ui::screenshot::crosshair_bounds;
/// let [horizontal, vertical] = crosshair_bounds((0.0, 0.0), 1.0, (16, 10)).unwrap();
/// assert_eq!((horizontal.left, horizontal.right), (0, 7));
/// assert_eq!((vertical.top, vertical.bottom), (0, 7));
/// ```
pub fn crosshair_bounds(
    cursor: (f32, f32),
    scale: f32,
    frame: (usize, usize),
) -> Option<[CaptureBounds; 2]> {
    if !scale.is_finite() || scale <= 0.0 || frame.0 == 0 || frame.1 == 0
        || frame.0 > u16::MAX as usize || frame.1 > u16::MAX as usize
    {
        return None;
    }
    let x = cursor.0 * scale;
    let y = cursor.1 * scale;
    if !x.is_finite() || !y.is_finite()
        || x < 0.0 || y < 0.0 || x >= frame.0 as f32 || y >= frame.1 as f32
    {
        return None;
    }
    let (x, y) = (x as usize, y as usize);
    Some([
        CaptureBounds { left: x.saturating_sub(RADIUS), top: y,
            right: (x + RADIUS + 1).min(frame.0), bottom: y + 1 },
        CaptureBounds { left: x, top: y.saturating_sub(RADIUS),
            right: x + 1, bottom: (y + RADIUS + 1).min(frame.1) },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_clips_at_each_edge_and_uses_physical_centres() {
        let f = (20, 16);
        for (x, y) in [(0usize, 0usize), (0, 15), (19, 0), (19, 15), (10, 7)] {
            let [h, v] = crosshair_bounds((x as f32 / 2.0, y as f32 / 2.0), 2.0, f).unwrap();
            assert_eq!(h, CaptureBounds { left: x.saturating_sub(6), top: y,
                right: (x + 7).min(20), bottom: y + 1 });
            assert_eq!(v, CaptureBounds { left: x, top: y.saturating_sub(6),
                right: x + 1, bottom: (y + 7).min(16) });
        }
        assert_eq!(crosshair_bounds((0.9, 0.4), 2.0, (2, 1)).unwrap()[1].left, 1);
    }

    #[test]
    fn cursor_rejects_invalid_nonvisible_or_unrepresentable_coordinates() {
        for pos in [(-0.01, 0.0), (20.0, 0.0), (0.0, 16.0), (f32::NAN, 0.0), (f32::MAX, 0.0)] {
            assert!(crosshair_bounds(pos, 1.0, (20, 16)).is_none());
        }
        assert!(crosshair_bounds((0.0, 0.0), 0.0, (20, 16)).is_none());
        assert!(crosshair_bounds((0.0, 0.0), 1.0, (0, 0)).is_none());
    }
}
