//! Composited finite or looping GIF/WebP frames. Only the worker reads
//! the compressed source. The UI performs a time lookup and shares an Arc.
use super::{BitmapWallpaper, Camera, MAX_FILE, Picture, area, decode, exif};
use crate::system::Thumbnail;
use alloc::{sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};
use no_std_io::io::Cursor;

const MAX_FRAME: usize = 1024 * 1024;
const MAX_PIXELS: usize = 4 * MAX_FRAME;
const MAX_FRAMES: usize = 128;
const MAX_DURATION: u64 = 600_000;
static NEXT: AtomicUsize = AtomicUsize::new(1usize << (usize::BITS - 2));

struct Step {
    until: u64,
    card: Thumbnail,
    histogram: [u32; 64],
}

struct Sequence {
    frames: Vec<Step>,
    duration: u64,
    loops: Option<u64>,
    pixels: usize,
}

/// A small immutable animation with shared frame storage.
#[derive(Clone)]
pub(crate) struct Animation(Arc<Sequence>);

impl Sequence {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            duration: 0,
            loops: None,
            pixels: 0,
        }
    }

    fn add(&mut self, image: BitmapWallpaper, millis: u32, maximum: usize) -> Option<()> {
        if self.frames.len() >= MAX_FRAMES {
            return None;
        }
        let delay = if millis < 11 { 100 } else { millis.max(16) };
        let count = image.pixels.len();
        self.duration += u64::from(delay);
        self.pixels = self.pixels.checked_add(count)?;
        if self.duration > MAX_DURATION || self.pixels > maximum {
            return None;
        }
        let histogram = image.histogram();
        let card = (NEXT.fetch_add(1, Ordering::Relaxed), Arc::new(image));
        self.frames.push(Step {
            until: self.duration,
            card,
            histogram,
        });
        Some(())
    }

    fn finish(self) -> Option<Animation> {
        (self.frames.len() >= 2).then(|| Animation(Arc::new(self)))
    }
}

impl Animation {
    /// Number of retained decoded pixels across every frame.
    pub(crate) fn pixels(&self) -> usize {
        self.0.pixels
    }
    /// Canvas dimensions in pixels after EXIF orientation.
    pub(crate) fn dimensions(&self) -> (usize, usize) {
        self.0.frames[0].card.1.dimensions()
    }
    /// True while the timeline is active, including infinite loops.
    pub(crate) fn playing(&self, elapsed: f64) -> bool {
        self.0
            .loops
            .is_none_or(|loops| millis(elapsed) < loops * self.0.duration)
    }

    fn frame(&self, elapsed: f64) -> &Step {
        if !self.playing(elapsed) {
            return &self.0.frames[self.0.frames.len() - 1];
        }
        let at = millis(elapsed) % self.0.duration;
        let index = self.0.frames.partition_point(|frame| frame.until <= at);
        &self.0.frames[index]
    }

    /// Get the composited frame at a time relative to starting playback.
    pub(crate) fn at(&self, elapsed: f64) -> &Thumbnail {
        &self.frame(elapsed).card
    }
}

fn millis(t: f64) -> u64 {
    if t.is_finite() { (t * 1000.) as u64 } else { 0 }
}

impl Picture {
    pub(super) fn animated(bytes: &[u8]) -> Option<Self> {
        let (motion, camera, kind) = parse(bytes, MAX_FRAME, MAX_PIXELS)?;
        let first = motion.frame(0.);
        Some(Self {
            image: first.card.1.clone(),
            key: first.card.0,
            bytes: bytes.len(),
            kind,
            camera,
            histogram: first.histogram,
            turns: 0,
            stamp: None,
            motion: Some(motion),
        })
    }

    /// Snapshot a new visible frame. The old snapshot stays immutable
    /// for export and rotation on a different CPU.
    pub(crate) fn at(&self, elapsed: f64) -> Option<Arc<Self>> {
        let frame = self.motion.as_ref()?.frame(elapsed);
        if frame.card.0 == self.key {
            return None;
        }
        Some(Arc::new(Self {
            image: frame.card.1.clone(),
            key: frame.card.0,
            histogram: frame.histogram,
            bytes: self.bytes,
            kind: self.kind,
            camera: self.camera.clone(),
            turns: 0,
            stamp: self.stamp,
            motion: self.motion.clone(),
        }))
    }
}

/// Try animated image decoding within the host page's remaining budgets.
/// A caller can fall back to web_photo for static or oversized sequences.
pub(crate) fn web_motion(
    bytes: &[u8],
    max_pixels: usize,
    max_frame_pixels: usize,
) -> Option<Animation> {
    parse(
        bytes,
        max_pixels.min(MAX_FRAME),
        max_frame_pixels.min(MAX_PIXELS),
    )
    .map(|v| v.0)
}

fn parse(bytes: &[u8], limit: usize, maximum: usize) -> Option<(Animation, Camera, &'static str)> {
    if bytes.len() > MAX_FILE || limit == 0 || maximum < 2 {
        return None;
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some((gif(bytes, limit, maximum)?, Camera::default(), "GIF"))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let (motion, camera) = webp(bytes, limit, maximum)?;
        Some((motion, camera, "WebP"))
    } else {
        None
    }
}

fn gif(bytes: &[u8], limit: usize, maximum: usize) -> Option<Animation> {
    use ai_gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit, Repeat};
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::RGBA);
    options.set_memory_limit(MemoryLimit::Bytes(core::num::NonZeroU64::new(
        (limit * 4) as u64,
    )?));
    options.check_frame_consistency(true);
    let mut reader = options.read_info(Cursor::new(bytes)).ok()?;
    let (w, h) = (usize::from(reader.width()), usize::from(reader.height()));
    let n = area(w, h).filter(|&n| n <= limit && n <= maximum / 2)?;
    let mut canvas = vec![0; n];
    let mut seq = Sequence::new();
    while let Some(frame) = reader.read_next_frame().ok()? {
        let (x, y) = (usize::from(frame.left), usize::from(frame.top));
        let (a, b) = (usize::from(frame.width), usize::from(frame.height));
        if seq.pixels + n > maximum
            || x + a > w
            || y + b > h
            || frame.buffer.len() != area(a, b)? * 4
        {
            return None;
        }
        let mut display = canvas.clone();
        for (row, line) in frame.buffer.chunks_exact(a * 4).enumerate() {
            let from = (y + row) * w + x;
            for (out, p) in display[from..from + a].iter_mut().zip(line.chunks_exact(4)) {
                if p[3] != 0 {
                    *out = u32::from_be_bytes([255, p[0], p[1], p[2]]);
                }
            }
        }
        // Each frame starts with the previous disposal result. A region
        // restored to background becomes transparent, not the last frame's
        // first palette entry. The browser and viewer choose the backdrop.
        match frame.dispose {
            DisposalMethod::Previous => {}
            DisposalMethod::Keep | DisposalMethod::Any | DisposalMethod::Background => {
                canvas.copy_from_slice(&display);
                if frame.dispose == DisposalMethod::Background {
                    for row in y..y + b {
                        canvas[row * w + x..row * w + x + a].fill(0);
                    }
                }
            }
        }
        let opaque = display.iter().all(|&c| c >> 24 == 255);
        let image = BitmapWallpaper {
            width: w,
            height: h,
            pixels: display.into(),
            opaque,
        };
        seq.add(image, u32::from(frame.delay) * 10, maximum)?;
    }
    seq.loops = match reader.repeat() {
        Repeat::Finite(n) => Some(u64::from(n) + 1),
        Repeat::Infinite => None,
    };
    seq.finish()
}

fn webp(bytes: &[u8], limit: usize, maximum: usize) -> Option<(Animation, Camera)> {
    use ai_image_webp::{LoopCount, WebPDecoder};
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).ok()?;
    if !decoder.is_animated() {
        return None;
    }
    let (w, h) = decoder.dimensions();
    let (w, h) = (w as usize, h as usize);
    let n = area(w, h).filter(|&n| n <= limit)?;
    let count = decoder.num_frames() as usize;
    if !(2..=MAX_FRAMES).contains(&count)
        || count > maximum / n
        || decoder.loop_duration() > MAX_DURATION
        || !webp_layout(bytes, w, h)
    {
        return None;
    }
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    if decoder.output_buffer_size()? != n * channels {
        return None;
    }
    decoder.set_memory_limit(128 * 1024);
    let camera = decoder
        .exif_metadata()
        .ok()
        .flatten()
        .map(|data| exif::parse(&data))
        .unwrap_or_default();
    decoder.set_memory_limit(limit * 4);
    let mut output = vec![0; n * channels];
    let mut seq = Sequence::new();
    seq.loops = match decoder.loop_count() {
        LoopCount::Forever => None,
        LoopCount::Times(n) => Some(u64::from(n.get())),
    };
    for _ in 0..count {
        let delay = decoder.read_frame(&mut output).ok()?;
        let image = decode::raw(w, h, &output, channels)?.oriented(camera.orientation);
        seq.add(image, delay, maximum)?;
    }
    Some((seq.finish()?, camera))
}

mod layout;
pub(super) use layout::webp_layout;

#[cfg(test)]
pub(crate) fn test_gif(repeat: ai_gif::Repeat) -> Vec<u8> {
    use ai_gif::{DisposalMethod::*, Encoder, Frame};
    let mut bytes = Vec::new();
    {
        let mut output = Encoder::new(
            &mut bytes,
            2,
            1,
            &[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0],
        )
        .unwrap();
        output.set_repeat(repeat).unwrap();
        for (left, id, dispose) in [
            (0, 0, Keep),
            (1, 1, Previous),
            (1, 2, Background),
            (0, 1, Keep),
        ] {
            let frame = Frame {
                width: 1,
                height: 1,
                left,
                delay: 10,
                dispose,
                buffer: alloc::borrow::Cow::Owned(vec![id]),
                ..Default::default()
            };
            output.write_frame(&frame).unwrap();
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    fn webp_pair() -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
            out.extend(tag);
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(data);
            if data.len() & 1 != 0 {
                out.push(0);
            }
        }
        let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
        chunk(&mut out, b"VP8X", &[2, 0, 0, 0, 1, 0, 0, 0, 0, 0]);
        chunk(&mut out, b"ANIM", &[0, 0, 0, 0, 1, 0]);
        for (duration, color) in [(50, [255, 0, 0]), (80, [0, 255, 0])] {
            let mut webp = Vec::new();
            ai_image_webp::WebPEncoder::new(&mut webp)
                .encode(&color.repeat(2), 2, 1, ai_image_webp::ColorType::Rgb8)
                .unwrap();
            let mut payload = vec![0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, duration, 0, 0, 2];
            payload.extend(&webp[12..]);
            chunk(&mut out, b"ANMF", &payload);
        }
        let len = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&len.to_le_bytes());
        out
    }

    #[test]
    fn gif_frames_compose_restore_and_respect_the_whole_sequence_budget() {
        let data = test_gif(ai_gif::Repeat::Infinite);
        assert!(web_motion(&data, 1, 8).is_none());
        assert!(web_motion(&data, 2, 7).is_none());
        let animation = web_motion(&data, 2, 8).unwrap();
        assert_eq!(animation.pixels(), 8);
        assert_eq!(animation.dimensions(), (2, 1));
        assert_eq!(animation.at(0.).1.pixels.as_slice(), [0xffff0000, 0]);
        assert_eq!(animation.at(0.12).1.pixels.as_slice(), [0xffff0000, 0xff00ff00]);
        assert_eq!(animation.at(0.27).1.pixels.as_slice(), [0xffff0000, 0xff0000ff]);
        assert_eq!(animation.at(0.35).1.pixels.as_slice(), [0xff00ff00, 0]);
        assert_eq!(animation.at(0.).0, animation.at(1.25).0);
        assert!(animation.playing(123.));
        let limited = web_motion(&test_gif(ai_gif::Repeat::Finite(1)), 2, 8).unwrap();
        assert!(limited.playing(0.74));
        assert!(!limited.playing(0.84));
        assert_eq!(limited.at(10.).0, limited.at(0.35).0);
    }

    #[test]
    fn webp_timing_final_frame_and_budget_are_derived_from_native_chunks() {
        let mut data = webp_pair();
        assert!(web_motion(&data, 2, 3).is_none());
        let animation = web_motion(&data, 2, 4).unwrap();
        assert_eq!(animation.at(0.049).1.pixels.as_slice(), [0xffff0000; 2]);
        assert_eq!(animation.at(0.050).1.pixels.as_slice(), [0xff00ff00; 2]);
        assert!(animation.playing(0.129));
        assert!(!animation.playing(0.131));
        assert_eq!(animation.at(5.).1.pixels.as_slice(), [0xff00ff00; 2]);
        let second = data.windows(4).rposition(|tag| tag == b"ANMF").unwrap();
        data[second + 8 + 6] = 0;
        assert!(!webp_layout(&data, 2, 1));
        assert!(web_motion(&data, 2, 4).is_none());
    }
}
