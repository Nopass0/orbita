//! Standalone MPEG Layer III. Indexing does not decode PCM. The worker
//! owns the reservoir, synthesis history and scratch buffer across jobs.
mod index;
use super::{
    Error, Movie,
    pcm::Sound,
    ring::{Reader, Ring},
};
use alloc::{borrow::Cow, boxed::Box, sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};
use nanomp3_core::{DecodeError, Decoder, MAX_SAMPLES_PER_FRAME};

pub(super) struct Track {
    index: index::Index,
    slots: Arc<Ring>,
    failed: AtomicBool,
}

pub(super) fn parse(data: Cow<'static, [u8]>) -> Result<Movie, Error> {
    let track = Track {
        index: index::read(&data)?,
        slots: Arc::new(Ring::new()),
        failed: AtomicBool::new(false),
    };
    Movie::audio(data, Sound::Mp3(Arc::new(track)), "MP3")
}

impl Track {
    pub(super) fn playable(&self) -> bool {
        !self.failed.load(Ordering::Acquire)
    }

    pub(super) fn format(&self) -> (u64, usize, usize) {
        let i = &self.index;
        (i.format.rate, i.format.channels, i.frames - i.skip)
    }

    pub(super) fn request(&self, seconds: f64) -> (Option<usize>, bool) {
        if !self.playable() {
            return (None, false);
        }
        let i = &self.index;
        self.slots
            .request(seconds, i.format.rate, i.format.unit, i.skip, 0, i.frames)
    }

    pub(super) fn reader(&self) -> Reader {
        let i = &self.index;
        Reader::new(self.slots.clone(), i.format.unit, i.skip, 0, i.frames)
    }

    fn preroll(&self, first: usize) -> usize {
        // Recover the two synthesis granules immediately before the seek.
        // Allow enough earlier main-data bytes for the entire reservoir.
        let (mut remaining, overhead): (usize, usize) = if self.index.format.unit == 1152 {
            (511, 38)
        } else {
            (255, 23)
        };
        let mut cursor = first.saturating_sub(2);
        while remaining != 0 && cursor > 0 {
            cursor -= 1;
            let size = self.index.units[cursor].len();
            remaining = remaining.saturating_sub(size.saturating_sub(overhead).max(1));
        }
        cursor
    }
}

pub(super) struct Producer {
    decoder: Decoder,
    interleaved: Vec<i16>,
    next: usize,
    target: usize,
}

impl Producer {
    pub(super) fn advance(
        cursor: &mut Option<Box<Self>>,
        track: &Track,
        bytes: &[u8],
        first: usize,
    ) {
        if !track.playable() || first >= track.index.units.len() {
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
            .is_none_or(|state| state.next > first || state.next < first && state.target != first)
        {
            *cursor = Some(Box::new(Self {
                decoder: Decoder::new(),
                interleaved: vec![0; MAX_SAMPLES_PER_FRAME],
                target: first,
                next: track.preroll(first),
            }));
        }
        let state = cursor.as_mut()?;
        let i = &track.index;
        let format = i.format;
        let end = i.units.last()?.end;
        for id in state.next..(state.next + 8).min(i.units.len()) {
            let frame = &i.units[id];
            // Provide context for the sync check without letting one bad
            // packet trigger a rescan of the entire tail of the recording.
            let input = bytes.get(frame.start..end.min(frame.start + 16 * 1024))?;
            let (consumed, result) = state.decoder.decode(input, &mut state.interleaved);
            if consumed != frame.len() {
                return None;
            }
            state.next += 1;
            let info = match result {
                Err(DecodeError::ReservoirUnavailable(_)) if id < first => continue,
                other => other.ok()?,
            };
            if info.layer != 3
                || info.samples_produced != format.unit
                || u64::from(info.sample_rate) != format.rate
                || usize::from(info.channels.num()) != format.channels
            {
                return None;
            }
            if id < first {
                continue;
            }
            let block = state.interleaved[..format.channels * format.unit]
                .chunks_exact(format.channels)
                .map(|pair| [pair[0], pair[format.channels - 1]])
                .collect();
            track.slots.publish(id, Arc::new(block));
        }
        Some(())
    }
}
