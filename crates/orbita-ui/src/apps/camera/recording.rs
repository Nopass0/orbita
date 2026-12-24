//! One-stream MJPEG AVI. Keep the camera's exact JPEG and represent skipped
//! ticks with an empty dc chunk (AVI "drop frame"). No image re-encoding,
//! time spent waiting for an AP or camera input never shortens the clip.
use super::{Exposure, Thumbnail};
use alloc::vec::Vec;
use core::ops::Range;

const MAX_FILE: usize = 8 * 1024 * 1024;
const HEADER: usize = 224;
const MOVI: usize = HEADER - 4;

pub(super) struct Recording {
    data: Vec<u8>,
    fps: usize,
    max_frames: usize,
    frames: usize,
    size: (usize, usize),
    largest: usize,
    last: Range<usize>,
    start: f64,
    pub(super) poster: Thumbnail,
    pub(super) stopped: bool,
}

fn word(data: &mut [u8], index: usize, value: usize) {
    data[index..index + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

impl Recording {
    pub(super) fn new(start: f64, interval: f64, seconds: usize, frame: &Exposure) -> Option<Self> {
        let fps = (libm::round(1. / interval) as usize).clamp(1, 30);
        let mut data = Vec::new();
        data.try_reserve(HEADER + frame.jpeg.len()).ok()?;
        data.resize(HEADER, 0);
        let mut clip = Self {
            data,
            fps,
            max_frames: seconds.clamp(1, 60) * fps,
            frames: 0,
            largest: 0,
            last: 0..0,
            start,
            size: frame.bitmap.1.dimensions(),
            poster: frame.bitmap.1.library_card(frame.bitmap.0),
            stopped: false,
        };
        clip.append(&frame.jpeg).then_some(clip)
    }

    pub(super) fn seconds(&self) -> usize {
        self.frames.saturating_sub(1) / self.fps
    }

    pub(super) fn fill(&self) -> f32 {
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

    pub(super) fn tick(&mut self, now: f64, frame: &Exposure) {
        if self.stopped {
            return;
        }
        if frame.bitmap.1.dimensions() != self.size || !now.is_finite() {
            self.stopped = true;
            return;
        }
        let tick = ((now - self.start) * self.fps as f64) as usize;
        // An AP may finish just after a tick has re-used the old image.
        // Replace only that final empty chunk, never a real JPEG or a tick
        // that has already passed. No access unit gets counted twice.
        if tick == self.frames - 1
            && self.data.len() >= self.last.end + 8
            && self.data[self.last.clone()] != frame.jpeg[..]
        {
            self.data.truncate(self.data.len() - 8);
            self.frames -= 1;
            if !self.append(&frame.jpeg) {
                self.append(&[]);
                self.stopped = true;
            }
            return;
        }
        while self.frames <= tick {
            let hold = self.frames < tick || self.data[self.last.clone()] == frame.jpeg[..];
            if !self.append(if hold { &[] } else { &frame.jpeg }) {
                self.stopped = true;
                return;
            }
        }
    }

    pub(super) fn finish(mut self) -> (Thumbnail, Vec<u8>) {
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
        (self.poster, self.data)
    }
}
