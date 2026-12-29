//! Authenticate the final allocation as FAT completes each part. The
//! observer and bytes never leave this module before verification.
use super::{Arc, DesktopSystem, Digest, Sha256, VOLUME_BYTES, VOLUME_SHA256, Vec};
use alloc::sync::Weak;
use orbita_fs::{FsError, fat::{FatDirEntry, FatVolume}};
use spin::{Mutex, Once};

const PATH: &str = "/system/desktop.tar";

// A weak allocation identity is sufficient for Arc<Vec<u8>>. get_mut
// cannot edit a witnessed allocation, and make_mut detaches or copies it.
// Never retain the archive or hold this lock during hashing or device I/O.
static VERIFIED: Mutex<Weak<Vec<u8>>> = Mutex::new(Weak::new());

pub(super) fn verified(volume: &Arc<Vec<u8>>) -> bool {
    VERIFIED.try_lock().and_then(|slot| slot.upgrade())
        .is_some_and(|live| Arc::ptr_eq(&live, volume))
}

impl DesktopSystem {
    /// True only when this admission reused the exact verified allocation.
    pub fn reused_transfer(&self) -> bool {
        self.reused_transfer
    }
}

/// A complete FAT transfer awaiting authentication. It has no accessor
/// for unverified bytes and cannot be built from a caller-supplied digest.
pub struct DesktopTransfer {
    bytes: Vec<u8>,
    check: Observer,
}

#[derive(Default)]
struct Observer {
    base: Option<usize>,
    observed: usize,
    active: usize,
    failed: bool,
    digest: Sha256,
}

impl Observer {
    fn visit(&mut self, part: &[u8], active: bool) {
        // FAT reserves the whole destination before the first command.
        // The next command may run concurrently with this callback, but
        // only into a disjoint suffix. No allocation or I/O is allowed here.
        let address = part.as_ptr().addr();
        let base = *self.base.get_or_insert(address);
        if self.failed || part.is_empty() || part.len() > VOLUME_BYTES - self.observed
            || base.checked_add(self.observed) != Some(address)
        {
            self.failed = true;
            return;
        }
        self.digest.update(part);
        self.observed += part.len();
        if active {
            self.active += part.len();
        }
    }

    fn complete(&self, bytes: &[u8]) -> bool {
        !self.failed && bytes.len() == VOLUME_BYTES && self.observed == bytes.len()
            && self.base == Some(bytes.as_ptr().addr())
    }
}

impl DesktopTransfer {
    /// Reopen only the original system archive through the checked FAT
    /// reader. A device without a work callback is observed synchronously.
    pub fn read(fat: &mut FatVolume<'_>, entry: &FatDirEntry) -> Result<Self, FsError> {
        if entry.is_dir || !entry.name.eq_ignore_ascii_case("desktop.tar")
            || entry.size as usize != VOLUME_BYTES
        {
            return Err(FsError::Corrupted);
        }
        let mut check = Observer::default();
        let bytes = fat.read_file_matching_observed(PATH, entry, &mut |part, active| {
            check.visit(part, active);
        }).map_err(|_| FsError::Corrupted)?;
        if !check.complete(&bytes) {
            return Err(FsError::Corrupted);
        }
        Ok(Self { bytes, check })
    }

    /// Count completed bytes observed during the following device request.
    pub fn callback_bytes(&self) -> usize {
        self.check.active
    }

    /// Require both the compiled system pin and the original package's
    /// consistency check. Publish a weak identity only after both succeed.
    pub fn finish(self, pinned: &Once<[u8; 32]>) -> Result<Arc<Vec<u8>>, FsError> {
        let digest: [u8; 32] = self.check.digest.finalize().into();
        if digest != VOLUME_SHA256 || *pinned.call_once(|| digest) != digest {
            return Err(FsError::Corrupted);
        }
        let volume = Arc::new(self.bytes);
        if let Some(mut slot) = VERIFIED.try_lock() {
            *slot = Arc::downgrade(&volume);
        }
        Ok(volume)
    }
}

#[cfg(test)]
mod tests;
