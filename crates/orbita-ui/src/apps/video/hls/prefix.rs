//! Build an immutable index for all complete segments received so far.
//! The browser submits this work on an AP. Rechecking the complete prefix
//! preserves AVC decode dependencies, AAC priming and continuity validation,
//! including packet counters and fragment timestamps across segment edges.
use super::super::Movie;
use alloc::{borrow::Cow, sync::Arc, vec::Vec};

pub(crate) struct Prefix(pub(in crate::apps::video) Movie);

impl super::SingleFile {
    /// The AP receives exactly one complete response. Validate each
    /// boundary, then index the original bytes directly, once.
    pub(crate) fn index(self, bytes: Vec<u8>, mapped: bool) -> Option<Prefix> {
        if bytes.is_empty() || bytes.len() != self.size() {
            return None;
        }
        if mapped {
            super::super::mp4::media_source::hls_ranges(&bytes, &self.ends)?;
        } else {
            let mut start = 0;
            for end in self.ends {
                let part = bytes.get(start..end)?;
                if !part.starts_with(&[0x47]) || !part.len().is_multiple_of(188) {
                    return None;
                }
                start = end;
            }
        }
        let prefix = Prefix::complete(bytes)?;
        let duration = prefix.0.duration();
        (duration > 0. && duration <= super::MAX_SECONDS).then_some(prefix)
    }
}

impl Prefix {
    /// A complete file already owned by the caller. It uses the same AP
    /// handoff as segmented streams without rebuilding a contiguous copy.
    pub(crate) fn complete(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() > super::super::embedded::MAX_INLINE {
            return None;
        }
        Movie::parse(Cow::Owned(bytes)).ok().map(Self)
    }

    pub(crate) fn read(chunks: &[Arc<Vec<u8>>], mapped: bool) -> Option<Self> {
        if chunks.len() <= usize::from(mapped)
            || chunks.len() > super::SEGMENTS + usize::from(mapped)
        {
            return None;
        }
        let mut size = 0usize;
        for part in chunks {
            if part.is_empty() || !mapped && (part[0] != 0x47 || !part.len().is_multiple_of(188)) {
                return None;
            }
            size = size.checked_add(part.len())?;
        }
        if size > super::super::embedded::MAX_INLINE
            || mapped && !matches!(chunks[0].get(4..8), Some(b"ftyp" | b"moov" | b"styp"))
        {
            return None;
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).ok()?;
        for part in chunks {
            bytes.extend_from_slice(part);
        }
        let movie = Movie::parse(Cow::Owned(bytes)).ok()?;
        (movie.duration() > 0. && movie.duration() <= super::MAX_SECONDS).then_some(Self(movie))
    }
}
