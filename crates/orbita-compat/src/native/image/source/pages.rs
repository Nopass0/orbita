//! Authenticate every original page before exposing any part to a range
//! reader. Hash the short last page without padding. Never load the file.
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_fs::{FileSource, FsError, MemoryVolume};
use sha2::{Digest, Sha256};

const PAGE: usize = 4096;
const GROUP: usize = 64 << 10;

#[cfg(feature = "source-verified-meter")]
mod meter;
#[cfg(feature = "source-verified-meter")]
pub use meter::Meter;
mod retained;

/// Immutable ranges checked against the original page digests on every read.
/// This object does not authenticate the table itself. The consumer must pin
/// its digest independently of the file and the device providing the bytes.
pub struct Verified {
    source: Arc<dyn FileSource>,
    pages: &'static [u8],
    size: usize,
    failed: AtomicBool,
    #[cfg(feature = "source-verified-meter")]
    meter: Option<&'static Meter>,
}

impl Verified {
    /// Require an exact length and one SHA-256 digest per page. No read or
    /// executable mapping takes place when constructing the view.
    pub fn new(
        source: Arc<dyn FileSource>,
        pages: &'static [u8],
        size: usize,
    ) -> Result<Self, FsError> {
        if size == 0
            || source.range_len() != Some(size)
            || source.range_failed()
            || pages.len() != size.div_ceil(PAGE) * 32
        {
            return Err(FsError::Corrupted);
        }
        Ok(Self {
            source,
            pages,
            size,
            failed: AtomicBool::new(false),
            #[cfg(feature = "source-verified-meter")]
            meter: None,
        })
    }

    /// Supply a clock only for the isolated, measured release comparison.
    #[cfg(feature = "source-verified-meter")]
    pub fn metered(mut self, meter: &'static Meter) -> Self {
        self.meter = Some(meter);
        self
    }

    // Both the reader's four-byte probes and the process's full pages use
    // exactly this source. No bytes are published after a failed command.
    fn read(&self, base: usize, bytes: &mut [u8]) -> Result<(), FsError> {
        #[cfg(feature = "source-verified-meter")]
        let before = self.meter.map_or(0, Meter::now);
        if self.range_failed()
            || self.source.read_at(base, bytes) != Ok(bytes.len())
            || self.range_failed()
        {
            return Err(FsError::InvalidHandle);
        }
        #[cfg(feature = "source-verified-meter")]
        let loaded = self.meter.map_or(0, Meter::now);
        self.verify(base, bytes)?;
        #[cfg(feature = "source-verified-meter")]
        if let Some(meter) = self.meter {
            meter.record(bytes.len(), before, loaded);
        }
        Ok(())
    }

    fn verify(&self, base: usize, bytes: &[u8]) -> Result<(), FsError> {
        for (i, page) in bytes.chunks(PAGE).enumerate() {
            let pos = (base / PAGE + i) * 32;
            if self.pages.get(pos..pos + 32) != Some(&Sha256::digest(page)[..]) {
                return Err(FsError::Corrupted);
            }
        }
        Ok(())
    }

    fn copy(&self, mut at: usize, mut out: &mut [u8]) -> Result<(), FsError> {
        let mut scratch = Vec::new();
        while !out.is_empty() {
            let prefix = at % PAGE;
            let base = at - prefix;
            let size = PAGE.min(self.size - base);
            let n = if prefix == 0 && out.len() >= size {
                // Keep full pages in the caller's buffer and issue a
                // single read for an aligned group, including a final tail.
                let n = if out.len() == self.size - base {
                    out.len()
                } else {
                    out.len() / PAGE * PAGE
                };
                self.read(base, &mut out[..n])?;
                n
            } else {
                if scratch.is_empty() {
                    scratch
                        .try_reserve_exact(PAGE)
                        .map_err(|_| FsError::NoSpace)?;
                    scratch.resize(PAGE, 0);
                }
                self.read(base, &mut scratch[..size])?;
                let n = out.len().min(size - prefix);
                out[..n].copy_from_slice(&scratch[prefix..prefix + n]);
                n
            };
            out = &mut out[n..];
            at += n;
        }
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }
}

impl FileSource for Verified {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        Err(FsError::Unsupported)
    }
    fn range_len(&self) -> Option<usize> {
        Some(self.size)
    }
    fn range_usage(&self) -> Option<(u64, u64)> {
        self.source.range_usage()
    }
    fn range_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
            || self.source.range_len() != Some(self.size)
            || self.source.range_failed()
    }

    // Forward only an existing request from the immutable mapping path.
    // No read-ahead. None is legal only before a device command. A partial
    // transfer, revocation or one bad page retires both views of this file.
    #[cfg(feature = "source-verified-pair")]
    fn try_read_pair_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        if offset
            .checked_add(out.len())
            .is_none_or(|end| end > self.size)
        {
            out.fill(0);
            return Err(FsError::Corrupted);
        }
        let result = (|| {
            if self.range_failed() {
                return Err(FsError::InvalidHandle);
            }
            if !offset.is_multiple_of(PAGE) || out.len() != 2 * GROUP {
                return Ok(None);
            }
            #[cfg(feature = "source-verified-meter")]
            let before = self.meter.map_or(0, Meter::now);
            let count = self.source.try_read_pair_at(offset, out)?;
            if let Some(n) = count {
                if n != out.len() {
                    return Err(FsError::Corrupted);
                }
                #[cfg(feature = "source-verified-meter")]
                let loaded = self.meter.map_or(0, Meter::now);
                self.verify(offset, out)?;
                #[cfg(feature = "source-verified-meter")]
                if let Some(meter) = self.meter {
                    meter.record(n, before, loaded);
                }
            }
            if self.range_failed() {
                return Err(FsError::InvalidHandle);
            }
            Ok(count)
        })();
        if result.is_err() {
            self.failed.store(true, Ordering::Release);
            out.fill(0);
        }
        result
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if out.len() > GROUP
            || offset
                .checked_add(out.len())
                .is_none_or(|end| end > self.size)
        {
            out.fill(0);
            return Err(FsError::Corrupted);
        }
        if let Err(error) = self.copy(offset, out) {
            self.failed.store(true, Ordering::Release);
            out.fill(0);
            return Err(error);
        }
        Ok(out.len())
    }
}

/// Receipt for one protected OrbitaFS version. The constructor is private
/// so a bare file handle cannot be mistaken for a checked page source.
/// This neither grants network access nor keeps the medium alive.
pub struct Installed {
    version: Weak<dyn FileSource>,
    retained: Option<Weak<retained::File>>,
    bytes: usize,
    root: [u8; 32],
}

impl Verified {
    /// Install only into a vacant name. Bind the table hash to the *outer*
    /// checked source returned by OrbitaFS, which is the version readers use.
    /// No executable bytes are fetched or placed in memory at installation.
    pub fn install(self, fs: &mut MemoryVolume, path: &str) -> Result<Installed, FsError> {
        self.install_with(fs, path, None)
    }

    /// As in [Self::install], but allow this version to keep a bounded
    /// private copy of ranges which have already passed verification.
    /// The owner must periodically call [Installed::collect_retained].
    pub fn install_retained(
        self,
        fs: &mut MemoryVolume,
        path: &str,
        free_bytes: fn() -> usize,
    ) -> Result<Installed, FsError> {
        self.install_with(fs, path, Some(free_bytes))
    }

    fn install_with(
        self,
        fs: &mut MemoryVolume,
        path: &str,
        free: Option<fn() -> usize>,
    ) -> Result<Installed, FsError> {
        match fs.stat_path_nofollow(path) {
            Err(FsError::NotFound) => {}
            Err(e) => return Err(e),
            Ok(_) => return Err(FsError::AlreadyExists),
        }
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        let root = Sha256::digest(self.pages).into();
        let bytes = self.size;
        let retained = if let Some(free) = free {
            let file = Arc::new(retained::File::new(self, free));
            let reference = Arc::downgrade(&file);
            fs.install_source(path, bytes, file)?;
            Some(reference)
        } else {
            fs.install_source(path, bytes, Arc::new(self))?;
            None
        };
        let checked = fs.file_source(path).and_then(|source| {
            if source.range_failed() || source.range_len() != Some(bytes) {
                return Err(FsError::InvalidHandle);
            }
            Ok(Installed {
                version: Arc::downgrade(&source),
                retained,
                bytes,
                root,
            })
        });
        if checked.is_err() {
            let _ = fs.remove_path(path);
        }
        checked
    }
}

impl Installed {
    /// Discard inactive or revoked ranges, or release them under memory
    /// pressure. The receipt never keeps the file or its owner alive.
    pub fn collect_retained(&self, now_ms: u64) {
        if let Some(file) = self.retained.as_ref().and_then(Weak::upgrade) {
            file.collect(now_ms);
        }
    }

    /// Match the active file handle and an independently reviewed release
    /// size and digest of the concatenated 4 KiB page hashes.
    pub fn matches(&self, source: &Arc<dyn FileSource>, size: usize, root: &[u8; 32]) -> bool {
        self.bytes == size
            && &self.root == root
            && self.version.ptr_eq(&Arc::downgrade(source))
            && source.range_len() == Some(size)
            && !source.range_failed()
    }
}

#[cfg(test)]
mod tests;
