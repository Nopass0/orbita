//! Bounded, immutable image snapshots. Rotation and export work from the
//! exact displayed pixels, even if the underlying file was replaced.
mod decode;
mod exif;
mod legacy;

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
}

impl BitmapWallpaper {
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
            pixels,
            opaque: self.opaque,
        }
    }

    fn small(&self) -> Self {
        let mut pixels = vec![0; 96 * 60];
        self.fill_cover(&mut pixels, 96, 60);
        Self {
            width: 96,
            height: 60,
            pixels,
            opaque: self.opaque,
        }
    }
}

impl Picture {
    fn load(bytes: &[u8], tga: bool) -> Option<Self> {
        let (image, camera, kind) = decode::source(bytes, tga)?;
        let image = image.oriented(camera.orientation);
        let mut histogram = [0; 64];
        for &pixel in &image.pixels {
            let [a, r, g, b] = pixel.to_be_bytes();
            if a != 0 {
                // Approximate Rec.709 luma. Samples are premultiplied.
                let y = 54 * r as usize + 183 * g as usize + 19 * b as usize;
                histogram[y >> 10] += 1;
            }
        }
        Some(Self {
            image: Arc::new(image),
            kind,
            camera,
            bytes: bytes.len(),
            key: crc32(bytes) as usize,
            turns: 0,
            stamp: None,
            histogram,
        })
    }

    pub(crate) fn identity(&self) -> usize {
        self.key ^ (self.turns as usize).wrapping_mul(0x9e37_79b1)
    }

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

/// The result of an offloaded photo operation.
pub enum Output {
    /// Full-size immutable picture and metadata.
    Picture(Arc<Picture>),
    /// Gallery or filmstrip thumbnail.
    Card(crate::system::Thumbnail),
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
    /// Copy at most one bounded snapshot on the filesystem's owning CPU.
    pub fn snapshot(self, sys: &mut (impl crate::system::SystemPort + ?Sized)) -> Option<Work> {
        let (file, stamp) = match &self {
            Self::Open { path, .. } => (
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
            Task::Included { bytes, small } => (bytes, small, false),
            Task::Rotate(source, clockwise) => {
                return Some(Output::Picture(Arc::new(source.rotated(clockwise))));
            }
            Task::Export(source) => return Some(Output::Png(source.encode()?)),
        };
        if small {
            decode_card(bytes, tga).map(Output::Card)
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
            kind: self.kind,
            bytes: self.bytes,
            histogram: self.histogram,
            camera: self.camera.clone(),
            turns: (self.turns + if clockwise { 1 } else { 3 }) % 4,
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let (w, h) = self.image.dimensions();
        let opaque = self.image.opaque;
        let mut buf = Vec::new();
        buf.try_reserve_exact(w * h * if opaque { 3 } else { 4 })
            .ok()?;
        for pixel in &self.image.pixels {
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
