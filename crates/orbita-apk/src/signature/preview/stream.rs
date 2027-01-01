//! Bind subsequent page checks to the same immutable bytes as the v2 verdict.
//! Only a literal file owned by this login may opt in. No page, reader,
//! entry point or installation authority survives the display scan.
use super::*;
use crate::{
    Error, SignedReads, VerifiedSignature,
    signature::{
        CheckedPages,
        ranges::{PageProof, TRANSFER},
    },
};
use alloc::{string::String, sync::Weak};
use core::sync::atomic::{AtomicU8, Ordering};
use orbita_fs::{AccessRequest, FileAccessWatch, FsError, MemoryVolume};

mod pair;
#[cfg(test)]
mod pair_tests;
pub use pair::{PreviewContent, PreviewDigest};

pub(crate) struct Observation {
    pub watch: FileAccessWatch,
    epoch: (usize, u64),
    path: String,
    id: String,
    version: u64,
    dex: usize,
    layout: orbita_zip::Layout,
    proof: PageProof,
    pub(super) stats: SignedReads,
    modules: Option<Box<orbita_zip::AndroidModulePlan>>,
}

impl Observation {
    // A deferred source must authenticate *every* observed page, even
    // when its backing device also promises a stable generation.
    pub(super) fn record(&mut self, bytes: &[u8]) -> Result<()> {
        let PageProof::Digests(hashes) = &mut self.proof else {
            return Err(Error::Changed);
        };
        hashes.push(Sha256::digest(bytes).into());
        Ok(())
    }
}

/// One owner-checked sequential verification in flight. The card keeps
/// the manifest. This task owns its reader, hashes and progress token.
/// It contains no reference to a volume or an execution context.
pub struct PreviewScan {
    input: Box<Preview>,
    progress: Weak<AtomicU8>,
}

impl PreviewScan {
    /// Verify one page, then yield. A dropped card cancels subsequent
    /// reads. The displayed percentage stays below 100 until rejoined.
    pub fn advance(&mut self) -> bool {
        if self.progress.strong_count() == 0 {
            return true;
        }
        let progress = &self.progress;
        let done = self
            .input
            .advance_pages::<1>(|| progress.strong_count() == 0);
        let Some(progress) = self.progress.upgrade() else {
            return true;
        };
        progress.store(self.input.percent().min(99), Ordering::Relaxed);
        done
    }

    /// Restore the same card after completion or a rejected submission.
    /// A different card can never receive the verified source. Report a
    /// worker failure directly, even if it already cleared the watch.
    pub fn restore(mut self, card: &mut Preview) -> Result<()> {
        let progress = card.progress.as_ref().ok_or(Error::Changed)?;
        if !self.progress.ptr_eq(&Arc::downgrade(progress)) {
            return Err(Error::Changed);
        }
        self.input.info = core::mem::take(&mut card.info);
        *card = *self.input;
        if card
            .observation
            .as_ref()
            .is_some_and(|o| o.watch.check().is_err())
        {
            card.advance_page();
            return Err(Error::Changed);
        }
        if let Some(error) = card.error() {
            return Err(error);
        }
        Ok(())
    }
}

impl Preview {
    /// Verify at most 64 KiB. Useful for devices without an idle worker.
    pub fn advance_page(&mut self) -> bool {
        self.advance_pages::<1>(|| false)
    }

    /// Transfer the sole reader for a live review. While it is away the
    /// original card can show progress but cannot issue a verification.
    pub fn take_scan(&mut self) -> Option<PreviewScan> {
        if self.work.is_none() || self.observation.is_none() || self.progress.is_some() {
            return None;
        }
        let progress = Arc::new(AtomicU8::new(self.percent()));
        let input = Box::new(Preview {
            info: Info::default(),
            length: self.length,
            verdict: self.verdict.take(),
            digest: None,
            failure: None,
            work: self.work.take(),
            observation: self.observation.take(),
            progress: None,
        });
        self.progress = Some(progress.clone());
        Some(PreviewScan {
            input,
            progress: Arc::downgrade(&progress),
        })
    }

    pub(crate) fn for_owner(fs: &MemoryVolume, path: &str, size: usize) -> Result<Self> {
        let watch = fs.watch_desktop_read(path).map_err(|_| Error::Storage)?;
        let mut report = super::Report {
            capture: size > crate::MAX_APK,
            modules: None,
        };
        let mut preview = match fs.file_source(path) {
            Ok(input) => Self::from_report(size, input, &mut report)?,
            Err(FsError::Unsupported) => Self::from_snapshot(
                fs.file_version(path).map_err(|_| Error::Storage)?,
                &mut report,
            )?,
            Err(_) => return Err(Error::Storage),
        };
        watch.check().map_err(|_| Error::Changed)?;
        if preview.length != size {
            return Err(Error::Changed);
        }
        if preview.verdict.is_none() {
            let work = preview.work.as_ref().ok_or(Error::Storage)?;
            let proof = match &work.input {
                Input::Resident(bytes) => PageProof::Resident(
                    fs.watch_file_version(path, bytes)
                        .map_err(|_| Error::Changed)?,
                ),
                Input::Ranges(_) => {
                    let mut hashes = Vec::new();
                    hashes
                        .try_reserve_exact(size.div_ceil(TRANSFER))
                        .map_err(|_| Error::Limit)?;
                    PageProof::Digests(hashes)
                }
            };
            preview.observation = Some(Box::new(Observation {
                watch,
                epoch: fs.desktop_epoch(),
                path: String::from(path),
                id: preview.info.id.clone(),
                version: preview.info.long_version_code(),
                dex: preview.info.dex_files,
                layout: work.layout,
                proof,
                stats: SignedReads::default(),
                modules: report.modules,
            }));
        }
        Ok(preview)
    }

    // Public manifest fields are presentation data. Reject any change to
    // identity and check the signed manifest again when linking the APK.
    pub(crate) fn take_pages(
        &mut self,
        fs: &MemoryVolume,
        path: &str,
    ) -> Result<Option<CheckedPages>> {
        if self.observation.is_none() || self.work.is_some() || self.failure.is_some() {
            return Ok(None);
        }
        let (Some(Signature::V2(certificate_sha256)), Some(file_sha256)) =
            (self.verdict, self.digest)
        else {
            return Ok(None);
        };
        let o = self.observation.take().ok_or(Error::Storage)?;
        if o.epoch != fs.desktop_epoch()
            || o.path != path
            || o.id != self.info.id
            || o.version != self.info.long_version_code()
            || o.dex != self.info.dex_files
            || o.watch.check().is_err()
            || fs.desktop_owned(path, AccessRequest::READ).is_err()
        {
            return Err(Error::Changed);
        }
        CheckedPages::new(
            self.length,
            o.layout,
            o.proof,
            VerifiedSignature {
                certificate_sha256,
                file_sha256,
            },
            o.stats,
            o.modules,
        )
        .map(Some)
    }
}
