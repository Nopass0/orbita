//! Native FLAC streams. Index the encoded packets once, decode only the
//! requested interval on a worker and keep the mixer on immutable blocks.
mod decode;
mod index;
#[cfg(test)]
mod tests;

use super::{
    Error, Movie,
    pcm::Sound,
    ring::{PacketTrack, Ring, Variable},
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Track {
    info: index::Info,
    packets: Vec<index::Packet>,
    ring: Ring,
    failed: AtomicBool,
    count: usize,
}

pub(super) type Reader = Variable<Track>;

pub(super) fn parse(data: Cow<'static, [u8]>) -> Result<Movie, Error> {
    let (info, packets, count) = index::read(&data).ok_or(Error::Format)?;
    let track = Track {
        info,
        packets,
        count,
        ring: Ring::bounded(info.block),
        failed: AtomicBool::new(false),
    };
    Movie::audio(data, Sound::Flac(Arc::new(track)), "FLAC")
}

impl Track {
    pub(super) fn format(&self) -> (u64, usize, usize) {
        (self.info.rate as u64, self.info.channels, self.count)
    }

    pub(super) fn playable(&self) -> bool {
        !self.failed.load(Ordering::Acquire)
    }

    pub(super) fn request(&self, seconds: f64) -> (Option<usize>, bool) {
        let frame = (seconds * self.info.rate as f64) as usize;
        if !self.playable() || frame >= self.count {
            return (None, false);
        }
        let index = self.packet(frame).0;
        for (id, p) in self
            .packets
            .iter()
            .enumerate()
            .skip(index)
            .take(self.ring.capacity().saturating_sub(8))
        {
            let ahead = p.start.saturating_sub(frame);
            if ahead >= self.info.rate * 3 / 4 {
                break;
            }
            if !self.ring.ready(id) {
                return (Some(id), ahead < self.info.rate / 8);
            }
        }
        (None, false)
    }

    /// One independent subframe group per packet. Cap both packet count
    /// and total samples per job, including a large 16K-sample block.
    pub(super) fn advance(&self, bytes: &[u8], first: usize) {
        if !self.playable() {
            return;
        }
        let mut frames = 0;
        for (id, p) in self.packets.iter().enumerate().skip(first).take(8) {
            if frames > 0 && frames + p.samples > 8192 {
                break;
            }
            let Some(pcm) = decode::decode(self.info, p, bytes) else {
                self.failed.store(true, Ordering::Release);
                return;
            };
            frames += p.samples;
            self.ring.publish(id, Arc::new(pcm));
        }
    }
}

impl PacketTrack for Track {
    fn ring(&self) -> &Ring {
        &self.ring
    }
    fn end(&self) -> usize {
        self.count
    }
    fn packet(&self, frame: usize) -> (usize, usize) {
        let id = self
            .packets
            .partition_point(|p| p.start <= frame)
            .saturating_sub(1);
        (id, self.packets[id].start)
    }
}
