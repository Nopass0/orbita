//! Convert an Annex B access unit to length-prefixed slices. Bound SPS,
//! PPS, NAL and frame counts before invoking the normal AVC validator.
use super::super::{
    avc::Config,
    avi::{MAX_FRAME, MAX_FRAMES},
};
use super::{
    Error, Movie, Result,
    pes::{CLOCK, Sample, distance},
};
use alloc::{borrow::Cow, sync::Arc, vec, vec::Vec};
use core::ops::Range;
use rust_h264::nal;

fn delimiter(data: &[u8]) -> Option<usize> {
    data.windows(3).position(|b| b == [0, 0, 1])
}

fn parameter(known: &mut Vec<u8>, raw: &[u8]) -> Result<()> {
    if raw.len() > 8 * 1024 - 16 {
        return Err(Error::Limit);
    }
    if known.is_empty() {
        known.extend_from_slice(raw);
    } else if known != raw {
        return Err(Error::Codec);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Video {
    first: Option<i64>,
    previous: i64,
    last_delta: i64,
    frames: Vec<Range<usize>>,
    pts: Vec<(i64, usize)>,
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Video {
    pub fn sample(&mut self, sample: Sample<'_>, out: &mut Vec<u8>) -> Result<()> {
        if self.frames.len() >= MAX_FRAMES || sample.body.len() > MAX_FRAME {
            return Err(Error::Limit);
        }
        if self.first.is_some() {
            self.last_delta = distance(sample.dts, self.previous);
            if !(1..=CLOCK).contains(&self.last_delta) {
                return Err(Error::Format);
            }
        }
        let origin = *self.first.get_or_insert(sample.dts);
        self.previous = sample.dts;
        let presentation = distance(sample.pts, origin);
        if presentation.abs() > 610 * CLOCK {
            return Err(Error::Limit);
        }
        let at = out.len();
        let mut bytes = sample.body;
        let first = delimiter(bytes).ok_or(Error::Format)?;
        if bytes[..first].iter().any(|&b| b != 0) {
            return Err(Error::Format);
        }
        bytes = &bytes[first + 3..];
        let mut picture = false;
        let mut count = 0;
        loop {
            count += 1;
            if count > 32 {
                return Err(Error::Limit);
            }
            let end = delimiter(bytes).unwrap_or(bytes.len());
            let mut raw = &bytes[..end];
            while raw.last() == Some(&0) {
                raw = &raw[..raw.len() - 1];
            }
            let header = *raw.first().ok_or(Error::Format)?;
            if header & 0x80 != 0 {
                return Err(Error::Format);
            }
            match header & 31 {
                7 if !picture => parameter(&mut self.sps, raw)?,
                8 if !picture => parameter(&mut self.pps, raw)?,
                9 if !picture && count == 1 => {}
                kind @ (1 | 5 | 6 | 10 | 11 | 12) => {
                    if matches!(kind, 1 | 5) {
                        if self.sps.is_empty() || self.pps.is_empty() {
                            return Err(Error::Format);
                        }
                        picture = true;
                    }
                    if out.len() - at + 4 + raw.len() > MAX_FRAME {
                        return Err(Error::Limit);
                    }
                    out.try_reserve(4 + raw.len()).map_err(|_| Error::Limit)?;
                    out.extend_from_slice(&(raw.len() as u32).to_be_bytes());
                    out.extend_from_slice(raw);
                }
                _ => return Err(Error::Codec),
            }
            if end == bytes.len() {
                break;
            }
            bytes = &bytes[end + 3..];
        }
        if !picture {
            return Err(Error::Format);
        }
        self.pts.push((presentation, self.frames.len()));
        self.frames.push(at..out.len());
        Ok(())
    }

    fn setup(&self) -> Result<(Vec<u8>, usize, usize)> {
        let prefix = self.sps.get(1..4).ok_or(Error::Format)?;
        let mut setup = vec![1, prefix[0], prefix[1], prefix[2], 0xff, 0xe1];
        setup.extend_from_slice(&(self.sps.len() as u16).to_be_bytes());
        setup.extend_from_slice(&self.sps);
        setup.push(1);
        setup.extend_from_slice(&(self.pps.len() as u16).to_be_bytes());
        setup.extend_from_slice(&self.pps);
        let cfg = nal::parse_avcc_config(&setup).map_err(|_| Error::Format)?;
        let info = nal::parse_sps_info(cfg.sps_nals.first().ok_or(Error::Format)?)
            .map_err(|_| Error::Format)?;
        Ok((setup, info.width as usize, info.height as usize))
    }

    pub fn finish(mut self, bytes: Vec<u8>) -> Result<(Movie, i64)> {
        let (setup, width, height) = self.setup()?;
        self.pts.sort_unstable();
        let (first, _) = *self.pts.first().ok_or(Error::Format)?;
        if self.last_delta == 0 {
            // A single TS access unit carries no end time. Do not invent a rate.
            return Err(Error::Format);
        }
        let mut timeline = Vec::with_capacity(self.pts.len() + 1);
        let mut order = Vec::with_capacity(self.pts.len());
        let mut previous = None;
        for (pts, index) in self.pts {
            if previous.is_some_and(|time| pts <= time || pts - time > CLOCK) {
                return Err(Error::Format);
            }
            previous = Some(pts);
            timeline.push((pts - first) as f64 / CLOCK as f64);
            order.push(index);
        }
        let ticks = previous.ok_or(Error::Format)? - first + self.last_delta;
        let duration = ticks as f64 / CLOCK as f64;
        let fps = self.frames.len() as f64 / duration;
        if ticks > 600 * CLOCK || !(1.0..=60.001).contains(&fps) {
            return Err(Error::Limit);
        }
        timeline.push(duration);
        let avc = Config::new(&setup, &bytes, &self.frames, order, width, height)?;
        let movie = Movie {
            width,
            height,
            fps,
            frames: self.frames.into(),
            data: Arc::new(Cow::Owned(bytes)),
            timeline: Some(timeline.into()),
            avc: Some(Arc::new(avc)),
            audio: None,
            playable_until: None,
            audio_only: None,
            webm: None,
        };
        Ok((movie, first + self.first.ok_or(Error::Format)?))
    }
}
