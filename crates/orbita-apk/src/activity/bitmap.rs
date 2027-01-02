//! Bitmap support for a single confirmed ACTION_GET_CONTENT result.
//! Decoding belongs to the native photo worker. The DEX event has read-only
//! access to original-size pixels, with no reusable URI or filesystem path.
use super::*;
use crate::dex::CameraOp;

/// The native decoder produces a premultiplied ARGB buffer. The app can
/// sample it in straight ARGB through Bitmap.getPixel during its callback.
pub struct MediaBitmap {
    pub(super) width: usize,
    pub(super) height: usize,
    pixels: Arc<Vec<u32>>,
}

impl MediaBitmap {
    /// Four megapixels, at most 16 MiB shared with the compositor.
    pub const MAX_PIXELS: usize = 4 * 1024 * 1024;

    /// Accept only the complete immutable output of the native decoder.
    pub fn new(width: usize, height: usize, pixels: Arc<Vec<u32>>) -> Option<Self> {
        if width == 0
            || height == 0
            || pixels.len() > Self::MAX_PIXELS
            || width.checked_mul(height)? != pixels.len()
        {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    pub(super) fn pixel(&self, x: i32, y: i32) -> Result<i32> {
        let (x, y) = (
            usize::try_from(x).map_err(|_| Bad)?,
            usize::try_from(y).map_err(|_| Bad)?,
        );
        if x >= self.width || y >= self.height {
            return Err(Bad);
        }
        Ok(straight(self.pixels[y * self.width + x]))
    }
}

/// Android Bitmap.getPixel returns straight ARGB for any native source.
pub(super) fn straight(pixel: u32) -> i32 {
    let [a, r, g, b] = pixel.to_be_bytes();
    if a == 0 {
        return 0;
    }
    let alpha = u16::from(a);
    let channel = |n: u8| ((u16::from(n) * 255 + alpha / 2) / alpha).min(255) as u8;
    i32::from_be_bytes([a, channel(r), channel(g), channel(b)])
}

impl Activity {
    /// Only decode a selected file for a program that actually calls an
    /// image API. Ordinary MIME/byte readers pay no decoding overhead.
    pub fn wants_media_bitmap(&self) -> bool {
        self.media_request().is_some()
            && self.program.methods.iter().flatten().any(|m| {
                m.ops.iter().any(|op| {
                    matches!(
                        op,
                        Op::Invoke {
                            target: Call::Camera(CameraOp::Decode | CameraOp::Uri),
                            ..
                        }
                    )
                })
            })
    }

    /// ImageView chosen by the callback. This does not expose the pixels
    /// to DEX after the callback or retain the source file.
    pub fn media_view(&self) -> Option<usize> {
        if self.closed {
            None
        } else {
            self.state.media_view
        }
    }
}

impl Budget {
    // Permit the exact Bitmap calls used by a picker result. Do not lift
    // the generic transfer restriction on camera, permission or navigation.
    pub(super) fn selected_bitmap_call(&self, target: Call, params: &[Value]) -> bool {
        use CameraOp::*;
        self.selected
            && matches!(
                (target, params),
                (
                    Call::Camera(Decode),
                    [Value::Transfer(drops::Ref::Stream(_))]
                ) | (
                    Call::Camera(Uri),
                    [Value::Object(_), Value::Transfer(drops::Ref::Uri)]
                ) | (
                    Call::Camera(Display),
                    [Value::Object(_), Value::MediaBitmap | Value::Int(0)]
                ) | (Call::Camera(Width | Height), [Value::MediaBitmap])
                    | (
                        Call::Camera(Pixel),
                        [Value::MediaBitmap, Value::Int(_), Value::Int(_)]
                    )
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_bitmap_checks_edges_and_reverses_premultiplication() {
        assert!(MediaBitmap::new(usize::MAX, 2, Arc::new(Vec::new())).is_none());
        assert!(MediaBitmap::new(2, 2, Arc::new(vec![0])).is_none());
        let picture = MediaBitmap::new(2, 1, Arc::new(vec![0x80804000, 0])).unwrap();
        assert_eq!(picture.pixel(0, 0).unwrap() as u32, 0x80ff8000);
        assert_eq!(picture.pixel(1, 0).unwrap(), 0);
        assert!(picture.pixel(2, 0).is_err() && picture.pixel(-1, 0).is_err());
    }
}
