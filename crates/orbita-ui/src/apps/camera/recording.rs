//! One-stream MJPEG AVI. Keep each camera or screen JPEG and represent skipped
//! ticks with an empty dc chunk (AVI "drop frame"). No image re-encoding,
//! time spent waiting for an AP or camera input never shortens the clip.
use super::{Exposure, Thumbnail};
use alloc::vec::Vec;
use core::ops::Range;

const MAX_FILE: usize = 8 * 1024 * 1024;
const HEADER: usize = 224;
const MOVI: usize = HEADER - 4;

pub(super) struct Recording {
    archive: MjpegArchive,
    poster: Thumbnail,
}

impl Recording {
    pub(super) fn new(start: f64, interval: f64, seconds: usize, frame: &Exposure) -> Option<Self> {
        Some(Self {
            archive: MjpegArchive::new(
                start,
                interval,
                seconds,
                frame.bitmap.1.dimensions(),
                &frame.jpeg,
            )?,
            poster: frame.bitmap.1.library_card(frame.bitmap.0),
        })
    }
    pub(super) fn tick(&mut self, now: f64, frame: &Exposure) {
        self.archive
            .tick(now, frame.bitmap.1.dimensions(), &frame.jpeg)
    }
    pub(super) fn finish(self) -> (Thumbnail, Vec<u8>) {
        (self.poster, self.archive.finish())
    }
}

impl core::ops::Deref for Recording {
    type Target = MjpegArchive;
    fn deref(&self) -> &MjpegArchive {
        &self.archive
    }
}
impl core::ops::DerefMut for Recording {
    fn deref_mut(&mut self) -> &mut MjpegArchive {
        &mut self.archive
    }
}

/// Single-track, constant-rate Motion JPEG writer. Source frames must be
/// pre-encoded JPEG. All clock arguments use monotonic seconds. A stopped
/// archive still has a complete timeline and can be finalized normally.
pub(crate) struct MjpegArchive {
    data: Vec<u8>,
    fps: usize,
    max_frames: usize,
    frames: usize,
    size: (usize, usize),
    largest: usize,
    last: Range<usize>,
    start: f64,
    pub(super) stopped: bool,
}

fn word(data: &mut [u8], index: usize, value: usize) {
    data[index..index + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

impl MjpegArchive {
    fn sample_ok(bytes: &[u8]) -> bool {
        bytes.len() <= 1024 * 1024 && bytes.starts_with(&[0xff, 0xd8])
    }

    pub(crate) fn new(
        start: f64,
        interval: f64,
        seconds: usize,
        size: (usize, usize),
        jpeg: &[u8],
    ) -> Option<Self> {
        if !start.is_finite()
            || !interval.is_finite()
            || interval <= 0.
            || !(1..=1920).contains(&size.0)
            || !(1..=1920).contains(&size.1)
            || size.0 * size.1 > 1920 * 1080
            || !Self::sample_ok(jpeg)
        {
            return None;
        }
        let fps = (libm::round(1. / interval) as usize).clamp(1, 30);
        let mut data = Vec::new();
        data.try_reserve_exact(HEADER + jpeg.len() + 33).ok()?;
        data.resize(HEADER, 0);
        let mut clip = Self {
            data,
            fps,
            max_frames: seconds.clamp(1, 60) * fps,
            frames: 0,
            largest: 0,
            last: 0..0,
            start,
            size,
            stopped: false,
        };
        clip.append(jpeg).then_some(clip)
    }

    /// Timeline slots, including repeats. Count unique JPEGs separately.
    pub(crate) fn frames(&self) -> usize {
        self.frames
    }
    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn seconds(&self) -> usize {
        self.frames().saturating_sub(1) / self.fps
    }

    pub(crate) fn fill(&self) -> f32 {
        (self.data.len() as f32 / MAX_FILE as f32).max(self.frames as f32 / self.max_frames as f32)
    }

    fn append(&mut self, jpeg: &[u8]) -> bool {
        let offset = self.data.len();
        let padded = jpeg.len() + (jpeg.len() & 1);
        // Reserve the final index before accepting a sample. A full disk
        // buffer can always be closed without another allocation.
        let extra = 8 + padded + 8 + (self.frames + 1) * 16;
        if self.frames >= self.max_frames || offset + extra > MAX_FILE {
            return false;
        }
        if self.data.capacity() < offset + extra {
            let capacity = (offset + extra).next_power_of_two().min(MAX_FILE);
            if self.data.try_reserve_exact(capacity - offset).is_err() {
                return false;
            }
        }
        self.data.extend_from_slice(b"00dc");
        self.data
            .extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
        self.data.extend_from_slice(jpeg);
        if !jpeg.is_empty() {
            self.last = offset + 8..self.data.len();
            self.largest = self.largest.max(jpeg.len());
        }
        if padded > jpeg.len() {
            self.data.push(0);
        }
        self.frames += 1;
        true
    }

    /// Extend the final frame to this instant, without decoding, encoding
    /// or copying it. A late JPEG may still replace the last empty slot.
    pub(crate) fn hold(&mut self, now: f64) {
        if self.stopped() {
            return;
        }
        if !now.is_finite() {
            self.stopped = true;
            return;
        }
        if now < self.start {
            return;
        }
        let tick = self.slot(now);
        while self.frames <= tick {
            if !self.append(&[]) {
                self.stopped = true;
                break;
            }
        }
    }

    fn slot(&self, now: f64) -> usize {
        // Arithmetic around an exact tick can lose a few ulps, e.g.
        // 3.3 - 3.0. Accept less than a nanosecond of round-off.
        ((now - self.start) * self.fps as f64 + 1e-8) as usize
    }

    pub(crate) fn tick(&mut self, now: f64, size: (usize, usize), jpeg: &[u8]) {
        if self.stopped() || now < self.start {
            return;
        }
        if self.size != size || !now.is_finite() || !Self::sample_ok(jpeg) {
            self.stopped = true;
            return;
        }
        let tick = self.slot(now);
        if tick < self.frames - 1 {
            return;
        }
        if self.data[self.last.clone()] == *jpeg {
            return self.hold(now);
        }
        // Replace only the current empty slot. Earlier real frames and
        // previously elapsed holds never change, even after long AP work.
        if tick == self.frames - 1 {
            if self.data.len() < self.last.end + 8 {
                return;
            }
            self.data.truncate(self.data.len() - 8);
            self.frames -= 1;
            if !self.append(jpeg) {
                self.append(&[]);
                self.stopped = true;
            }
            return;
        }
        while self.frames < tick {
            if !self.append(&[]) {
                self.stopped = true;
                return;
            }
        }
        if !self.append(jpeg) {
            self.stopped = true
        }
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let d = &mut self.data;
        let (w, h) = self.size;
        // RIFF AVI + main header + stream header + BITMAPINFOHEADER.
        for (offset, tag) in [
            (0, b"RIFF"),
            (8, b"AVI "),
            (12, b"LIST"),
            (20, b"hdrl"),
            (24, b"avih"),
            (88, b"LIST"),
            (96, b"strl"),
            (100, b"strh"),
            (108, b"vids"),
            (112, b"MJPG"),
            (164, b"strf"),
            (188, b"MJPG"),
            (212, b"LIST"),
            (MOVI, b"movi"),
        ] {
            d[offset..offset + 4].copy_from_slice(tag);
        }
        for (offset, value) in [
            (16, 192),
            (28, 56),
            (32, 1_000_000 / self.fps),
            (36, self.largest * self.fps),
            (44, 0x10),
            (48, self.frames),
            (56, 1),
            (60, self.largest),
            (64, w),
            (68, h),
            (92, 116),
            (104, 56),
            (128, 1),
            (132, self.fps),
            (140, self.frames),
            (144, self.largest),
            (148, u32::MAX as usize),
            (160, w | (h << 16)),
            (168, 40),
            (172, 40),
            (176, w),
            (180, h),
            (184, 1 | (24 << 16)),
            (192, w * h * 3),
            (216, d.len() - MOVI),
        ] {
            word(d, offset, value);
        }
        d.extend_from_slice(b"idx1");
        d.extend_from_slice(&((self.frames * 16) as u32).to_le_bytes());
        let mut sample = HEADER;
        for _ in 0..self.frames {
            let mut len = [0; 4];
            len.copy_from_slice(&d[sample + 4..sample + 8]);
            let n = u32::from_le_bytes(len) as usize;
            d.extend_from_slice(b"00dc");
            d.extend_from_slice(&(if n == 0 { 0u32 } else { 0x10u32 }).to_le_bytes());
            d.extend_from_slice(&((sample - MOVI) as u32).to_le_bytes());
            d.extend_from_slice(&len);
            sample += 8 + n + (n & 1);
        }
        let size = d.len() - 8;
        word(d, 4, size);
        self.data
    }
}
