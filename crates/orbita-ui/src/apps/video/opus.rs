//! Opus for mono/stereo WebM. Decode and 80 ms seek preroll run on
//! the same bounded worker as video. The mixer pins a ready packet and
//! never takes a blocking lock or calls the bitstream decoder.
use super::ring::{Block, Frame, Ring};
use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};
use core::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use opus_rs::OpusDecoder;

const RATE: usize = 48_000;
const PREROLL: usize = RATE * 80 / 1000;
const MAX_SAMPLES: usize = RATE * 120 / 1000;
const RUN: usize = 8;

pub(super) struct Config {
    pub(super) channels: usize,
    pub(super) preskip: usize,
    pub(super) first: u64,
    pub(super) padding: u64,
    pub(super) gain: i16,
}

struct Packet {
    bytes: Range<usize>,
    start: usize,
    samples: usize,
}

pub(super) struct Track {
    pub(super) channels: usize,
    gain: f32,
    packets: Vec<Packet>,
    ring: Ring,
    failed: AtomicBool,
    skip: usize,
    silence: usize,
    count: usize,
}

// RFC 6716 §3.2. Lengths and padding belong to the packet header.
// Validate them before handing a packet to the codec, including DTX
// (a zero-byte frame) and the 1275-byte upper bound for each frame.
fn frame_length(input: &mut &[u8]) -> Option<usize> {
    let (&n, rest) = input.split_first()?;
    *input = rest;
    let extra = if n < 252 {
        0
    } else {
        let (&high, rest) = input.split_first()?;
        *input = rest;
        4 * usize::from(high)
    };
    Some(usize::from(n) + extra)
}

pub(super) fn samples(bytes: &[u8]) -> Option<usize> {
    let (&toc, mut data) = bytes.split_first()?;
    let config = toc >> 3;
    let (n, variable) = match toc & 3 {
        0 => (1, false),
        1 => (2, false),
        2 => (2, true),
        _ => {
            let (&mode, rest) = data.split_first()?;
            data = rest;
            if mode & 0x40 != 0 {
                let mut padding = 0;
                loop {
                    let (&len, rest) = data.split_first()?;
                    data = rest;
                    padding += usize::from(len.min(254));
                    if len != 255 {
                        break;
                    }
                }
                data = data.get(..data.len().checked_sub(padding)?)?;
            }
            (usize::from(mode & 63), mode & 128 != 0)
        }
    };
    if !(1..=48).contains(&n) {
        return None;
    }
    if variable {
        let mut claimed = 0;
        for _ in 1..n {
            claimed += frame_length(&mut data)?;
        }
        if data.len().checked_sub(claimed)? > 1275 {
            return None;
        }
    } else if !data.len().is_multiple_of(n) || data.len() / n > 1275 {
        return None;
    }
    let unit = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        12..=15 => 480 << (config & 1),
        _ => 120 << (config & 3),
    };
    let duration = n * unit;
    (1..=MAX_SAMPLES).contains(&duration).then_some(duration)
}

impl Track {
    pub(super) fn new(
        source: &[u8],
        units: Vec<(u64, Range<usize>)>,
        config: Config,
    ) -> Option<Self> {
        let start = units.first()?.0;
        let ns = |frame: u64| {
            usize::try_from((frame as u128 * RATE as u128 + 500_000_000) / 1_000_000_000).ok()
        };
        let delay = ns(start.abs_diff(config.first))?;
        if delay > RATE * 30 || config.padding > 120_000_000 {
            return None;
        }
        let adjustment = if start >= config.first {
            delay as i64
        } else {
            -(delay as i64)
        } - config.preskip as i64;
        let skip = (-adjustment).max(0) as usize;
        let silence = adjustment.max(0) as usize;
        let mut packets = Vec::with_capacity(units.len());
        let mut count = 0;
        let mut prev = None;
        for (stamp, bytes) in units {
            let n = samples(source.get(bytes.clone())?)?;
            // Laced packets share the timestamp of their first packet.
            // Allow rounding at millisecond time bases, but no silent
            // removal of gaps or discontinuities.
            if prev != Some(stamp) && ns(stamp.checked_sub(start)?)?.abs_diff(count) > RATE / 250 {
                return None;
            }
            prev = Some(stamp);
            packets.push(Packet {
                bytes,
                start: count,
                samples: n,
            });
            count += n;
        }
        count = count.checked_sub(ns(config.padding)?)?;
        if count <= skip || count > RATE * 601 {
            return None;
        }
        Some(Self {
            channels: config.channels,
            gain: 32768. * libm::powf(10., f32::from(config.gain) / 5120.),
            ring: Ring::new(),
            failed: AtomicBool::new(false),
            packets,
            skip,
            silence,
            count,
        })
    }

    pub(super) fn playable(&self) -> bool {
        !self.failed.load(Ordering::Acquire)
    }

    pub(super) fn frames(&self) -> usize {
        self.count - self.skip + self.silence
    }

    fn index(&self, offset: usize) -> usize {
        self.packets
            .partition_point(|p| p.start <= offset)
            .saturating_sub(1)
    }

    pub(super) fn request(&self, seconds: f64) -> (Option<usize>, bool) {
        let frame = (seconds * RATE as f64) as usize;
        if !self.playable() || frame >= self.frames() {
            return (None, false);
        }
        let start = frame.saturating_sub(self.silence) + self.skip;
        let index = self.index(start);
        for (i, p) in self.packets.iter().enumerate().skip(index).take(96) {
            let ahead = p.start.saturating_sub(start);
            if ahead >= RATE * 3 / 4 {
                break;
            }
            if !self.ring.ready(i) {
                return (Some(i), ahead < RATE / 8);
            }
        }
        (None, false)
    }
}

pub(super) struct Producer {
    decoder: Box<OpusDecoder>,
    pcm: Vec<f32>,
    next: usize,
    target: usize,
}

impl Producer {
    fn new(track: &Track, first: usize) -> Option<Box<Self>> {
        // The no-std decoder is ~175 KiB. A return by value would put
        // its state and intermediate copies on a 256 KiB AP stack.
        let mut storage = Box::<OpusDecoder>::new_uninit();
        OpusDecoder::init(&mut storage, RATE as i32, track.channels).ok()?;
        // SAFETY: successful OpusDecoder::init returns &mut OpusDecoder
        // pointing into this exact slot. Its borrow ended above.
        let decoder = unsafe { storage.assume_init() };
        let next = track.index(track.packets.get(first)?.start.saturating_sub(PREROLL));
        Some(Box::new(Self {
            decoder,
            pcm: vec![0.; MAX_SAMPLES * track.channels],
            next,
            target: first,
        }))
    }

    pub(super) fn advance(
        cursor: &mut Option<Box<Self>>,
        track: &Track,
        bytes: &[u8],
        first: usize,
    ) {
        if !track.playable() || first >= track.packets.len() {
            return;
        }
        if Self::batch(cursor, track, bytes, first).is_none() {
            track.failed.store(true, Ordering::Release);
            *cursor = None;
        }
    }

    fn batch(
        cursor: &mut Option<Box<Self>>,
        track: &Track,
        bytes: &[u8],
        first: usize,
    ) -> Option<()> {
        if cursor
            .as_ref()
            .is_none_or(|p| p.next != first && (p.next > first || p.target != first))
        {
            *cursor = Self::new(track, first);
        }
        let state = cursor.as_mut()?;
        state.target = first;
        let limit = (state.next + RUN).min(track.packets.len());
        while state.next < limit {
            let i = state.next;
            let packet = &track.packets[i];
            let data = bytes.get(packet.bytes.clone())?;
            let n = state
                .decoder
                .decode(data, packet.samples, &mut state.pcm)
                .ok()?;
            if n != packet.samples {
                return None;
            }
            state.next += 1;
            if i < first {
                continue;
            }
            let mut frames = Vec::with_capacity(n);
            for values in state.pcm[..n * track.channels].chunks_exact(track.channels) {
                let left = (values[0] * track.gain) as i16;
                let right = (values[track.channels - 1] * track.gain) as i16;
                frames.push([left, right]);
            }
            track.ring.publish(i, Arc::new(frames));
        }
        Some(())
    }
}

#[derive(Clone)]
pub(super) struct Reader {
    track: Arc<Track>,
    current: Option<(usize, usize, Block)>,
}
impl PartialEq for Reader {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.track, &other.track)
    }
}
impl Reader {
    pub(super) fn new(track: Arc<Track>) -> Self {
        Self {
            track,
            current: None,
        }
    }

    pub(super) fn pair(&mut self, frame: usize) -> [Frame; 2] {
        if frame < self.track.silence {
            return [[0; 2]; 2];
        }
        let offset = frame - self.track.silence + self.track.skip;
        if self
            .current
            .as_ref()
            .is_none_or(|(_, start, pcm)| offset < *start || offset - *start >= pcm.len())
        {
            let id = self.track.index(offset);
            self.current = self
                .track
                .ring
                .read(id)
                .map(|pcm| (id, self.track.packets[id].start, pcm));
        }
        let Some((id, start, data)) = &self.current else {
            return [[0; 2]; 2];
        };
        let index = offset - *start;
        let a = data[index];
        let b = if offset + 1 >= self.track.count {
            a
        } else if index + 1 < data.len() {
            data[index + 1]
        } else {
            self.track.ring.read(*id + 1).map_or(a, |b| b[0])
        };
        [a, b]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_lengths_vbr_padding_and_frame_duration_are_bounded() {
        for (payload, count) in [
            (&[0][..], 480),
            (&[8, 1], 960),
            (&[16, 1], 1920),
            (&[24, 1], 2880),
            (&[96, 1], 480),
            (&[104, 1], 960),
            (&[128, 1], 120),
            (&[136, 1], 240),
            (&[144, 1], 480),
            (&[152, 1], 960),
            (&[153, 1, 2], 1920),
            (&[154, 1, 2, 3, 4], 1920),
            (&[155, 0xc3, 1, 1, 2, 11, 22, 33, 44, 99], 2880),
            (&[131, 48], MAX_SAMPLES),
        ] {
            assert_eq!(samples(payload), Some(count), "{payload:?}");
        }
        let mut padded = vec![155, 0x42, 255, 1, 6, 7];
        padded.resize(261, 0);
        assert_eq!(samples(&padded), Some(1920));
        let mut variable = vec![154, 255, 255];
        variable.resize(3 + 1275 + 1275, 1);
        assert_eq!(samples(&variable), Some(1920));
        variable.push(1);
        assert_eq!(samples(&variable), None);
        for payload in [
            &[][..],
            &[153, 12],
            &[154],
            &[154, 252],
            &[154, 10, 1, 2],
            &[155],
            &[155, 0],
            &[155, 7],
            &[155, 0xc3, 2, 0, 0],
            &[155, 0x42, 255],
            &[155, 0x42, 5, 1],
            &[155, 0x82, 10, 1, 2],
            &[131, 49],
        ] {
            assert_eq!(samples(payload), None, "{payload:?}");
        }
    }

    #[test]
    fn pre_skip_initial_silence_final_trim_and_discontinuities() {
        let setup = || Config {
            channels: 1,
            preskip: 312,
            first: 0,
            padding: 2_500_000,
            gain: 0,
        };
        let track = |start, next, cfg| Track::new(&[8, 8], vec![(start, 0..1), (next, 1..2)], cfg);
        let a = track(0, 20_000_000, setup()).unwrap();
        assert_eq!((a.skip, a.silence, a.frames()), (312, 0, 1488));
        let b = track(10_000_000, 30_000_000, setup()).unwrap();
        assert_eq!((b.skip, b.silence, b.frames()), (0, 168, 1968));
        assert!(track(0, 47_000_000, setup()).is_none());
        assert!(track(30_000_000, 0, setup()).is_none());
        assert!(
            track(
                0,
                20_000_000,
                Config {
                    padding: 45_000_000,
                    ..setup()
                }
            )
            .is_none()
        );
    }
}
