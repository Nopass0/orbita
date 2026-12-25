//! Bounded AAC-LC playback. Synchronize packet selection with the same
//! monotonic clock as video, keeping a short lead over the output device.
use super::{Error, Packets, Result, Sample};
use crate::player::Speed;
use symphonia_codec_aac::AacDecoder;
use symphonia_core::{
    audio::{AudioBufferRef, Signal},
    codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder},
    formats::Packet,
};

const SAMPLES: u64 = 1024;
// MEDIA_AUDIO takes at most 8192 bytes. Group the tail of the current
// packet and the next packet(s) into one request whenever possible.
const MAX_PCM: usize = 4096;
const RATES: [u32; 12] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000];

/// A packet may be retried by the audio driver. Keep the committed filter
/// state separate from the tentative state until the entire block is queued.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Output {
    previous: Option<i16>,
    until_next: u8,
    sum: i32,
    gain: i32,
    target: i32,
    ramp: u32,
}

impl Output {
    fn level(&mut self, sample: i32) -> i16 {
        if self.ramp > 0 {
            self.gain += (self.target - self.gain) / self.ramp as i32;
            self.ramp -= 1;
        }
        ((i64::from(sample) * i64::from(self.gain)) / 256_000) as i16
    }

    /// Linear interpolation at a rational playback speed, preserving the
    /// device sample rate. Keep the interpolation phase across AAC packets.
    /// Changing speed changes pitch as well as time.
    fn append(mut self, input: &[i16], speed: Speed, volume: u16, rate: u32,
              output: &mut Vec<i16>) -> Self {
        let step = speed.quarters();
        let gain = i32::from(volume.min(1000)) << 8;
        if self.target != gain {
            self.target = gain;
            self.ramp = rate / 125; // 8 ms, independent of source rate.
        }
        let mut when = if self.previous.is_none() { step } else { self.until_next };
        for &sample in input {
            if step > 4 {
                // Integrate each shorter input interval. At 2× this is the
                // average of two samples, not a dropped alternate sample.
                self.sum += i32::from(sample) * i32::from(when.min(4));
                if when <= 4 {
                    output.push(self.level(self.sum / i32::from(step)));
                    self.sum = i32::from(sample) * i32::from(4 - when);
                    when += step;
                }
            } else {
                let old = i32::from(self.previous.unwrap_or(sample));
                let delta = i32::from(sample) - old;
                while when <= 4 {
                    output.push(self.level(old + delta * i32::from(when) / 4));
                    when += step;
                }
            }
            when -= 4;
            self.previous = Some(sample);
        }
        self.until_next = when;
        self
    }
}

pub(super) struct Audio {
    frames: Vec<Sample>,
    decoder: Box<AacDecoder>,
    rate: u32,
    trim: u64,
    // Absolute output sample including the encoder's priming interval.
    cursor: Option<u64>,
    pending: Vec<i16>,
    compressed: Vec<u8>,
    mix: Output,
    output: Vec<i16>,
    staged: Option<(u64, Output)>,
}

impl Audio {
    pub fn new(frames: Vec<Sample>, asc: &[u8], scale: u32, trim: u64) -> Result<Self> {
        if !(2..=64).contains(&asc.len()) || asc[0] >> 3 != 2 || scale == 0 {
            return Err(Error::Codec);
        }
        let freq = ((asc[0] & 7) << 1) | (asc[1] >> 7);
        let rate = *RATES.get(freq as usize).ok_or(Error::Codec)?;
        let channels = (asc[1] >> 3) & 15;
        if rate > 48000 || !(1..=2).contains(&channels) || asc[1] & 4 != 0 {
            return Err(Error::Codec);
        }
        let trim = trim.checked_mul(rate as u64).ok_or(Error::Limit)? / scale as u64;
        if trim >= frames.len() as u64 * SAMPLES { return Err(Error::Invalid); }
        let mut params = CodecParameters::new();
        params.for_codec(CODEC_TYPE_AAC).with_extra_data(asc.into());
        let decoder = AacDecoder::try_new(&params, &Default::default()).map_err(|_| Error::Codec)?;
        Ok(Self { frames, decoder: Box::new(decoder), rate, trim, cursor: None,
            pending: Vec::with_capacity(1024), compressed: Vec::new(),
            mix: Output::default(), output: Vec::with_capacity(MAX_PCM), staged: None })
    }

    pub fn reset(&mut self) {
        self.cursor = None;
        self.mix = Output::default();
        self.pending.clear();
        self.output.clear();
        self.staged = None;
        self.decoder.reset();
    }

    // Keep an entire refused batch intact. The decoder is already positioned
    // after its input, but the playback cursor and gain remain uncommitted.
    fn flush(&mut self, submit: &mut impl FnMut(&[i16], u32) -> bool) -> bool {
        let Some((end, state)) = self.staged else { return true };
        if !self.output.is_empty() && !submit(&self.output, self.rate) { return false; }
        self.output.clear();
        self.cursor = Some(end);
        self.mix = state;
        self.staged = None;
        true
    }

    fn decode(&mut self, reader: &mut Packets, index: usize) -> Result<()> {
        let frame = self.frames.get(index).ok_or(Error::Invalid)?;
        self.compressed.resize(frame.len as usize, 0);
        reader.read(*frame, &mut self.compressed)?;
        let packet = Packet::new_from_slice(1, index as u64 * SAMPLES, SAMPLES, &self.compressed);
        let AudioBufferRef::F32(buf) = self.decoder.decode(&packet).map_err(|_| Error::Invalid)?
            else { return Err(Error::Codec) };
        if buf.spec().rate != self.rate || buf.frames() != 1024 { return Err(Error::Codec); }
        let l = buf.chan(0);
        let r = if buf.spec().channels.count() == 2 { buf.chan(1) } else { l };
        self.pending.clear();
        self.pending.extend(l.iter().zip(r).map(|(&a, &b)| ((a + b) * 16383.5) as i16));
        Ok(())
    }

    pub fn pump(&mut self, reader: &mut Packets, ms: u64, duration: u64, volume: u16, speed: Speed,
                mut submit: impl FnMut(&[i16], u32) -> bool) -> Result<()> {
        let rate = self.rate as u64;
        let now = self.trim + ms * rate / 1000;
        let end = (self.trim + duration * rate / 1000).min(self.frames.len() as u64 * SAMPLES);
        if now >= end { return Ok(()); }
        let scaled = rate * u64::from(speed.quarters());
        let lead = (now + scaled / 40).min(end);
        if self.cursor.is_none_or(|pos| pos + scaled / 100 < now || pos > now + scaled / 20 + SAMPLES) {
            self.reset();
            // AAC uses a lapped transform. Warm up one preceding packet after a seek.
            let index = (now / SAMPLES) as usize;
            if index != 0 {
                self.decode(reader, index - 1)?;
                self.pending.clear();
            }
            self.cursor = Some(now);
        }
        if !self.flush(&mut submit) { return Ok(()); }
        let mut at = self.cursor.unwrap();
        let mut state = self.mix;
        // At 48 kHz and 2× speed, a 100 ms lead spans 9600 samples plus
        // a possible partial first packet. No unbounded catch-up loop.
        for _ in 0..11 {
            if at >= lead { break; }
            let skip = (at % SAMPLES) as usize;
            // Keep a partial decoded packet instead of queuing up to an
            // extra 256 ms at 8 kHz and half speed.
            let count = (1024 - skip).min((lead - at) as usize);
            let bound = (count * 4).div_ceil(usize::from(speed.quarters()));
            if self.output.len() + bound > MAX_PCM && !self.flush(&mut submit) {
                return Ok(());
            }
            if self.pending.is_empty() {
                self.decode(reader, (at / SAMPLES) as usize)?;
            }
            state = state.append(&self.pending[skip..skip + count], speed, volume, self.rate, &mut self.output);
            at += count as u64;
            self.staged = Some((at, state));
            if skip + count == 1024 || at == end {
                self.pending.clear();
            }
        }
        self.flush(&mut submit);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_speed_does_not_alias_a_nyquist_wave_to_a_constant() {
        let mut output = Vec::new();
        let step = Speed::parse("2").unwrap();
        let packet = [30000, -30000, 30000, -30000];
        let state = Output::default().append(&packet[..3], step, 1000, 24000, &mut output);
        assert_eq!(output, [0]);
        state.append(&packet[3..], step, 1000, 24000, &mut output);
        assert_eq!(output, [0, 0]);
    }

    #[test]
    fn speed_and_gain_are_independent_of_packet_boundaries() {
        let input: Vec<i16> = (0..7919).map(|i| (i * 331) as i16).collect();
        for ratio in ["0.5", "0.75", "1", "1.25", "1.5", "2"] {
            let speed = Speed::parse(ratio).unwrap();
            let mut continuous = Vec::new();
            let end = Output::default().append(&input, speed, 900, 44100, &mut continuous);
            assert_eq!(continuous.len(), input.len() * 4 / usize::from(speed.quarters()));
            let mut packets = Vec::new();
            let mut current = Output::default();
            for chunk in input.chunks(577) {
                current = current.append(chunk, speed, 900, 44100, &mut packets);
            }
            assert_eq!(continuous, packets);
            assert_eq!(end, current);
        }
    }

    #[test]
    fn volume_moves_smoothly_for_eight_ms_and_reaches_exact_target() {
        let mut pcm = Vec::new();
        for rate in [8000, 24000, 48000] {
            let steady = [25000; 1024];
            pcm.clear();
            let state = Output::default().append(&steady, Speed::default(), 1000, rate, &mut pcm);
            let n = rate as usize / 125;
            assert!(pcm[..n].windows(2).all(|p| p[0] <= p[1]));
            assert!(pcm[0] <= 400);
            assert!(pcm[n-1..].iter().all(|&v| v==25000));
            pcm.clear();
            state.append(&steady, Speed::default(), 250, rate, &mut pcm);
            assert!(pcm[..n].windows(2).all(|p| p[0] >= p[1]));
            assert!(pcm[0] > 24600);
            assert!(pcm[n-1..].iter().all(|&v| v==6250));
        }
    }
}
