//! Stream decoded RGB frames into the window's single `<video id="media">`
//! surface. The application keeps control of decoding, timing and seeking.
use super::{call, nr};

/// Conservative width limit used by the video decoders.
pub const MAX_WIDTH: u32 = 960;
/// Largest supported width of a single RGB24 picture.
pub const MAX_PICTURE_WIDTH: u32 = 1280;
/// Largest supported frame height in pixels.
pub const MAX_HEIGHT: u32 = 720;
/// Physical width limit for a dedicated browser workspace surface.
pub const MAX_BROWSER_WIDTH: u32 = nr::BROWSER_FRAME_WIDTH;
/// Physical height limit for a dedicated browser workspace surface.
pub const MAX_BROWSER_HEIGHT: u32 = nr::BROWSER_FRAME_HEIGHT;

/// Queue a short mono signed PCM block. Returns false if the device is absent,
/// the queue is full or the rate is outside 8000..=48000 Hz. Never waits for DMA.
pub fn audio(samples: &[i16], rate: u32) -> bool {
    nr::pcm_bytes(samples.len() as u64, rate as u64).is_some()
        && call(nr::MEDIA_AUDIO, samples.as_ptr() as u64, samples.len() as u64, rate as u64, 0) == 0
}

/// Flush the active window's pending PCM on pause or discontinuous playback.
pub fn audio_clear() {
    let _ = call(nr::MEDIA_SILENCE, 0, 0, 0, 0);
}

/// Return the current browser's pending output samples, excluding mixed DMA.
/// A missing device or any process outside an active browser returns None.
pub fn browser_audio_pending() -> Option<usize> {
    let value = call(nr::BROWSER_AUDIO_PENDING, 0, 0, 0, 0);
    (value != u64::MAX).then_some(value as usize)
}

#[test]
fn audio_buffers_have_checked_lengths_and_supported_rates() {
    assert_eq!(nr::pcm_bytes(4096, 48000), Some(8192));
    assert_eq!(nr::pcm_bytes(1, 8000), Some(2));
    for (samples, hz) in [(0, 44100), (1, 7999), (1, 48001), (4097, 22050), (u64::MAX, 10000)] {
        assert!(nr::pcm_bytes(samples, hz).is_none());
    }
}

/// Replace the current picture without rebuilding the scene. Rows must be
/// packed from top to bottom, three bytes (red, green, blue) per pixel.
/// The host copies accepted pixels before returning. A rejected update
/// leaves the last valid picture on screen.
pub fn present(rgb: &[u8], width: u32, height: u32) -> bool {
    submit(rgb, width, height, call)
}

/// Attach one tightly packed RGB24 frame to the pending browser reply.
/// Only the registered browser workspace can publish a Full HD surface.
/// The kernel exposes the pixels and their matching response together.
pub fn present_browser(rgb: &[u8], width: u32, height: u32) -> bool {
    submit_frame(rgb, width, height, nr::browser_frame_len, call)
}

fn submit(
    rgb: &[u8],
    width: u32,
    height: u32,
    send: impl FnOnce(u64, u64, u64, u64, u64) -> u64,
) -> bool {
    submit_frame(rgb, width, height, nr::frame_len, send)
}

pub(super) fn submit_frame(
    rgb: &[u8],
    width: u32,
    height: u32,
    frame_len: fn(u64, u64) -> Option<usize>,
    send: impl FnOnce(u64, u64, u64, u64, u64) -> u64,
) -> bool {
    frame_len(width as u64, height as u64) == Some(rgb.len())
        && send(nr::VIEW_FRAME, rgb.as_ptr() as u64, rgb.len() as u64, width as u64, height as u64) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_row_is_forwarded_once_without_enlarging_video_frames() {
        let row = [0; MAX_BROWSER_WIDTH as usize * 3];
        assert!(submit_frame(&row, 1920, 1, nr::browser_frame_len, |op, ptr, len, w, h| {
            assert_eq!((op, ptr, len, w, h), (nr::VIEW_FRAME, row.as_ptr() as u64, 5760, 1920, 1));
            0
        }));
        assert!(!submit(&row, 1920, 1, |_, _, _, _, _| unreachable!()));
        assert!(!submit_frame(&row[..5759], 1920, 1, nr::browser_frame_len, |_, _, _, _, _| unreachable!()));
        assert!(!submit_frame(&row, 1, 1920, nr::browser_frame_len, |_, _, _, _, _| unreachable!()));
    }

    #[test]
    fn validates_dimensions_and_tightly_packed_rows_before_sending() {
        for (len, w, h) in [(0, 0, 1), (0, 1, 0), (3, 2, 1), (7, 1, 2), (6, u32::MAX, u32::MAX)] {
            assert!(!submit(&[0; 7][..len], w, h, |_, _, _, _, _| panic!("invalid frame sent")));
        }
        assert!(!submit(&[0; 3843], 1281, 1, |_, _, _, _, _| unreachable!()));
        assert!(submit(&[0; 3840], MAX_PICTURE_WIDTH, 1, |_, _, _, _, _| 0));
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
