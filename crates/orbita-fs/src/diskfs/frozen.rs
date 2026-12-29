//! Lazy files on an exclusively owned, immutable ORBFS1 volume.
//!
//! Directory discovery never installs a writer. The first range request
//! checks the entire linked chain without allocating a file-sized buffer.
//! Subsequent ranges use only the sectors that contain requested bytes.
use super::{
    BLOCK_PAYLOAD, INODE_KIND_FILE, Inode, OrbitaDiskFs, ReadFileError, SECTOR, SectorDevice,
    mirror::MirrorReport, read::ChainError,
};
use crate::{
    FileSource, FsError, MemoryVolume, VolumeInspector,
    fat::frozen::{Owner, ReadPartition},
};
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};
use spin::Once;

/// A read-only OrbitaFS volume tied to one verified device generation.
/// The driver must enforce the full [ReadPartition] contract. Do not pass
/// a writable disk or an attachment that may change without notification.
pub struct FrozenOrbitaFs<D> {
    disk: Arc<Owner<D>>,
    fs: Arc<OrbitaDiskFs>,
}

impl<D: ReadPartition + 'static> FrozenOrbitaFs<D> {
    /// Freeze this attachment before reading the superblock or allocation map.
    pub fn mount(device: D) -> Result<Self, FsError> {
        let disk = Owner::freeze(device)?;
        let fs = disk.inspect(|view| {
            OrbitaDiskFs::mount_for_device(view, u64::from(disk.sectors()))
                .map_err(|_| FsError::Corrupted)
        })?;
        Ok(Self {
            disk,
            fs: Arc::new(fs),
        })
    }

    /// Capacity used to size a separate writable RAM workspace.
    pub fn capacity_bytes(&self) -> u64 {
        self.fs.capacity_bytes()
    }

    /// Import the visible tree into a RAM workspace. Files at or above
    /// `threshold` keep their on-disk version until replaced in RAM.
    /// The saved count includes deferred entries whose contents have yet to
    /// be checked. No deletion receipts or write-back jobs are created.
    pub fn restore(
        &self,
        ram: &mut MemoryVolume,
        roots: &[&str],
        include: fn(&str) -> bool,
        threshold: usize,
    ) -> MirrorReport {
        if !self.disk.live() || ram.has_home_view() {
            return MirrorReport {
                failed: 1,
                ..MirrorReport::default()
            };
        }
        self.fs.restore_tree(
            ram,
            roots,
            include,
            None,
            |ram, parent, name, inode, mode| {
                let size = inode.size as usize;
                if inode.kind != INODE_KIND_FILE || !self.disk.live() {
                    return None;
                }
                if size == 0 || size < threshold {
                    let limit = ram.space_stats().free_bytes().min(usize::MAX as u64) as usize;
                    let bytes = self
                        .disk
                        .inspect(|d| {
                            self.fs
                                .read_inode_checked(d, inode, limit)
                                .map_err(|_| FsError::Corrupted)
                        })
                        .ok()?;
                    return ram.mirror_file(parent, name, bytes.into(), mode).ok();
                }
                if !self.fs.valid_first(inode) {
                    return None;
                }
                let file = Arc::new(FrozenFile {
                    disk: self.disk.clone(),
                    fs: self.fs.clone(),
                    inode: *inode,
                    map: Once::new(),
                    invalid: AtomicBool::new(false),
                });
                ram.mirror_source(parent, name, size, file, mode).ok()
            },
        )
    }

    /// Read a bounded system record outside the user-visible tree.
    pub fn read_file_checked(&self, path: &str, limit: usize) -> Result<Vec<u8>, ReadFileError> {
        self.disk
            .inspect(|d| Ok(self.fs.read_file_checked(d, path, limit)))
            .map_err(|_| ReadFileError::Incomplete)?
    }

    /// Stop all subsequent reads, including hits on live checked handles.
    pub fn retire(&self) {
        self.disk.retire();
    }
}

impl OrbitaDiskFs {
    // Only reject conditions already knowable from the directory and
    // bitmap. The first consumer checks every link and the terminator.
    fn valid_first(&self, inode: &Inode) -> bool {
        let block = inode.first_block;
        (inode.size as usize).div_ceil(BLOCK_PAYLOAD)
            <= (self.total_blocks - self.data_start_block) as usize
            && block >= self.data_start_block
            && block < self.total_blocks
            && !self.names.has_block(block)
            && !super::bit_set(&self.bitmap, block as usize)
    }
}

struct FrozenFile<D> {
    disk: Arc<Owner<D>>,
    fs: Arc<OrbitaDiskFs>,
    inode: Inode,
    map: Once<Vec<u32>>,
    invalid: AtomicBool,
}

fn error(e: ChainError) -> FsError {
    match e {
        ChainError::Invalid => FsError::Corrupted,
        ChainError::Storage => FsError::InvalidHandle,
        ChainError::Allocation => FsError::NoSpace,
    }
}

impl<D: ReadPartition> FileSource for FrozenFile<D> {
    fn range_len(&self) -> Option<usize> {
        Some(self.inode.size as usize)
    }

    fn range_failed(&self) -> bool {
        self.invalid.load(Ordering::Acquire) || !self.disk.live()
    }

    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        if self.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        let result = self
            .disk
            .inspect(|d| self.fs.read_chain(d, &self.inode).map_err(error));
        if matches!(result, Err(FsError::Corrupted)) {
            self.invalid.store(true, Ordering::Release);
        }
        result.map(Arc::new)
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if offset
            .checked_add(out.len())
            .is_none_or(|end| end > self.inode.size as usize)
        {
            return Err(FsError::Corrupted);
        }
        if self.range_failed() {
            out.fill(0);
            return Err(FsError::InvalidHandle);
        }
        if out.is_empty() {
            return Ok(0);
        }
        // Never hold an initialization lock over device access. The owner
        // excludes competing reads and retires the attachment on I/O loss.
        let result = self.disk.inspect(|d| {
            if let Some(map) = self.map.get() {
                return copy_range(d, map, offset, out);
            }
            let map = self
                .fs
                .index_range(d, &self.inode, offset, out)
                .map_err(error)?;
            self.map.call_once(|| map);
            Ok(())
        });
        if let Err(e) = result {
            if e == FsError::Corrupted {
                self.invalid.store(true, Ordering::Release);
            }
            out.fill(0);
            return Err(e);
        }
        Ok(out.len())
    }
}

fn copy_range(
    disk: &mut impl SectorDevice,
    map: &[u32],
    offset: usize,
    mut out: &mut [u8],
) -> Result<(), FsError> {
    const RUN: usize = 128;
    let mut sector = [0u8; SECTOR];
    let mut scratch = Vec::new();
    let mut skip = offset % BLOCK_PAYLOAD;
    let mut index = offset / BLOCK_PAYLOAD;
    let bytes = (skip + out.len()).div_ceil(BLOCK_PAYLOAD).min(RUN) * SECTOR;
    let buf = if bytes > SECTOR && scratch.try_reserve_exact(bytes).is_ok() {
        scratch.resize(bytes, 0);
        &mut scratch[..]
    } else {
        &mut sector[..]
    };
    while !out.is_empty() {
        let first = *map.get(index).ok_or(FsError::Corrupted)?;
        let max = (skip + out.len())
            .div_ceil(BLOCK_PAYLOAD)
            .min(buf.len() / SECTOR);
        let mut run = 1;
        while run < max
            && first
                .checked_add(run as u32)
                .is_some_and(|next| map.get(index + run) == Some(&next))
        {
            run += 1;
        }
        let chunk = &mut buf[..run * SECTOR];
        if !disk.read_sectors(first, chunk) {
            return Err(FsError::InvalidHandle);
        }
        for block in chunk.as_chunks::<SECTOR>().0 {
            index += 1;
            let next = u64::from_le_bytes(block[..8].try_into().unwrap());
            if next != u64::from(map.get(index).copied().unwrap_or(0)) {
                return Err(FsError::Corrupted);
            }
            let count = out.len().min(BLOCK_PAYLOAD - skip);
            out[..count].copy_from_slice(&block[8 + skip..8 + skip + count]);
            out = &mut out[count..];
            skip = 0;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
