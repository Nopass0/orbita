//! AAC-LC ADTS to raw access units for the same offloaded decoder used
//! by MP4. No PCM work is done as part of loading a page.
use super::super::{aac, pcm::Sound};
use super::{
    Error, Result,
    pes::{CLOCK, Sample, distance},
};
use alloc::{sync::Arc, vec::Vec};
use core::ops::Range;
use ruaac::AudioSpecificConfig;

#[derive(Default)]
pub(super) struct Audio {
    config: Option<([u8; 2], AudioSpecificConfig)>,
    units: Vec<Range<usize>>,
    first: Option<i64>,
}

impl Audio {
    pub fn sample(&mut self, sample: Sample<'_>, out: &mut Vec<u8>) -> Result<()> {
        if sample.pts != sample.dts {
            return Err(Error::Format);
        }
        let first = *self.first.get_or_insert(sample.pts);
        let mut bytes = sample.body;
        let mut initial = true;
        while !bytes.is_empty() {
            // syncword, layer 00, protection_absent, AAC-LC, one raw block.
            let h = bytes.get(..7).ok_or(Error::Format)?;
            if h[0] != 0xff || h[1] & 0xf7 != 0xf1 || h[2] >> 6 != 1 || h[6] & 3 != 0 {
                return Err(Error::Codec);
            }
            let rate = (h[2] >> 2) & 15;
            let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
            if rate > 11 || !(1..=2).contains(&channels) {
                return Err(Error::Codec);
            }
            let asc = [0x10 | (rate >> 1), ((rate & 1) << 7) | (channels << 3)];
            if let Some((old, _)) = &self.config {
                if *old != asc {
                    return Err(Error::Codec);
                }
            } else {
                let config = AudioSpecificConfig::parse(&asc).map_err(|_| Error::Codec)?;
                self.config = Some((asc, config));
            }
            let rate = i64::from(self.config.as_ref().ok_or(Error::Codec)?.1.sample_rate());
            if initial {
                let delta = distance(sample.pts, first);
                let elapsed = self.units.len() as i64 * 1024 * CLOCK;
                if (delta * rate - elapsed).abs() > rate * 2 {
                    return Err(Error::Format);
                }
                initial = false;
            }
            let n =
                (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
            if n <= 7 || n > bytes.len() {
                return Err(Error::Format);
            }
            if self.units.len() >= 32768 || self.units.len() as i64 * 1024 > rate * 630 {
                return Err(Error::Limit);
            }
            let at = out.len();
            out.extend_from_slice(&bytes[7..n]);
            self.units.push(at..out.len());
            bytes = &bytes[n..];
        }
        Ok(())
    }

    pub fn finish(self, video_first: i64) -> Result<Sound> {
        let (_, config) = self.config.ok_or(Error::Format)?;
        let rate = i64::from(config.sample_rate());
        let delta = distance(self.first.ok_or(Error::Format)?, video_first);
        if delta.abs() > 30 * CLOCK {
            return Err(Error::Limit);
        }
        let delay = (delta * rate + delta.signum() * CLOCK / 2) / CLOCK;
        let count = self.units.len() * 1024;
        let track = aac::Track::new(
            config,
            self.units,
            (-delay).max(0) as usize,
            delay.max(0) as usize,
            count,
        )
        .ok_or(Error::Format)?;
        Ok(Sound::Aac(Arc::new(track)))
    }
}
