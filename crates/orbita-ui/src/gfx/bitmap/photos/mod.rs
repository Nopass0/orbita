//! Bounded, immutable image snapshots. Rotation and export work from the
//! exact displayed pixels, even if the underlying file was replaced.
#[cfg(all(test,feature="system"))]
pub(crate) use animation::test_gif;
mod animation;
mod art;
pub(crate) use art::cover;
pub(crate) use animation::{Animation,web_motion};
mod decode;
mod exif;
mod legacy;
mod sensor;
pub use sensor::Framing;

use super::{BitmapWallpaper, crc32};
use alloc::{sync::Arc, vec, vec::Vec};
use exif::Camera;

/// Maximum single encoded photo accepted by the desktop, in bytes.
pub const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_PIXELS: usize = 4096 * 2160;
type Source = (BitmapWallpaper, Camera, &'static str);

fn area(w: usize, h: usize) -> Option<usize> {
    (1..=8192).contains(&w).then_some(())?;
    (1..=8192).contains(&h).then_some(())?;
    w.checked_mul(h).filter(|n| *n <= MAX_PIXELS)
}

/// The picture, camera fields and histogram of a single file snapshot.
pub struct Picture {
    pub(crate) image: Arc<BitmapWallpaper>,
    pub(crate) key: usize,
    pub(crate) bytes: usize,
    pub(crate) kind: &'static str,
    pub(crate) camera: Camera,
    pub(crate) histogram: [u32; 64],
    pub(crate) turns: u8,
    // A reusable decoded snapshot must have come from the same inode and generation.
    pub(crate) stamp: Option<(u64, u64)>,
    pub(crate) motion: Option<Animation>,
}

impl BitmapWallpaper {
    /// BitmapFactory reads the same immutable ARGB pixels as ImageView.
    pub(crate) fn android_media_bitmap(&self) -> Option<orbita_apk::MediaBitmap> {
        orbita_apk::MediaBitmap::new(self.width, self.height, Arc::clone(&self.pixels))
    }

    fn histogram(&self)->[u32;64] {
        let mut histogram = [0; 64];
        for &pixel in self.pixels.iter() {
            let [a, r, g, b] = pixel.to_be_bytes();
            if a != 0 {
                // Approximate Rec.709 luma. Samples are premultiplied.
                let y = 54 * r as usize + 183 * g as usize + 19 * b as usize;
                histogram[y >> 10] += 1;
            }
        }
        histogram
    }

    fn oriented(self, transform: u16) -> Self {
        if !(2..=8).contains(&transform) {
            return self;
        }
        self.transformed(transform)
    }

    fn transformed(&self, transform: u16) -> Self {
        let (w, h) = self.dimensions();
        let (width, height) = if transform >= 5 { (h, w) } else { (w, h) };
        let mut pixels = vec![0; w * h];
        // Keep writes in a compact band for portrait photos.
        for block in (0..h).step_by(32) {
            for y in block..(block + 32).min(h) {
                for (x, &pixel) in self.pixels[w * y..w * (y + 1)].iter().enumerate() {
                    let (u, v) = match transform {
                        2 => (w - 1 - x, y),
                        3 => (w - 1 - x, h - 1 - y),
                        4 => (x, h - 1 - y),
                        5 => (y, x),
                        6 => (h - 1 - y, x),
                        7 => (h - 1 - y, w - 1 - x),
                        _ => (y, w - 1 - x),
                    };
                    pixels[v * width + u] = pixel;
                }
            }
        }
        Self {
            width,
            height,
            pixels: pixels.into(),
            opaque: self.opaque,
        }
    }

    /// Accept a frame produced by the native 8-bit video converter.
    pub(crate) fn video(width: usize, height: usize, pixels: Vec<u32>) -> Option<Self> {
        if area(width, height)? != pixels.len() { return None; }
        Some(Self { width, height, pixels: pixels.into(), opaque: true })
    }

    /// Aspect-preserving gallery card. A slot never stores more than
    /// 32 Ki pixels even for a square source, or more than 240 on one
    /// side. A phone can crop the same card differently from a desktop.
    pub(crate) fn library_card(&self, identity:usize) -> crate::system::Thumbnail {
        let (w,h) = self.dimensions();
        let scale = (240.0 / w.max(h) as f32)
            .min(libm::sqrtf(32768.0 / (w*h) as f32)).min(1.);
        let width = ((w as f32*scale) as usize).max(1);
        let height = ((h as f32*scale) as usize).max(1);
        let mut pixels = vec![0; width*height];
        self.fill_cover(&mut pixels, width,height);
        let card = Self {width,height,pixels:pixels.into(),opaque:self.opaque};
        // Do not alias the 96 × 60 Explorer card or full image in an atlas.
        (identity ^ 0x6477_3027, Arc::new(card))
    }

    pub(crate) fn small(&self) -> Self {
        let mut pixels = vec![0; 96 * 60];
        self.fill_cover(&mut pixels, 96, 60);
        Self {
            width: 96,
            height: 60,
            pixels: pixels.into(),
            opaque: self.opaque,
        }
    }
}

impl Picture {
    fn load(bytes: &[u8], tga: bool) -> Option<Self> {
        let (image, camera, kind) = decode::source(bytes, tga)?;
        let image = image.oriented(camera.orientation);
        let histogram = image.histogram();
        Some(Self {
            image: Arc::new(image),
            kind,
            camera,
            bytes: bytes.len(),
            key: crc32(bytes) as usize,
            turns: 0,
            stamp: None,
            motion: None,
            histogram,
        })
    }

    pub(crate) fn identity(&self) -> usize {
        self.key ^ (self.turns as usize).wrapping_mul(0x9e37_79b1)
    }

    pub(crate) fn library_card(&self) -> crate::system::Thumbnail {
        self.image.library_card(self.identity())
    }

    #[cfg(test)]
    pub(crate) fn card(&self) -> crate::system::Thumbnail {
        (self.identity(), Arc::new(self.image.small()))
    }
}

/// Each operation captures its arguments. The worker never borrows a window.
#[derive(Clone)]
pub enum Task {
    /// Take a fresh snapshot of one file. A thumbnail uses the same codecs.
    Open {
        /// Absolute Orbita path.
        path: alloc::string::String,
        /// Return only a small thumbnail.
        small: bool,
    },
    /// Decode a small animated GIF or WebP for a foreground viewer,
    /// falling back to its initial still frame outside the motion budget.
    Motion(alloc::string::String),
    /// Inspect a movie in the library. The worker decodes its first
    /// frame, then releases both the source bytes and decoder state.
    Poster(alloc::string::String),
    /// Decode the exact bytes of an approved Android image selection.
    /// No filename is resolved by the worker. Preserve original dimensions.
    AndroidImage(Arc<Vec<u8>>),
    /// Inspect only in-image PE icon data. Never run the program.
    PortableIcon(orbita_compat::Task),
    /// Decode one bounded virtual sensor JPEG on the photo worker.
    Exposure {
        /// Shared with the foreground view for lossless capture.
        data: Arc<Vec<u8>>,
        /// Integer crop. Valid values are one and two.
        zoom: u8,
        /// Unmirrored target within the 1x view, from 0 to 65535 per axis.
        /// None preserves the exact integer centre of the source.
        anchor: Option<[u16; 2]>,
        /// Final aspect ratio of the displayed and saved frame.
        framing: Framing,
        /// Horizontal reflection in display coordinates.
        mirror: bool,
    },
    /// Export exactly the transformed pixels visible at shutter time.
    Snapshot(Arc<BitmapWallpaper>),
    /// An immutable image shipped with the operating system.
    Included {
        /// Original or preview bytes embedded at build time.
        bytes: &'static [u8],
        /// Return only a small thumbnail.
        small: bool,
    },
    /// Rotate an already oriented image through 90 degrees.
    Rotate(Arc<Picture>, bool),
    /// Encode the current visible orientation without changing the original.
    Export(Arc<Picture>),
}

/// Small summary of an audio recording. No decoder, mixer cursor or
/// encoded bytes are retained by a gallery window.
#[derive(Clone, Copy)]
pub struct Signal {
    /// Original sampling frequency.
    pub rate: u32,
    /// Number of channels in the file.
    pub channels: u8,
    /// Rectified level in the first 32 two-millisecond intervals. Absent
    /// if the selected card has artwork or preview samples are unavailable.
    pub levels: Option<[u8; 32]>,
}

/// The result of an offloaded photo operation.
pub enum Output {
    /// Full-size immutable picture and metadata.
    Picture(Arc<Picture>),
    /// Gallery or filmstrip thumbnail.
    Card(crate::system::Thumbnail),
    /// A small image and the movie's presentation duration in seconds.
    Poster(crate::system::Thumbnail, f64),
    /// Audio library card with an optional embedded image and two labels.
    Recording {
        /// Duration of this recording, in seconds.
        duration: f64,
        /// Embedded image, never a network or filesystem reference.
        cover: Option<crate::system::Thumbnail>,
        /// Sampling format and a bounded excerpt without output.
        signal: Signal,
        /// Title and artist, without control characters.
        labels: Option<(alloc::string::String, alloc::string::String)>,
    },
    /// A viewfinder picture without the library histogram or metadata.
    Exposure(crate::system::Thumbnail),
    /// Encoded PNG snapshot.
    Png(Vec<u8>),
}

/// Input that contains no references to the shell or the filesystem.
pub struct Work {
    task: Task,
    file: Option<Vec<u8>>,
    stamp: Option<(u64, u64)>,
}

impl Task {
    pub(crate) fn file_path(&self) -> Option<&str> {
        match self {
            Self::Open { path, .. } | Self::Poster(path) | Self::Motion(path) => Some(path),
            _ => None,
        }
    }

    pub(crate) fn with_file(self, file: Vec<u8>, stamp: Option<(u64, u64)>) -> Option<Work> {
        if self.file_path().is_none() || file.len() > MAX_FILE {
            return None;
        }
        Some(Work { task: self, file: Some(file), stamp })
    }

    /// Copy at most one bounded snapshot on the filesystem's owning CPU.
    pub fn snapshot(self, sys: &mut (impl crate::system::SystemPort + ?Sized)) -> Option<Work> {
        let (file, stamp) = match &self {
            Self::Open { path, .. } | Self::Poster(path) | Self::Motion(path) => (
                Some(sys.read_limited(path, MAX_FILE)?),
                sys.file_stamp(path),
            ),
            _ => (None, None),
        };
        Some(Work {
            task: self,
            file,
            stamp,
        })
    }
}

/// Decode an immutable web resource with a page-specific pixel budget.
/// Each codec checks dimensions before allocating the output buffer.
pub(crate) fn web_photo(bytes: &[u8], max_pixels: usize) -> Option<crate::system::Thumbnail> {
    let (image, camera, _) = decode::web(bytes, max_pixels)?;
    Some((crc32(bytes) as usize, Arc::new(image.oriented(camera.orientation))))
}

pub(crate) fn decode_card(bytes: &[u8], tga: bool) -> Option<crate::system::Thumbnail> {
    if bytes.len() > MAX_FILE {
        return None;
    }
    let (image, camera, _) = decode::source(bytes, tga)?;
    let card = image.oriented(camera.orientation).small();
    Some((crc32(bytes) as usize, Arc::new(card)))
}

impl Work {
    /// Run independently on a worker core. Invalid images produce no output.
    pub fn run(self) -> Option<Output> {
        let (bytes, small, tga) = match self.task {
            Task::Open { path, small } => (
                self.file.as_deref()?,
                small,
                path.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tga")),
            ),
            Task::Motion(_) => {
                let bytes=self.file.as_deref()?;
                let mut picture = Picture::animated(bytes).or_else(||Picture::load(bytes,false))?;
                picture.stamp=self.stamp;
                return Some(Output::Picture(Arc::new(picture)));
            }
            Task::Poster(path) => {
                if path.rsplit_once('.').is_some_and(|(_, ext)| crate::apps::video::audio_extension(ext)) {
                    return crate::apps::video::audio_card(self.file?);
                }
                let (thumb, duration) = crate::apps::video::poster(self.file?)?;
                return Some(Output::Poster(thumb, duration));
            }
            Task::PortableIcon(program) => {
                let png = program.shortcut_png()?;
                return crate::apps::icon_pack::decode(png).map(Output::Card);
            }
            Task::AndroidImage(bytes) => {
                let (image, _, _) = decode::web(&bytes, orbita_apk::MediaBitmap::MAX_PIXELS)?;
                return Some(Output::Card((crc32(&bytes) as usize, Arc::new(image))));
            }
            Task::Exposure { data, zoom, mirror, framing, anchor } => return sensor::exposure(&data, zoom, mirror, framing, anchor),
            Task::Snapshot(image) => return Some(Output::Png(image.encode_png()?)),
            Task::Included { bytes, small } => (bytes, small, false),
            Task::Rotate(source, clockwise) => {
                return Some(Output::Picture(Arc::new(source.rotated(clockwise))));
            }
            Task::Export(source) => return Some(Output::Png(source.encode()?)),
        };
        if small {
            if bytes.len() > MAX_FILE { return None; }
            let (image, camera, _) = decode::source(bytes, tga)?;
            let card = image.oriented(camera.orientation).library_card(crc32(bytes) as usize);
            Some(Output::Card(card))
        } else {
            let mut picture = Picture::load(bytes, tga)?;
            picture.stamp = self.stamp;
            Some(Output::Picture(Arc::new(picture)))
        }
    }
}

impl Picture {
    fn rotated(&self, clockwise: bool) -> Self {
        Self {
            image: Arc::new(self.image.transformed(if clockwise { 6 } else { 8 })),
            key: self.key,
            stamp: self.stamp,
            motion: None,
            kind: self.kind,
            bytes: self.bytes,
            histogram: self.histogram,
            camera: self.camera.clone(),
            turns: (self.turns + if clockwise { 1 } else { 3 }) % 4,
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        self.image.encode_png()
    }
}

impl BitmapWallpaper {
    pub(crate) fn encode_png(&self) -> Option<Vec<u8>> {
        let (w, h) = self.dimensions();
        let opaque = self.opaque;
        let mut buf = Vec::new();
        buf.try_reserve_exact(w * h * if opaque { 3 } else { 4 })
            .ok()?;
        for pixel in self.pixels.iter() {
            let [a, r, g, b] = pixel.to_be_bytes();
            if opaque {
                buf.extend([r, g, b]);
            } else {
                let unpremul = |v: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((u16::from(v) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                    }
                };
                buf.extend([unpremul(r), unpremul(g), unpremul(b), a]);
            }
        }
        let mut out = Limited(Vec::new());
        let mut encoder = ai_png::Encoder::new(&mut out, w as u32, h as u32);
        encoder.set_color(if opaque {
            ai_png::ColorType::Rgb
        } else {
            ai_png::ColorType::Rgba
        });
        encoder.set_depth(ai_png::BitDepth::Eight);
        encoder.set_compression(ai_png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&buf).ok()?;
        writer.finish().ok()?;
        Some(out.0)
    }
}

struct Limited(Vec<u8>);
impl no_std_io::io::Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> no_std_io::io::Result<usize> {
        if bytes.len() > MAX_FILE - self.0.len() {
            return Err(no_std_io::io::Error::new(
                no_std_io::io::ErrorKind::Other,
                "image exceeds file limit",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> no_std_io::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
