//! One cancellable read from the original medium. The desktop calls step
//! while it owns the job. No device, cache or volume lock survives a yield.
use super::{Arc, FsError, Package, Packages, Vec};
use orbita_fs::{FileRead, fat::FatReader};
#[cfg(not(any(feature = "live-usb", feature = "installed")))]
use sha2::{Digest, Sha256};

pub(super) struct Read {
    source: Arc<Package>,
    reader: Option<FatReader<Packages>>,
    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    digest: Sha256,
    observed: usize,
    finished: bool,
}

impl Read {
    pub(super) fn new(source: Arc<Package>) -> Self {
        Self {
            source,
            reader: None,
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            digest: Sha256::new(),
            observed: 0,
            finished: false,
        }
    }
}

impl FileRead for Read {
    fn step(&mut self, max_bytes: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        if core::mem::replace(&mut self.finished, true) {
            return Err(FsError::Corrupted);
        }
        let medium = &self.source;
        if self.reader.is_none() {
            medium.check_space()?;
            self.reader = Some(FatReader::open(medium.disk.clone(), &medium.path, &medium.entry)
                .map_err(|_| FsError::Corrupted)?);
        }
        let reader = self.reader.as_mut().ok_or(FsError::Corrupted)?;
        let result = reader.step(max_bytes, &mut |part, _active| {
            // The observer can run while a device is locked. No allocation,
            // publication, logging or additional device access here.
            #[cfg(not(any(feature = "live-usb", feature = "installed")))]
            self.digest.update(part);
            self.observed = self.observed.saturating_add(part.len());
        }).map_err(|_| FsError::Corrupted)?;
        let Some(data) = result else {
            self.finished = false;
            return Ok(None);
        };
        if self.observed != data.len() || data.len() != medium.entry.size as usize {
            return Err(FsError::Corrupted);
        }
        // Use the same identity pin as the synchronous reader. This is
        // solely a consistency check, independent of executable validation.
        #[cfg(not(any(feature = "live-usb", feature = "installed")))]
        {
            let digest: [u8; 32] = core::mem::take(&mut self.digest).finalize().into();
            // A progressive read can win publication in CheckedSource.
            // Require the volume pin here too. It cannot mint a transfer
            // receipt, so admission still hashes this allocation in full.
            #[cfg(feature = "test-source-desktop-volume")]
            if medium.path == super::desktop::LIBRARIES
                && (data.len() != orbita_linux_abi::VOLUME_BYTES || digest != orbita_linux_abi::VOLUME_SHA256)
            {
                return Err(FsError::Corrupted);
            }
            if *medium.digest.call_once(|| digest) != digest {
                return Err(FsError::Corrupted);
            }
        }
        #[cfg(feature = "test-kit")]
        orbita_platform::log_line_fmt(format_args!(
            "packages: read on demand bytes={} cluster={}", data.len(), medium.entry.first_cluster
        ));
        Ok(Some(Arc::new(data)))
    }
}
