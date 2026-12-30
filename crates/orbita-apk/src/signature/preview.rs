//! A read-only APK review can outlive the file in the user's directory.
//! Only the original immutable bytes are used, including for the file hash.
use super::{Signature, rolling::Check};
use crate::{Info, Result};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use sha2::{Digest, Sha256};

#[cfg(feature = "storage")]
mod file;
#[cfg(feature = "stream-launch")]
mod stream;
#[cfg(feature = "stream-launch")]
pub(crate) use stream::Observation;
#[cfg(feature = "stream-launch")]
pub use stream::PreviewScan;

enum Input {
    Resident(Arc<Vec<u8>>),
    #[cfg(feature = "storage")]
    Ranges(file::Pages),
}

struct Work {
    #[cfg(feature = "stream-launch")]
    layout: orbita_zip::Layout,
    input: Input,
    offset: usize,
    file: Sha256,
    content: Option<Check>,
}

/// Read-only metadata, file checksum and signature policy for one snapshot.
/// This type never carries a launch, installation or update capability.
pub struct Preview {
    /// Display metadata from the same file. It cannot grant permissions.
    pub info: Info,
    length: usize,
    verdict: Option<Signature>,
    digest: Option<[u8; 32]>,
    work: Option<Box<Work>>,
    failure: Option<crate::Error>,
    #[cfg(feature = "stream-launch")]
    observation: Option<Box<Observation>>,
    #[cfg(feature = "stream-launch")]
    progress: Option<Arc<core::sync::atomic::AtomicU8>>,
}

impl Preview {
    /// Validate the index once. Never inflate an application, DEX or JNI library.
    pub fn new(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let (info, layout) = match orbita_zip::Index::open_with_layout(&bytes) {
            Ok((index, layout)) => (Info::from_index(&index, true)?, layout),
            // The ordinary index retains visuals and diagnostic headers.
            // Larger resident snapshots share the metadata-only ZIP rules
            // with range-backed previews, without duplicating the APK.
            Err(orbita_zip::Error::Limit) => Info::report_layout_at(bytes.len(), |at, out| {
                out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                Some(out.len())
            })?,
            Err(error) => return Err(error.into()),
        };
        let (verdict, content) = match super::inspect(&bytes, layout) {
            Ok(check) => (None, Some(check)),
            Err(reason) => (Some(reason), None),
        };
        Ok(Self {
            info,
            length: bytes.len(),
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
                input: Input::Resident(bytes),
                offset: 0,
                file: Sha256::new(),
                content,
            })),
        })
    }

    /// Byte count before dropping the source.
    pub fn size(&self) -> usize {
        self.length
    }

    /// APK v2 outcome. A supported signing key is never reported as verified
    /// until all signed sections have matched. Rejections can appear earlier.
    pub fn signature(&self) -> Option<Signature> {
        self.verdict
    }

    /// SHA-256 of the entire file, distinct from the certificate fingerprint.
    /// This does not indicate who published it.
    pub fn file_sha256(&self) -> Option<[u8; 32]> {
        self.digest
    }

    /// A deferred file became unreadable or inconsistent. An incomplete
    /// review never publishes a file checksum or a signing identity.
    pub fn error(&self) -> Option<crate::Error> {
        self.failure
    }

    /// Completion percentage for a progress indicator. Stays below 100 until
    /// both independent results are available.
    pub fn percent(&self) -> u8 {
        #[cfg(feature = "stream-launch")]
        if let Some(progress) = &self.progress {
            return progress.load(core::sync::atomic::Ordering::Relaxed);
        }
        if self.failure.is_some() {
            return 0;
        }
        self.work.as_ref().map_or(100, |pending| {
            (pending.offset as u64 * 100 / self.length.max(1) as u64).min(99) as u8
        })
    }

    /// Check at most 256 KiB of the file and one 256 KiB slice of signed
    /// content. Returns true once complete or failed (see [Self::error]).
    /// Closing a card releases the source and all pending work.
    pub fn advance(&mut self) -> bool {
        self.advance_pages::<4>(|| false)
    }

    fn advance_pages<const PAGES: usize>(&mut self, _cancelled: impl Fn() -> bool) -> bool {
        #[cfg(feature = "stream-launch")]
        if self.progress.is_some() {
            return false;
        }
        #[cfg(feature = "stream-launch")]
        if self
            .observation
            .as_ref()
            .is_some_and(|o| o.watch.check().is_err())
        {
            self.failure = Some(crate::Error::Changed);
            self.work = None;
            self.observation = None;
            self.verdict = None;
            self.digest = None;
            return true;
        }
        let Some(pending) = &mut self.work else {
            return true;
        };
        let bytes = match &mut pending.input {
            Input::Resident(bytes) => bytes,
            #[cfg(feature = "storage")]
            Input::Ranges(pages) => {
                match pages.advance::<PAGES>(
                    _cancelled,
                    &mut pending.file,
                    &mut pending.offset,
                    &mut pending.content,
                    #[cfg(feature = "stream-launch")]
                    self.observation.as_deref_mut(),
                ) {
                    Ok(false) => return false,
                    Ok(true) => {
                        self.digest = Some(core::mem::take(&mut pending.file).finalize().into());
                        if let Some(check) = &mut pending.content {
                            self.verdict =
                                Some(check.finish_pages().unwrap_or_else(|reason| reason));
                        }
                        self.work = None;
                        return true;
                    }
                    Err(error) => {
                        self.failure = Some(error);
                        self.verdict = None;
                        self.work = None;
                        return true;
                    }
                }
            }
        };
        let budget = PAGES * super::ranges::TRANSFER;
        let end = (pending.offset + budget).min(self.length);
        #[cfg(feature = "stream-launch")]
        if let Some(o) = &mut self.observation {
            for page in bytes[pending.offset..end].chunks(super::ranges::TRANSFER) {
                o.hashes.push(Sha256::digest(page).into());
            }
        }
        pending.file.update(&bytes[pending.offset..end]);
        pending.offset = end;
        if let Some(content) = &mut pending.content
            && let Some(result) = content
                .step_with(budget, |at, len| {
                    bytes.get(at..at + len).ok_or(Signature::Invalid)
                })
                .unwrap_or(Some(Signature::Invalid))
        {
            self.verdict = Some(result);
            pending.content = None;
        }
        if end == self.length && pending.content.is_none() {
            self.digest = Some(core::mem::take(&mut pending.file).finalize().into());
            self.work = None;
            return true;
        }
        false
    }
}
