//! Bounded AAC-LC playback. Synchronize packet selection with the same
//! monotonic clock as video, keeping a short lead over the output device.
use super::{Error, Reader, Result, Sample};
use std::io::{Read, Seek, SeekFrom};
use symphonia_codec_aac::AacDecoder;
use symphonia_core::{
    audio::{AudioBufferRef, Signal},
    codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder},
    formats::Packet,
};

const SAMPLES: u64 = 1024;
const RATES: [u32; 12] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000];

pub(super) struct Audio {
    frames: Vec<Sample>,
    decoder: Box<AacDecoder>,
    rate: u32,
    trim: u64,
    // Absolute output sample including the encoder's priming interval.
    cursor: Option<u64>,
    pending: Vec<i16>,
    compressed: Vec<u8>,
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
            pending: Vec::with_capacity(1024), compressed: Vec::new() })
    }

    pub fn reset(&mut self) {
        self.cursor = None;
        self.pending.clear();
        self.decoder.reset();
    }

    fn decode(&mut self, reader: &mut Reader, index: usize, volume: u16) -> Result<()> {
        let frame = self.frames.get(index).ok_or(Error::Invalid)?;
        reader.seek(SeekFrom::Start(frame.start as u64))?;
        self.compressed.resize(frame.len as usize, 0);
        reader.read_exact(&mut self.compressed)?;
        let packet = Packet::new_from_slice(1, index as u64 * SAMPLES, SAMPLES, &self.compressed);
        let AudioBufferRef::F32(buf) = self.decoder.decode(&packet).map_err(|_| Error::Invalid)?
            else { return Err(Error::Codec) };
        if buf.spec().rate != self.rate || buf.frames() != 1024 { return Err(Error::Codec); }
        let l = buf.chan(0);
        let r = if buf.spec().channels.count() == 2 { buf.chan(1) } else { l };
        let gain = volume.min(1000) as f32 * (32767. / 2000.);
        self.pending.clear();
        self.pending.extend(l.iter().zip(r).map(|(&a, &b)| ((a + b) * gain) as i16));
        Ok(())
    }

    pub fn pump(&mut self, reader: &mut Reader, ms: u64, duration: u64, volume: u16,
                mut submit: impl FnMut(&[i16], u32) -> bool) -> Result<()> {
        let rate = self.rate as u64;
        let now = self.trim + ms * rate / 1000;
        let end = (self.trim + duration * rate / 1000).min(self.frames.len() as u64 * SAMPLES);
        if now >= end { return Ok(()); }
        let lead = (now + rate / 10).min(end);
        if self.cursor.is_none_or(|pos| pos + rate / 25 < now || pos > now + rate / 4) {
            self.reset();
            // AAC uses a lapped transform. Warm up one preceding packet after a seek.
            let index = (now / SAMPLES) as usize;
            if index != 0 {
                self.decode(reader, index - 1, volume)?;
                self.pending.clear();
            }
            self.cursor = Some(now);
        }
        for _ in 0..6 {
            let at = self.cursor.unwrap();
            if at >= lead { break; }
            if self.pending.is_empty() {
                self.decode(reader, (at / SAMPLES) as usize, volume)?;
            }
            let skip = (at % SAMPLES) as usize;
            let count = (1024 - skip).min((end - at) as usize);
            // A full queue must not silently consume a packet or decode it twice.
            if !submit(&self.pending[skip..skip + count], self.rate) { break; }
            self.cursor = Some(at + count as u64);
            self.pending.clear();
        }
        Ok(())
    }
}
