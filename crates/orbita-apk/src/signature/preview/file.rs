//! Pin one range-readable OrbitaFS version. The initial ZIP lookup needs
//! random access. Retain only the identities of pages it touched, and
//! compare each of them during the subsequent sequential verification.
use super::{Check, Input, Preview, Work};
use crate::{
    Error, Info, Result, SignatureError,
    signature::ranges::{TRANSFER, sections},
};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use orbita_fs::FileSource;
use sha2::{Digest, Sha256};

pub(super) struct Pages {
    source: Arc<dyn FileSource>,
    size: usize,
    page: Option<usize>,
    cache: Vec<u8>,
    seen: Vec<Option<[u8; 32]>>,
    remaining: usize,
}

impl Pages {
    fn new(size: usize, source: Arc<dyn FileSource>) -> Result<Self> {
        if size == 0 || size > orbita_zip::MAX_MANIFEST_REPORT {
            return Err(Error::Limit);
        }
        let count = size.div_ceil(TRANSFER);
        let mut seen = Vec::new();
        seen.try_reserve_exact(count).map_err(|_| Error::Limit)?;
        seen.resize(count, None);
        let mut cache = Vec::new();
        cache
            .try_reserve_exact(size.min(TRANSFER))
            .map_err(|_| Error::Limit)?;
        cache.resize(size.min(TRANSFER), 0);
        Ok(Self {
            source,
            size,
            page: None,
            cache,
            seen,
            // Bound read amplification by adversarial local header order.
            // Allow extra lookups for the manifest and the signing envelope.
            remaining: 2 * count + 32,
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

    fn load(&mut self, index: usize, record: bool) -> Result<usize> {
        self.live()?;
        if record {
            self.remaining = self.remaining.checked_sub(1).ok_or(Error::Limit)?;
        }
        let seen = self.seen.get_mut(index).ok_or(Error::Storage)?;
        let at = index * TRANSFER;
        let n = TRANSFER.min(self.size - at);
        self.page = None;
        let bytes = &mut self.cache[..n];
        if self.source.read_at(at, bytes) != Ok(n) {
            return Err(Error::Storage);
        }
        if record || seen.is_some() {
            let current: [u8; 32] = Sha256::digest(bytes).into();
            if seen.is_some_and(|old| old != current) {
                return Err(Error::Changed);
            }
            if record {
                *seen = Some(current);
            }
        }
        self.live()?;
        self.page = Some(index);
        Ok(n)
    }

    fn read(&mut self, mut at: usize, mut out: &mut [u8]) -> Result<()> {
        self.live()?;
        if at.checked_add(out.len()).is_none_or(|end| end > self.size) {
            return Err(Error::Storage);
        }
        while !out.is_empty() {
            let index = at / TRANSFER;
            if self.page != Some(index) {
                self.load(index, true)?;
            }
            let begin = at % TRANSFER;
            let n = out.len().min(TRANSFER - begin);
            out[..n].copy_from_slice(&self.cache[begin..begin + n]);
            out = &mut out[n..];
            at += n;
        }
        self.live()
    }

    pub(super) fn advance(
        &mut self,
        file: &mut Sha256,
        offset: &mut usize,
        content: &mut Option<Check>,
    ) -> Result<bool> {
        for _ in 0..4 {
            // Always reread, even when the initial lookup ended on this page.
            let n = self.load(*offset / TRANSFER, false)?;
            let bytes = &self.cache[..n];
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
        let mut pages = Pages::new(size, source)?;
        let mut error = None;
        let initial = Info::report_layout_at(size, |at, out| {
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
            work: Some(Box::new(Work {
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
