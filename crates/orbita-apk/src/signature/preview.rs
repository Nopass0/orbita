//! A read-only APK review can outlive the file in the user's directory.
//! Only the original immutable bytes are used, including for the file hash.
use super::{Signature, rolling::Check};
use crate::{Info, Result};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use sha2::{Digest, Sha256};

struct Work {
    bytes: Arc<Vec<u8>>,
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
}

impl Preview {
    /// Validate the index once. Never inflate an application, DEX or JNI library.
    pub fn new(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let (index, layout) = orbita_zip::Index::open_with_layout(&bytes)?;
        let info = Info::from_index(&index, true)?;
        // The signer needs only the validated offsets and this exact snapshot.
        drop(index);
        let (verdict, content) = match super::inspect(&bytes, layout) {
            Ok(check) => (None, Some(check)),
            Err(reason) => (Some(reason), None),
        };
        Ok(Self {
            info,
            length: bytes.len(),
            verdict,
            digest: None,
            work: Some(Box::new(Work {
                bytes,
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

    /// Completion percentage for a progress indicator. Stays below 100 until
    /// both independent results are available.
    pub fn percent(&self) -> u8 {
        self.work.as_ref().map_or(100, |pending| {
            (pending.offset * 100 / self.length.max(1)).min(99) as u8
        })
    }

    /// Check at most 256 KiB of the file and one 256 KiB slice of signed
    /// content. Returns true once complete. Closing a card drops the job.
    pub fn advance(&mut self) -> bool {
        let Some(pending) = &mut self.work else {
            return true;
        };
        let end = (pending.offset + 256 * 1024).min(self.length);
        pending.file.update(&pending.bytes[pending.offset..end]);
        pending.offset = end;
        if let Some(content) = &mut pending.content
            && let Some(result) = content.step(&pending.bytes)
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
