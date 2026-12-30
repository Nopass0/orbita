//! Pin one range-readable OrbitaFS version. The initial ZIP lookup needs
//! random access. Check every range it returned against the subsequent
//! sequential verification, even when the same range was read twice.
mod journal;
use super::{Check, Input, Preview, Work};
use crate::{
    Error, Result, SignatureError,
    signature::ranges::{TRANSFER, sections},
};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use journal::Journal;
use orbita_fs::FileSource;
use sha2::{Digest, Sha256};

pub(super) struct Pages {
    source: Arc<dyn FileSource>,
    size: usize,
    cache: Vec<u8>,
    seen: Journal,
    #[cfg(feature = "stream-launch")]
    stats: crate::SignedReads,
}

impl Pages {
    fn new(size: usize, source: Arc<dyn FileSource>) -> Result<Self> {
        if size == 0 || size > orbita_zip::MAX_MANIFEST_REPORT {
            return Err(Error::Limit);
        }
        let seen = Journal::new(size)?;
        let mut cache = Vec::new();
        cache
            .try_reserve_exact(size.min(TRANSFER))
            .map_err(|_| Error::Limit)?;
        cache.resize(size.min(TRANSFER), 0);
        Ok(Self {
            source,
            size,
            cache,
            seen,
            #[cfg(feature = "stream-launch")]
            stats: crate::SignedReads::default(),
        })
    }

    fn live(&self) -> Result<()> {
        if self.source.range_failed() {
            return Err(Error::Storage);
        }
        if self.source.range_len() != Some(self.size) {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn exact(&self, at: usize, bytes: &mut [u8]) -> Result<()> {
        self.live()?;
        if self.source.read_at(at, bytes) != Ok(bytes.len()) {
            return Err(Error::Storage);
        }
        self.live()
    }

    fn read(&mut self, mut at: usize, out: &mut [u8]) -> Result<()> {
        if at.checked_add(out.len()).is_none_or(|end| end > self.size) {
            return Err(Error::Storage);
        }
        for bytes in out.chunks_mut(TRANSFER) {
            self.exact(at, bytes)?;
            #[cfg(feature = "stream-launch")]
            {
                self.stats.verification_calls += 1;
                self.stats.verification_bytes += bytes.len();
            }
            self.seen.record(at, bytes)?;
            at += bytes.len();
        }
        Ok(())
    }

    pub(super) fn advance<const PAGES: usize>(
        &mut self,
        cancelled: impl Fn() -> bool,
        file: &mut Sha256,
        offset: &mut usize,
        content: &mut Option<Check>,
        #[cfg(feature = "stream-launch")] mut observation: Option<&mut super::Observation>,
    ) -> Result<bool> {
        for _ in 0..PAGES {
            // Always reread, even when the initial lookup ended on this page.
            self.live()?;
            let n = TRANSFER.min(self.size - *offset);
            if self.source.read_at(*offset, &mut self.cache[..n]) != Ok(n) {
                return Err(Error::Storage);
            }
            // The card may have disappeared while the medium was
            // blocked. Release this reader before hashing even one byte.
            if cancelled() {
                return Err(Error::Changed);
            }
            self.live()?;
            let bytes = &self.cache[..n];
            self.seen.check(*offset / TRANSFER, bytes)?;
            #[cfg(feature = "stream-launch")]
            if let Some(o) = observation.as_deref_mut() {
                self.stats.verification_calls += 1;
                self.stats.verification_bytes += n;
                o.hashes.push(Sha256::digest(bytes).into());
                if *offset + n == self.size {
                    o.stats = core::mem::take(&mut self.stats);
                }
            }
            file.update(bytes);
            if let Some(check) = content {
                check.page(*offset, bytes).map_err(|_| Error::Integrity)?;
            }
            *offset += n;
            if *offset == self.size {
                self.live()?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Preview {
    pub(crate) fn from_ranges(size: usize, source: Arc<dyn FileSource>) -> Result<Self> {
        Self::from_report(size, source, &mut super::Report::default())
    }

    pub(super) fn from_report(
        size: usize,
        source: Arc<dyn FileSource>,
        report: &mut super::Report,
    ) -> Result<Self> {
        let mut pages = Pages::new(size, source)?;
        let mut error = None;
        let initial = report.read(size, |at, out| {
            if error.is_some() {
                return None;
            }
            match pages.read(at, out) {
                Ok(()) => Some(out.len()),
                Err(e) => {
                    error = Some(e);
                    None
                }
            }
        });
        if let Some(e) = error {
            return Err(e);
        }
        let (info, layout) = initial?;
        let (verdict, content) = match sections(size, layout, |at, out| {
            pages.read(at, out).map_err(Into::into)
        }) {
            Ok(parts) => (None, Some(parts.check)),
            Err(SignatureError::Rejected(reason)) => (Some(reason), None),
            Err(SignatureError::Input(error)) => return Err(error),
        };
        pages.live()?;
        Ok(Self {
            info,
            length: size,
            verdict,
            digest: None,
            failure: None,
            #[cfg(feature = "stream-launch")]
            observation: None,
            #[cfg(feature = "stream-launch")]
            progress: None,
            work: Some(Box::new(Work {
                #[cfg(feature = "stream-launch")]
                layout,
                input: Input::Ranges(pages),
                offset: 0,
                file: Sha256::new(),
                content,
            })),
        })
    }
}

#[cfg(test)]
mod tests;
