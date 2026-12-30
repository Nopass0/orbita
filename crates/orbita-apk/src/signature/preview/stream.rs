//! Collect page digests from the same sequential bytes as the v2 verdict.
//! Only a literal file owned by this login may opt in. No page, reader,
//! entry point or installation authority survives the display scan.
use super::*;
use crate::{
    Error, SignedReads, VerifiedSignature,
    signature::{CheckedPages, ranges::TRANSFER},
};
use alloc::string::String;
use orbita_fs::{AccessRequest, FileAccessWatch, FsError, MemoryVolume};

pub(crate) struct Observation {
    pub watch: FileAccessWatch,
    epoch: (usize, u64),
    path: String,
    id: String,
    version: u64,
    dex: usize,
    layout: orbita_zip::Layout,
    pub(super) hashes: Vec<[u8; 32]>,
    pub(super) stats: SignedReads,
}

impl Preview {
    pub(crate) fn for_owner(fs: &MemoryVolume, path: &str, size: usize) -> Result<Self> {
        let watch = fs.watch_desktop_read(path).map_err(|_| Error::Storage)?;
        let mut preview = match fs.file_source(path) {
            Ok(input) => Self::from_ranges(size, input)?,
            Err(FsError::Unsupported) => {
                Self::new(fs.file_version(path).map_err(|_| Error::Storage)?)?
            }
            Err(_) => return Err(Error::Storage),
        };
        watch.check().map_err(|_| Error::Changed)?;
        if preview.length != size {
            return Err(Error::Changed);
        }
        if preview.verdict.is_none() {
            let mut hashes = Vec::new();
            hashes
                .try_reserve_exact(size.div_ceil(TRANSFER))
                .map_err(|_| Error::Limit)?;
            preview.observation = Some(Box::new(Observation {
                watch,
                epoch: fs.desktop_epoch(),
                path: String::from(path),
                id: preview.info.id.clone(),
                version: preview.info.long_version_code(),
                dex: preview.info.dex_files,
                layout: preview.work.as_ref().ok_or(Error::Storage)?.layout,
                hashes,
                stats: SignedReads::default(),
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
            o.hashes,
            VerifiedSignature {
                certificate_sha256,
                file_sha256,
            },
            o.stats,
        )
        .map(Some)
    }
}
