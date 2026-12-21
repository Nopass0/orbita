//! Stream decoded RGB frames into the window's single `<video id="media">`
//! surface. The application keeps control of decoding, timing and seeking.
use super::{call, nr};

/// Largest supported frame width in pixels.
pub const MAX_WIDTH: u32 = 960;
/// Largest supported frame height in pixels.
pub const MAX_HEIGHT: u32 = 720;

/// Replace the current picture without rebuilding the scene. Rows must be
/// packed from top to bottom, three bytes (red, green, blue) per pixel.
/// The host copies accepted pixels before returning. A rejected update
/// leaves the last valid picture on screen.
pub fn present(rgb: &[u8], width: u32, height: u32) -> bool {
    submit(rgb, width, height, call)
}

fn submit(
    rgb: &[u8],
    width: u32,
    height: u32,
    send: impl FnOnce(u64, u64, u64, u64, u64) -> u64,
) -> bool {
    nr::frame_len(width as u64, height as u64) == Some(rgb.len())
        && send(nr::VIEW_FRAME, rgb.as_ptr() as u64, rgb.len() as u64, width as u64, height as u64) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_dimensions_and_tightly_packed_rows_before_sending() {
        for (len, w, h) in [(0, 0, 1), (0, 1, 0), (3, 2, 1), (7, 1, 2), (6, u32::MAX, u32::MAX)] {
            assert!(!submit(&[0; 7][..len], w, h, |_, _, _, _, _| panic!("invalid frame sent")));
        }
        assert!(!submit(&[0; 2883], 961, 1, |_, _, _, _, _| unreachable!()));
        assert!(!submit(&[0; 2163], 1, 721, |_, _, _, _, _| unreachable!()));
    }

    #[test]
    fn forwards_rgb_without_encoding_and_reports_rejection() {
        let data = [1, 2, 3, 4, 5, 6];
        assert!(submit(&data, 2, 1, |op, ptr, len, w, h| {
            assert_eq!((op, ptr, len, w, h), (nr::VIEW_FRAME, data.as_ptr() as u64, 6, 2, 1));
            0
        }));
        assert!(!submit(&data, 1, 2, |_, _, _, _, _| u64::MAX));
    }
}
