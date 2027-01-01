//! Two independent checks of one resident version. Neither half can
//! publish a verdict, fingerprint or reader while the scan is divided.
use super::*;

/// Signed sections of the APK. Owns the sole verification snapshot
/// until it is returned to the card or cancelled.
pub struct PreviewContent(PreviewScan);

/// Whole-file SHA-256 for the same card. This half does not pin a second
/// copy or keep the original data alive between verification turns.
pub struct PreviewDigest {
    progress: Weak<AtomicU8>,
    watch: FileAccessWatch,
    source: Weak<Vec<u8>>,
    hash: Sha256,
    offset: usize,
}

impl PreviewScan {
    /// Try to run the two already required checks on separate workers.
    /// Only a fresh owner-bound scan backed by immutable bytes qualifies.
    /// A device, partial result or revoked source stays on its usual path.
    pub fn split(mut self) -> core::result::Result<(PreviewContent, PreviewDigest), Self> {
        let (Some(work), Some(owner)) = (&mut self.input.work, &self.input.observation) else {
            return Err(self);
        };
        let Input::Resident(bytes) = &work.input else {
            return Err(self);
        };
        if work.offset != 0
            || work.content.is_none()
            || !matches!(owner.proof, PageProof::Resident(_))
            || self.progress.strong_count() == 0
            || owner.watch.check().is_err()
        {
            return Err(self);
        }
        let file = PreviewDigest {
            progress: self.progress.clone(),
            watch: owner.watch.clone(),
            source: Arc::downgrade(bytes),
            hash: core::mem::take(&mut work.file),
            offset: 0,
        };
        Ok((PreviewContent(self), file))
    }
}

impl PreviewDigest {
    /// Check at most 64 KiB, preserving the host card's progress ceiling
    /// until both results arrive. A cancelled scan stops between pages.
    pub fn advance(&mut self) -> bool {
        if self.progress.strong_count() == 0 || self.watch.check().is_err() {
            return true;
        }
        let Some(bytes) = self.source.upgrade() else {
            return true;
        };
        let end = (self.offset + TRANSFER).min(bytes.len());
        self.hash.update(&bytes[self.offset..end]);
        self.offset = end;
        let Some(progress) = self.progress.upgrade() else {
            return true;
        };
        let percent = (end as u64 * 100 / bytes.len().max(1) as u64).min(99);
        progress.store(percent as u8, Ordering::Relaxed);
        end == bytes.len()
    }
}

impl PreviewContent {
    /// Check at most one signed page. The Android section/chunk framing,
    /// signer policy and signed end record are identical to a serial scan.
    pub fn advance(&mut self) -> bool {
        let scan = &mut self.0;
        let (Some(work), Some(owner)) = (&mut scan.input.work, &scan.input.observation) else {
            return true;
        };
        let Input::Resident(bytes) = &work.input else {
            return true;
        };
        if scan.progress.strong_count() == 0 || owner.watch.check().is_err() {
            return true;
        }
        if let Some(verdict) = super::super::resident_step(&mut work.content, bytes, TRANSFER) {
            scan.input.verdict = Some(verdict);
        }
        work.content.is_none()
    }

    /// Reunite a single card's check. If a queue filled after submission,
    /// the normal scan resumes at the two independent verified offsets.
    /// Even an identical concurrent review cannot contribute either half.
    pub fn join(self, file: PreviewDigest) -> Result<PreviewScan> {
        let mut scan = self.0;
        let work = scan.input.work.as_mut().ok_or(Error::Changed)?;
        let Input::Resident(bytes) = &work.input else {
            return Err(Error::Changed);
        };
        if !scan.progress.ptr_eq(&file.progress)
            || !file.source.ptr_eq(&Arc::downgrade(bytes))
            || file.offset > bytes.len()
        {
            return Err(Error::Changed);
        }
        work.file = file.hash;
        work.offset = file.offset;
        if work.offset == bytes.len() && work.content.is_none() {
            // No byte remains to read. Finalization checks revocation
            // once more, as does restoration on the owning GUI thread.
            scan.advance();
        }
        Ok(scan)
    }
}
