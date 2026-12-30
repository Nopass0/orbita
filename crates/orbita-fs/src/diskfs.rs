//! OrbitaFS — the from-scratch persistent block filesystem.
//!
//! Layered on any 512-byte sector device (AHCI disk in the kernel, a RAM
//! mock in tests). Layout:
//!
//! ```text
//! sector 0            superblock (magic, geometry, area offsets)
//! sector 1            free-space bitmap (1 bit per data block)
//! sector 2..          inode table (4 inodes per sector, 128 B each)
//! data_start..        data blocks; file blocks chained by an 8-byte
//!                     next pointer stored at the start of each block,
//!                     leaving 504 bytes of payload per block
//! ```
//!
//! The on-disk format is versioned: `ORBFS1`.

pub mod manual_packages;
mod edit;
mod names;
mod read;
mod times;
use crate::memory::HomeAttributes;
pub use read::ScanCounts;
pub mod mirror;
pub mod frozen;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Sector size assumed throughout.
pub const SECTOR: usize = 512;

/// Payload bytes per data block (8-byte forward pointer + payload).
const BLOCK_PAYLOAD: usize = SECTOR - 8;

/// Inodes are 128 bytes; 4 fit per sector.
const INODE_SIZE: usize = 128;
const INODES_PER_SECTOR: usize = SECTOR / INODE_SIZE;

/// Superblock magic: "ORBFS1\0\0".
const MAGIC: [u8; 8] = *b"ORBFS1\0\0";

/// Maximum number of inodes (fills 32 sectors).
/// Число инодов (файлов и каталогов) на томе.
pub const MAX_INODES: usize = 4096;

/// On-disk superblock (sector 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    pub magic: [u8; 8],
    pub version: u32,
    pub total_blocks: u32,
    pub inode_count: u32,
    pub bitmap_sector: u32,
    pub inode_table_sector: u32,
    pub data_start_block: u32,
    pub checksum: u32,
}

/// Inode kind: 0 = file, 1 = directory.
pub const INODE_KIND_FILE: u32 = 0;
pub const INODE_KIND_DIR: u32 = 1;

/// On-disk inode. `parent` is the inode index of the containing
/// directory; the root directory is always inode 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inode {
    /// Optional ordinary mode of a mirrored home file. Legacy entries have
    /// no mode, as do files issued by raw disk writers and package installs.
    pub home_mode: Option<u16>,
    /// Validated optional dates for a mirrored, ordinary home file.
    pub home_times: crate::FileTimes,
    pub valid: u32,
    pub size: u32,
    pub first_block: u32,
    /// Raw legacy name or a tagged extended-name descriptor.
    /// Use the volume directory API for UTF-8 names.
    pub name: [u8; 56],
    pub kind: u32,
    pub parent: u32,
}

impl Inode {
    fn empty() -> Self {
        Self {
            home_mode: None,
            home_times: crate::FileTimes::default(),
            valid: 0,
            size: 0,
            first_block: 0,
            name: [0; 56],
            kind: INODE_KIND_FILE,
            parent: 0,
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == INODE_KIND_DIR
    }

    fn set_name(&mut self, name: &str) {
        debug_assert!(name.len() <= 56);
        self.name = [0; 56];
        for (slot, byte) in self.name.iter_mut().zip(name.as_bytes().iter()) {
            *slot = *byte;
        }
    }

    fn matches_name(&self, name: &str) -> bool {
        let len = name.len();
        len <= self.name.len() && (len == self.name.len() || self.name[len] == 0)
            && &self.name[..len] == name.as_bytes() && !name.contains('\0')
    }

    fn name_text(&self) -> String {
        let len = self.name.iter().position(|&b| b == 0).unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..len]).into_owned()
    }
}

/// Check the full 32-bit LBA range before issuing the first request.
/// Empty transfers are a no-op. Device-specific capacity is checked by
/// the driver or by the bounded partition view.
pub fn transfer_fits(lba: u32, bytes: usize) -> bool {
    bytes.is_multiple_of(SECTOR)
        && (bytes == 0 || bytes / SECTOR - 1 <= (u32::MAX - lba) as usize)
}

/// Inode identity and final name published together after data writes.
struct Destination<'a> {
    home: HomeAttributes,
    slot: usize,
    parent: usize,
    name: &'a str,
}

/// Block-sector device contract. Implemented by the AHCI disk in the
/// kernel and by a RAM array in tests.
pub trait SectorDevice {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool;
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool;

    /// Write complete sectors, allowing DMA devices to combine consecutive blocks.
    /// An error can leave a written prefix. Only unpublished data uses this path.
    fn write_sectors(&mut self, lba: u32, data: &[u8]) -> bool {
        if !transfer_fits(lba, data.len()) {
            return false;
        }
        for (i, sector) in data.as_chunks::<SECTOR>().0.iter().enumerate() {
            if !self.write_sector(lba + i as u32, sector) {
                return false;
            }
        }
        true
    }

    /// Reject a partial sector or wrapped address before touching the buffer.
    /// Drivers with a larger DMA window can override this fallback.
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        if !transfer_fits(lba, out.len()) {
            return false;
        }
        for (i, chunk) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            let mut s = [0u8; SECTOR];
            if !self.read_sector(lba + i as u32, &mut s) {
                return false;
            }
            chunk.copy_from_slice(&s);
        }
        true
    }

    /// Suggested number of consecutive 512-byte sectors for a file scan.
    /// The reader can use smaller transfers and still checks every boundary.
    fn preferred_read_sectors(&self) -> usize {
        128
    }

    /// Read the same sectors as [Self::read_sectors]. A DMA driver may
    /// invoke `work` once during the request, even if the transfer fails.
    /// The caller must tolerate a skipped callback and avoid device access
    /// from it. The default keeps the ordinary synchronous read.
    fn read_sectors_with_work(
        &mut self,
        lba: u32,
        out: &mut [u8],
        _work: &mut dyn FnMut(),
    ) -> bool {
        self.read_sectors(lba, out)
    }
}

/// A mounted OrbitaFS volume.
pub struct OrbitaDiskFs {
    total_blocks: u32,
    data_start_block: u32,
    /// Sector index of the inode table.
    inode_table_sector: u32,
    /// Sector index of the bitmap.
    bitmap_sector: u32,
    inodes: Vec<Inode>,
    names: names::Names,
    // Slot incarnation within this mount, including deletion and reuse.
    versions: Vec<u64>,
    bitmap: Vec<u8>,
    /// Копия битовой карты в том виде, как она лежит на диске: при
    /// сохранении пишутся только изменившиеся секторы.
    bitmap_disk: Vec<u8>,
    // Free data sectors and the next-fit hint; neither changes the on-disk format.
    free_count: u32,
    alloc_cursor: usize,
    pending_install: Option<manual_packages::Install>,
    manual_cache: Option<manual_packages::Cached>,
    mirror: Option<alloc::boxed::Box<mirror::Mirror>>,
}

/// Iterates little-endian bitmap words, masking bits outside `range`.
/// Each item contains the word's absolute bit base and visible free bits.
/// Callers supply a range within the padded bitmap; an empty range yields
/// nothing (including an empty range in the middle of a word).
fn bitmap_words(
    bitmap: &[u8],
    range: core::ops::Range<usize>,
) -> impl Iterator<Item = (usize, u64)> + '_ {
    let first = range.start / 64;
    let last = if range.is_empty() { first } else { range.end.div_ceil(64) };
    (first..last).map(move |index| {
        let offset = index * 8;
        let base = index * 64;
        let lower = range.start.saturating_sub(base);
        let upper = (range.end - base).min(64);
        let raw = u64::from_le_bytes(bitmap[offset..offset + 8].try_into().unwrap());
        let mask = (u64::MAX << lower) & (u64::MAX >> (64 - upper));
        (base, raw & mask)
    })
}

/// Why a mount failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountError {
    NotFormatted,
    IoFailure,
    GeometryInvalid,
}

/// Outcome of reading an entire file from a mounted OrbitaFS volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFileError {
    /// The path is not present in the mounted inode table.
    NotFound,
    /// The path exists, but does not identify a file.
    NotAFile,
    /// The inode's declared size exceeds the requested limit.
    TooLarge,
    /// A sector could not be read or the chain ended before the declared size.
    Incomplete,
}

impl OrbitaDiskFs {
    /// Formats the device: writes superblock, empty bitmap, empty inodes.
    pub fn format<D: SectorDevice>(device: &mut D, total_blocks: u32) -> Result<(), MountError> {
        if total_blocks < 64 {
            return Err(MountError::GeometryInvalid);
        }
        let bitmap_sector = 1u32;
        let bitmap_sectors = bitmap_sectors_for(total_blocks);
        let inode_table_sector = 1 + bitmap_sectors;
        let inode_count = inodes_for(total_blocks);
        let inode_sectors = (inode_count / INODES_PER_SECTOR) as u32;
        let data_start_block = 1 + bitmap_sectors + inode_sectors;

        // Empty bitmap: everything before data_start is used, rest free.
        let mut bitmap = vec![0u8; bitmap_sectors as usize * SECTOR];
        for block in data_start_block..total_blocks {
            set_bit(&mut bitmap, block as usize, true);
        }
        for sector in 0..bitmap_sectors {
            let mut chunk = [0u8; SECTOR];
            chunk.copy_from_slice(
                &bitmap[sector as usize * SECTOR..(sector as usize + 1) * SECTOR],
            );
            if !device.write_sector(bitmap_sector + sector, &chunk) {
                return Err(MountError::IoFailure);
            }
        }

        // Inode table: zeroed, then slot 0 becomes the root directory.
        for index in 0..inode_sectors {
            if !device.write_sector(inode_table_sector + index, &[0u8; SECTOR]) {
                return Err(MountError::IoFailure);
            }
        }
        let mut sector = [0u8; SECTOR];
        let mut root = Inode::empty();
        root.valid = 1;
        root.kind = INODE_KIND_DIR;
        root.set_name("/");
        sector[..INODE_SIZE].copy_from_slice(&encode_inode(&root));
        if !device.write_sector(inode_table_sector, &sector) {
            return Err(MountError::IoFailure);
        }

        let sb = Superblock {
            magic: MAGIC,
            version: 1,
            total_blocks,
            inode_count: inode_count as u32,
            bitmap_sector,
            inode_table_sector,
            data_start_block,
            checksum: 0,
        };
        let mut sector = [0u8; SECTOR];
        encode_superblock(&sb, &mut sector);
        if !device.write_sector(0, &sector) {
            return Err(MountError::IoFailure);
        }
        Ok(())
    }

    /// Mounts a formatted volume on a device of unknown capacity.
    /// Use [Self::mount_for_device] when sector count is available.
    pub fn mount<D: SectorDevice>(device: &mut D) -> Result<Self, MountError> {
        Self::mount_for_device(device, u64::MAX)
    }

    /// Checks an existing volume against its backing device, then reads it.
    /// The sector count is measured in 512-byte blocks. A larger backing
    /// image is allowed. A truncated or inconsistent volume fails closed.
    /// This operation never issues writes, including for a blank device.
    pub fn mount_for_device<D: SectorDevice>(device: &mut D, sectors: u64) -> Result<Self, MountError> {
        let mut sector = [0u8; SECTOR];
        if !device.read_sector(0, &mut sector) {
            return Err(MountError::IoFailure);
        }
        let Some(sb) = decode_superblock(&sector) else {
            return Err(MountError::NotFormatted);
        };
        if sb.magic != MAGIC || sb.version != 1 || sb.total_blocks < 64 {
            return Err(MountError::NotFormatted);
        }

        // Reject impossible offsets before any allocation or bulk transfer.
        // Older images can have smaller, sector-aligned inode tables.
        let bitmap_sectors = bitmap_sectors_for(sb.total_blocks);
        let inode_count = sb.inode_count as usize;
        if u64::from(sb.total_blocks) > sectors
            || sb.bitmap_sector != 1
            || sb.inode_table_sector != 1 + bitmap_sectors
            || !(INODES_PER_SECTOR..=MAX_INODES).contains(&inode_count)
            || !inode_count.is_multiple_of(INODES_PER_SECTOR)
            || sb.data_start_block != sb.inode_table_sector + (inode_count / INODES_PER_SECTOR) as u32
            || sb.data_start_block >= sb.total_blocks
            || sector[36..].iter().any(|&v|v != 0)
        {
            return Err(MountError::GeometryInvalid);
        }
        let bytes = bitmap_sectors as usize * SECTOR;
        let mut bitmap = Vec::new();
        let mut bitmap_disk = Vec::new();
        bitmap.try_reserve_exact(bytes).map_err(|_|MountError::GeometryInvalid)?;
        bitmap_disk.try_reserve_exact(bytes).map_err(|_|MountError::GeometryInvalid)?;
        bitmap.resize(bytes,0);
        if !device.read_sectors(sb.bitmap_sector, &mut bitmap) {
            return Err(MountError::IoFailure);
        }

        // Inode table.
        let mut inodes = Vec::new();
        let mut names = names::Names::default();
        for index in 0..(inode_count / INODES_PER_SECTOR) {
            let mut chunk = [0u8; SECTOR];
            if !device.read_sector(sb.inode_table_sector + index as u32, &mut chunk) {
                return Err(MountError::IoFailure);
            }
            for slot in 0..INODES_PER_SECTOR {
                let bytes =
                    &chunk[slot * INODE_SIZE..(slot + 1) * INODE_SIZE];
                let inode = decode_inode(bytes);
                names.restore(device, (&sb, &bitmap), inodes.len(), &inode, bytes)?;
                inodes.push(inode);
            }
        }

        let root = &inodes[0];
        if root.valid != 1 || !root.is_dir() || root.parent != 0 || !root.matches_name("/")
            || (0..sb.data_start_block as usize).any(|i|bit_set(&bitmap,i))
        {
            return Err(MountError::GeometryInvalid);
        }
        bitmap_disk.extend_from_slice(&bitmap);
        let data = sb.data_start_block as usize..sb.total_blocks as usize;
        let free_count = bitmap_words(&bitmap, data)
            .map(|(_, word)| word.count_ones())
            .sum();
        Ok(Self {
            total_blocks: sb.total_blocks,
            data_start_block: sb.data_start_block,
            inode_table_sector: sb.inode_table_sector,
            bitmap_sector: sb.bitmap_sector,
            versions: vec![0; inodes.len()],
            inodes,
            names,
            free_count,
            alloc_cursor: sb.data_start_block as usize,
            pending_install: None,
            manual_cache: None,
            mirror: None,
            bitmap_disk,
            bitmap,
        })
    }

    /// Lists valid file names.
    pub fn list(&self) -> Vec<String> {
        self.inodes
            .iter()
            .enumerate()
            .filter(|(_, i)| i.valid != 0)
            .map(|(slot, i)| self.names.text(slot, i))
            .collect()
    }

    pub fn file_count(&self) -> usize {
        self.inodes
            .iter()
            .filter(|i| i.valid != 0 && i.kind == INODE_KIND_FILE)
            .count()
    }

    pub fn dir_count(&self) -> usize {
        self.inodes
            .iter()
            .filter(|i| i.valid != 0 && i.kind == INODE_KIND_DIR)
            .count()
    }

    /// Reads a file into a byte vector.
    pub fn read_file<D: SectorDevice>(
        &self,
        device: &mut D,
        name: &str,
    ) -> Option<Vec<u8>> {
        self.read_file_limited(device, name, usize::MAX)
    }

    /// Read a file only if its recorded size is at most `limit` bytes.
    /// Oversized files and directories return `None` before reading data sectors.
    /// If the declared bytes cannot be read in full, returns `None`
    /// rather than treating a shorter prefix as the complete file.
    pub fn read_file_limited<D: SectorDevice>(
        &self,
        device: &mut D,
        name: &str,
        limit: usize,
    ) -> Option<Vec<u8>> {
        self.read_file_checked(device, name, limit).ok()
    }

    /// Read exactly the inode's declared bytes, at most `limit` bytes.
    ///
    /// `device` must back this mounted volume. Resolving `name` uses the
    /// mounted inode table. Only a missing path yields [ReadFileError::NotFound];
    /// a directory, oversize member or incomplete read is different. Missing,
    /// nonfile and oversize checks do not read file data sectors. No partial
    /// bytes are returned and the method does not write to the volume.
    pub fn read_file_checked<D: SectorDevice>(
        &self,
        device: &mut D,
        name: &str,
        limit: usize,
    ) -> Result<Vec<u8>, ReadFileError> {
        let inode = self.find_inode(name).ok_or(ReadFileError::NotFound)?;
        self.read_inode_checked(device, inode, limit)
    }

    fn read_inode_checked<D: SectorDevice>(
        &self, device: &mut D, inode: &Inode, limit: usize,
    ) -> Result<Vec<u8>, ReadFileError> {
        if inode.kind != INODE_KIND_FILE {
            return Err(ReadFileError::NotAFile);
        }
        if inode.size as usize > limit {
            return Err(ReadFileError::TooLarge);
        }
        self.read_chain(device, inode).map_err(|error| match error {
            read::ChainError::Allocation => ReadFileError::TooLarge,
            read::ChainError::Invalid | read::ChainError::Storage => ReadFileError::Incomplete,
        })
    }

    /// Writes a file (creating or replacing; parent directories are
    /// created automatically). For replacement, writes a new chain before
    /// switching the inode, then reclaims the old chain. Needs enough free
    /// space for the new bytes even while the previous file exists. This
    /// ordering is not a journal or a power-loss guarantee.
    pub fn write_file<D: SectorDevice>(
        &mut self,
        device: &mut D,
        path: &str,
        data: &[u8],
    ) -> bool {
        let components = Self::split_path(path);
        let Some(name) = components.last().copied() else {
            return false;
        };
        if name.is_empty() || name.len() > names::LIMIT || name.contains('\0') || u32::try_from(data.len()).is_err() {
            return false;
        }
        let parent = if components.len() == 1 {
            0usize
        } else {
            match self.ensure_dir(device, &components[..components.len() - 1].join("/")) {
                Some(index) => index,
                None => return false,
            }
        };
        if self.pending_install.as_ref().is_some_and(|job| job.owns_entry(parent, name)) {
            return false;
        }
        let (slot, previous) = match self.child_index(parent as u32, name) {
            Some(slot) if self.inodes[slot].kind == INODE_KIND_FILE => (slot, self.inodes[slot]),
            Some(_) => return false,
            None => {
                let Some(slot) = self.inodes.iter().position(|i| i.valid == 0) else {
                    return false;
                };
                (slot, self.inodes[slot])
            }
        };
        let Some(old_chain) = self.read_exact_chain(device, previous) else {
            return false;
        };

        let blocks_needed = data.len().div_ceil(BLOCK_PAYLOAD);
        let chain = match self.alloc_blocks(blocks_needed) {
            Some(chain) if chain.len() == blocks_needed => chain,
            _ => return false,
        };

        let mut index = 0;
        while index < chain.len() {
            let Some(n) = Self::write_run(device, &chain, index, data, 8) else {
                self.free_blocks(&chain);
                return false;
            };
            index += n;
        }
        self.commit_replacement(device, Destination { slot, parent, name, home: HomeAttributes::default() }, data.len(), &chain, &old_chain)
    }

    // Do not coalesce past a non-contiguous allocation or the caller's slice.
    fn write_run<D: SectorDevice>(
        device: &mut D, chain: &[u32], index: usize, data: &[u8], budget: usize,
    ) -> Option<usize> {
        let mut bytes = [0u8; 8 * SECTOR];
        let mut count = 0;
        let first = *chain.get(index)?;
        for i in index..(index + budget.min(8)).min(chain.len()) {
            if first.checked_add(count as u32) != Some(chain[i]) { break; }
            let sector = &mut bytes[count * SECTOR..(count + 1) * SECTOR];
            let next = chain.get(i + 1).copied().unwrap_or(0);
            sector[..8].copy_from_slice(&(next as u64).to_le_bytes());
            let start = i * BLOCK_PAYLOAD;
            let end = (start + BLOCK_PAYLOAD).min(data.len());
            sector[8..8 + (end - start)].copy_from_slice(&data[start..end]);
            count += 1;
        }
        (count != 0 && device.write_sectors(first, &bytes[..count * SECTOR])).then_some(count)
    }

    /// Both paths publish only after every replacement data sector succeeded.
    fn commit_replacement<D: SectorDevice>(
        &mut self, device: &mut D, target: Destination<'_>,
        size: usize, chain: &[u32], old_chain: &[u32],
    ) -> bool {
        let Destination { slot, parent, name, home } = target;
        let mut inode = Inode::empty();
        inode.valid = 1;
        inode.size = size as u32;
        if name.len() <= inode.name.len() {
            inode.home_mode = home.mode;
            inode.home_times = home.times;
        }
        inode.first_block = chain.first().copied().unwrap_or(0);
        inode.kind = INODE_KIND_FILE;
        inode.parent = parent as u32;
        if !self.publish_named(device, slot, inode, name, chain) {
            return false;
        }
        self.free_blocks(old_chain);
        // The file is committed; failure here does not invalidate it.
        let _ = self.flush_bitmap(device);
        true
    }

    /// Follows exactly the expected number of data sectors for an inode.
    ///
    /// Rejects bad bounds, free sectors, truncated chains and loops before
    /// changing the namespace; an empty or previously unused inode is valid.
    fn read_exact_chain<D: SectorDevice>(&self, device: &mut D, inode: Inode) -> Option<Vec<u32>> {
        let length = (inode.size as usize).div_ceil(BLOCK_PAYLOAD);
        if length > (self.total_blocks - self.data_start_block) as usize {
            return None;
        }
        let mut chain = Vec::new();
        chain.try_reserve_exact(length).ok()?;
        let mut block = inode.first_block;
        let mut sector = [0u8; SECTOR];
        for _ in 0..length {
            if block < self.data_start_block || block >= self.total_blocks
                || self.names.has_block(block) || bit_set(&self.bitmap, block as usize)
                || !device.read_sector(block, &mut sector)
            {
                return None;
            }
            chain.push(block);
            block = u32::try_from(u64::from_le_bytes(sector[..8].try_into().ok()?)).ok()?;
        }
        (block == 0).then_some(chain)
    }

    /// Deletes a file, or an empty directory, freeing its blocks.
    pub fn delete_file<D: SectorDevice>(&mut self, device: &mut D, path: &str) -> bool {
        let Some(slot) = self.resolve_index(path) else {
            return false;
        };
        if slot == 0 {
            return false; // root is immutable
        }
        let inode = self.inodes[slot];
        if self.pending_install.as_ref().is_some_and(|job| job.protects(slot, &inode)) {
            return false;
        }
        if inode.kind == INODE_KIND_DIR
            && self.inodes.iter().any(|i| i.valid != 0 && i.parent == slot as u32)
        {
            return false; // directory not empty
        }
        if inode.kind != INODE_KIND_FILE
            && (inode.kind != INODE_KIND_DIR || inode.size != 0 || inode.first_block != 0)
        {
            return false;
        }
        let Some(chain) = self.read_exact_chain(device, inode) else { return false };
        self.unlink_checked(device, slot, &chain).is_some()
    }

    /// Only free a verified chain after the inode was unpublished. None means
    /// publication failed; Some(false) means the reclaim was deferred.
    fn unlink_checked<D: SectorDevice>(&mut self, device: &mut D, slot: usize, chain: &[u32]) -> Option<bool> {
        let previous = self.inodes[slot];
        self.inodes[slot] = Inode::empty();
        if !self.flush_inode(device, slot) {
            self.inodes[slot] = previous;
            return None;
        }
        let overflow = self.names.forget(slot);
        self.free_blocks(chain);
        self.free_blocks(overflow.as_slice());
        if self.flush_bitmap(device) {
            return Some(true);
        }
        // A partial bitmap flush may already be on disk. Quarantine the
        // sectors in this mount rather than returning them to the allocator.
        for &block in chain.iter().chain(overflow.iter()) {
            if bit_set(&self.bitmap, block as usize) {
                set_bit(&mut self.bitmap, block as usize, false);
                self.free_count -= 1;
            }
        }
        Some(false)
    }

    pub fn total_blocks(&self) -> u32 {
        self.total_blocks
    }

    /// Returns the cached number of free data sectors, without I/O.
    pub fn free_blocks_count(&self) -> u32 {
        self.free_count
    }

    // -----------------------------------------------------------------
    // Hierarchical paths: components walked from the root directory
    // (inode 0). "a/b/c.txt" and "/a/b/c.txt" are equivalent.
    // -----------------------------------------------------------------

    fn split_path(path: &str) -> Vec<&str> {
        path.split('/').filter(|c| !c.is_empty()).collect()
    }

    fn child_index(&self, parent: u32, name: &str) -> Option<usize> {
        if parent == 0 && name == "/" {
            return Some(0);
        }
        self.inodes.iter().enumerate().position(|(slot, i)| {
            i.valid != 0 && i.parent == parent && self.names.matches(slot, i, name)
        })
    }

    /// Resolves a path to an inode index.
    fn resolve_index(&self, path: &str) -> Option<usize> {
        let mut current = 0usize;
        for component in path.split('/').filter(|s| !s.is_empty()) {
            if self.inodes[current].kind != INODE_KIND_DIR {
                return None;
            }
            current = self.child_index(current as u32, component)?;
        }
        Some(current)
    }

    fn find_inode(&self, name: &str) -> Option<&Inode> {
        self.resolve_index(name).map(|index| &self.inodes[index])
    }

    /// Whether `path` resolves to a directory.
    pub fn is_dir(&self, path: &str) -> bool {
        self.find_inode(path).is_some_and(Inode::is_dir)
    }

    /// Lists the entry names of a directory.
    pub fn list_dir(&self, path: &str) -> Option<Vec<String>> {
        let index = self.resolve_index(path)?;
        if self.inodes[index].kind != INODE_KIND_DIR {
            return None;
        }
        let parent = index as u32;
        // `enumerate + index != parent` matters for the root directory:
        // the root inode's parent is 0 — its own index — so without the
        // exclusion list_dir("/") would return the root itself and
        // recursive walks would loop until the stack overflows.
        Some(
            self.inodes
                .iter()
                .enumerate()
                .filter(|(i, inode)| *i as u32 != parent && inode.valid != 0 && inode.parent == parent)
                .map(|(slot, inode)| self.names.text(slot, inode))
                .collect(),
        )
    }

    /// Creates a directory (missing parents are created automatically).
    pub fn create_dir<D: SectorDevice>(&mut self, device: &mut D, path: &str) -> bool {
        self.ensure_dir(device, path).is_some()
    }

    /// Walks/creates the directory chain for `path`, returning its inode index.
    fn ensure_dir<D: SectorDevice>(&mut self, device: &mut D, path: &str) -> Option<usize> {
        let mut current = 0usize;
        for component in Self::split_path(path) {
            // An overlong or NUL-containing component would be stored
            // under a different name, bypassing the pending entry check.
            if component.len() > names::LIMIT || component.contains('\0')
                || self.pending_install.as_ref().is_some_and(|job| job.owns_entry(current, component))
            {
                return None;
            }
            match self.child_index(current as u32, component) {
                Some(index) => {
                    if self.inodes[index].kind != INODE_KIND_DIR {
                        return None;
                    }
                    current = index;
                }
                None => {
                    let slot = self.inodes.iter().position(|i| i.valid == 0)?;
                    let mut inode = Inode::empty();
                    inode.valid = 1;
                    inode.kind = INODE_KIND_DIR;
                    inode.parent = current as u32;
                    if !self.publish_named(device, slot, inode, component, &[]) {
                        return None;
                    }
                    current = slot;
                }
            }
        }
        Some(current)
    }

    /// Capacity of the data area in bytes.
    pub fn capacity_bytes(&self) -> u64 {
        (self.total_blocks.saturating_sub(self.data_start_block) as u64) * SECTOR as u64
    }

    /// Free bytes in the data area.
    pub fn free_bytes(&self) -> u64 {
        self.free_blocks_count() as u64 * SECTOR as u64
    }

    /// Used bytes in the data area.
    pub fn used_bytes(&self) -> u64 {
        self.capacity_bytes().saturating_sub(self.free_bytes())
    }

    /// Usage in hundredths of a percent (0..=10000).
    pub fn usage_percent_hundredths(&self) -> u32 {
        let capacity = self.capacity_bytes();
        if capacity == 0 {
            return 0;
        }
        ((self.used_bytes() * 10_000) / capacity) as u32
    }

    /// Allocates `count` free data sectors in next-fit order.
    ///
    /// Returns ordered sector numbers, or `None` without changing the
    /// bitmap if the request cannot fit. An empty allocation is a no-op.
    /// First scans [cursor, end), then [data_start, cursor), including a
    /// split within a bitmap word.
    fn alloc_blocks(&mut self, count: usize) -> Option<Vec<u32>> {
        if count == 0 {
            return Some(Vec::new());
        }
        if count > self.free_count as usize {
            return None;
        }
        let start = self.data_start_block as usize;
        let end = self.total_blocks as usize;
        let cursor = self.alloc_cursor;
        let mut found = Vec::with_capacity(count);
        'search: for (base, mut word) in bitmap_words(&self.bitmap, cursor..end)
            .chain(bitmap_words(&self.bitmap, start..cursor))
        {
            while word != 0 {
                let block = base + word.trailing_zeros() as usize;
                found.push(block as u32);
                word &= word - 1;
                if found.len() == count {
                    break 'search;
                }
            }
        }
        if found.len() != count {
            return None;
        }
        for &sector in &found {
            set_bit(&mut self.bitmap, sector as usize, false);
        }
        self.free_count -= count as u32;
        let last = *found.last()? as usize;
        self.alloc_cursor = if last + 1 < end { last + 1 } else { start };
        Some(found)
    }

    /// Marks the listed data `blocks` free, updating the count once per
    /// sector. Out-of-range entries and already-free sectors are ignored.
    fn free_blocks(&mut self, blocks: &[u32]) {
        for &block in blocks {
            if block >= self.data_start_block
                && block < self.total_blocks
                && !bit_set(&self.bitmap, block as usize)
            {
                set_bit(&mut self.bitmap, block as usize, true);
                self.free_count += 1;
            }
        }
    }

    /// Сохраняет битовую карту: только секторы, отличающиеся от диска.
    ///
    /// На томе 10 ГБ карта — 5120 секторов; раньше она переписывалась
    /// целиком при каждом изменении файла (минуты на загрузке), теперь —
    /// обычно 1–2 сектора.
    fn flush_bitmap<D: SectorDevice>(&mut self, device: &mut D) -> bool {
        let sectors = self.bitmap.len() / SECTOR;
        for index in 0..sectors {
            let range = index * SECTOR..(index + 1) * SECTOR;
            if self.bitmap[range.clone()] == self.bitmap_disk[range.clone()] {
                continue;
            }
            let mut chunk = [0u8; SECTOR];
            chunk.copy_from_slice(&self.bitmap[range.clone()]);
            if !device.write_sector(self.bitmap_sector + index as u32, &chunk) {
                return false;
            }
            self.bitmap_disk[range].copy_from_slice(&chunk);
        }
        true
    }

    fn evict_manual(&mut self, slot: usize) {
        if self.manual_cache.as_ref().is_some_and(|cached| cached.slot == slot) {
            self.manual_cache = None;
        }
    }

    fn flush_inode<D: SectorDevice>(&mut self, device: &mut D, slot: usize) -> bool {
        let sector_index = slot / INODES_PER_SECTOR;
        let offset_in_sector = slot % INODES_PER_SECTOR;
        let mut chunk = [0u8; SECTOR];
        // Read-modify-write to preserve sibling inodes.
        if !device.read_sector(self.inode_table_sector + sector_index as u32, &mut chunk) {
            return false;
        }
        let bytes = self.names.encode(slot, &self.inodes[slot]);
        chunk[offset_in_sector * INODE_SIZE..(offset_in_sector + 1) * INODE_SIZE]
            .copy_from_slice(&bytes);
        if !device.write_sector(self.inode_table_sector + sector_index as u32, &chunk) {
            return false;
        }
        self.evict_manual(slot);
        self.versions[slot] = self.versions[slot].wrapping_add(1);
        true
    }
}

/// Число инодов для тома: 1 на 64 блока, от 128 до [`MAX_INODES`].
///
/// ```
/// assert_eq!(orbita_fs::diskfs::inodes_for(1024), 128);
/// assert_eq!(orbita_fs::diskfs::inodes_for(20_971_520), orbita_fs::diskfs::MAX_INODES);
/// ```
pub fn inodes_for(total_blocks: u32) -> usize {
    let n = (total_blocks as usize / 64).clamp(128, MAX_INODES);
    n / INODES_PER_SECTOR * INODES_PER_SECTOR
}

fn bitmap_sectors_for(total_blocks: u32) -> u32 {
    ((total_blocks as usize).div_ceil(8)).div_ceil(SECTOR) as u32
}

fn bit_set(bitmap: &[u8], index: usize) -> bool {
    bitmap[index / 8] & (1 << (index % 8)) != 0
}

fn set_bit(bitmap: &mut [u8], index: usize, value: bool) {
    if value {
        bitmap[index / 8] |= 1 << (index % 8);
    } else {
        bitmap[index / 8] &= !(1 << (index % 8));
    }
}

fn encode_superblock(sb: &Superblock, out: &mut [u8; SECTOR]) {
    out.fill(0);
    out[..8].copy_from_slice(&sb.magic);
    out[8..12].copy_from_slice(&sb.version.to_le_bytes());
    out[12..16].copy_from_slice(&sb.total_blocks.to_le_bytes());
    out[16..20].copy_from_slice(&sb.inode_count.to_le_bytes());
    out[20..24].copy_from_slice(&sb.bitmap_sector.to_le_bytes());
    out[24..28].copy_from_slice(&sb.inode_table_sector.to_le_bytes());
    out[28..32].copy_from_slice(&sb.data_start_block.to_le_bytes());
    let checksum = out[..32]
        .iter()
        .fold(0u32, |acc, byte| acc.wrapping_add(*byte as u32));
    out[32..36].copy_from_slice(&checksum.to_le_bytes());
}

fn decode_superblock(sector: &[u8; SECTOR]) -> Option<Superblock> {
    let checksum = sector[..32]
        .iter()
        .fold(0u32, |acc, byte| acc.wrapping_add(*byte as u32));
    let stored = u32::from_le_bytes(sector[32..36].try_into().ok()?);
    if checksum != stored {
        return None;
    }
    Some(Superblock {
        magic: sector[..8].try_into().ok()?,
        version: u32::from_le_bytes(sector[8..12].try_into().ok()?),
        total_blocks: u32::from_le_bytes(sector[12..16].try_into().ok()?),
        inode_count: u32::from_le_bytes(sector[16..20].try_into().ok()?),
        bitmap_sector: u32::from_le_bytes(sector[20..24].try_into().ok()?),
        inode_table_sector: u32::from_le_bytes(sector[24..28].try_into().ok()?),
        data_start_block: u32::from_le_bytes(sector[28..32].try_into().ok()?),
        checksum,
    })
}

fn encode_inode(inode: &Inode) -> [u8; INODE_SIZE] {
    let mut out = [0u8; INODE_SIZE];
    out[..4].copy_from_slice(&inode.valid.to_le_bytes());
    out[4..8].copy_from_slice(&inode.size.to_le_bytes());
    out[8..12].copy_from_slice(&inode.first_block.to_le_bytes());
    out[12..68].copy_from_slice(&inode.name);
    out[68..72].copy_from_slice(&inode.kind.to_le_bytes());
    out[72..76].copy_from_slice(&inode.parent.to_le_bytes());
    if let Some(mode) = inode.home_mode
        && inode.valid == 1 && inode.kind == INODE_KIND_FILE
        && inode.name[0] != 0xff && mode <= 0o777
    {
        // Short names leave these bytes free. Older kernels ignore them.
        // Extended names own the entire tail, including arbitrary UTF-8.
        times::encode_with_mode(inode, &mut out);
        out[76..84].copy_from_slice(b"ORBMODE1");
        out[84..86].copy_from_slice(&mode.to_le_bytes());
        out[86..88].copy_from_slice(&(!mode).to_le_bytes());
        let check = crate::portable::crc32(&out[..88]);
        out[88..92].copy_from_slice(&check.to_le_bytes());
    } else {
        times::encode(inode, &mut out);
    }
    out
}

fn decode_inode(bytes: &[u8]) -> Inode {
    let home_mode = if bytes[12] != 0xff && bytes[76..84] == *b"ORBMODE1"
        && bytes[..4] == 1u32.to_le_bytes() && bytes[68..72] == INODE_KIND_FILE.to_le_bytes()
    {
        let mode = u16::from_le_bytes([bytes[84], bytes[85]]);
        (mode <= 0o777 && bytes[86..88] == (!mode).to_le_bytes()
            && bytes[88..92] == crate::portable::crc32(&bytes[..88]).to_le_bytes()
            && bytes[92..].iter().all(|&b| b == 0)).then_some(mode)
    } else {
        None
    };
    let mut name = bytes[12..68].try_into().unwrap_or([0; 56]);
    let home_times = if home_mode.is_some() {
        times::decode_with_mode(bytes, &mut name)
    } else {
        times::decode(bytes)
    }.unwrap_or_default();
    let home_mode = home_mode.or_else(|| times::suspect_mode(bytes).then_some(0));
    Inode {
        home_mode,
        home_times,
        valid: u32::from_le_bytes(bytes[..4].try_into().unwrap_or([0; 4])),
        size: u32::from_le_bytes(bytes[4..8].try_into().unwrap_or([0; 4])),
        first_block: u32::from_le_bytes(bytes[8..12].try_into().unwrap_or([0; 4])),
        name,
        kind: u32::from_le_bytes(bytes[68..72].try_into().unwrap_or([0; 4])),
        parent: u32::from_le_bytes(bytes[72..76].try_into().unwrap_or([0; 4])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    mod name_tests { include!("diskfs/name_tests.rs"); }

    /// RAM-backed sector device.
    struct RamDisk {
        sectors: Vec<[u8; SECTOR]>,
        fails: bool,
        fail_on_write: Option<u32>,
        read_attempts: usize,
    }

    impl RamDisk {
        fn new(sectors: u32) -> Self {
            Self {
                sectors: vec![[0u8; SECTOR]; sectors as usize],
                fails: false,
                fail_on_write: None,
                read_attempts: 0,
            }
        }
    }

    impl SectorDevice for RamDisk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            self.read_attempts += 1;
            match self.sectors.get(lba as usize) {
                Some(sector) if !self.fails => {
                    out.copy_from_slice(sector);
                    true
                }
                _ => false,
            }
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            match self.sectors.get_mut(lba as usize) {
                Some(sector) if !self.fails && self.fail_on_write != Some(lba) => {
                    *sector = *data;
                    true
                }
                _ => false,
            }
        }
    }

    #[test]
    fn synchronous_reads_can_skip_work_without_changing_io_or_bounds() {
        let mut disk = RamDisk::new(2);
        disk.sectors[1].fill(0x71);
        let mut bytes = [0; 2 * SECTOR];
        let mut unexpected = || panic!("synchronous device ran work");
        assert!(!disk.read_sectors_with_work(u32::MAX, &mut bytes, &mut unexpected));
        assert_eq!(disk.read_attempts, 0);
        assert!(disk.read_sectors_with_work(0, &mut bytes, &mut unexpected));
        assert_eq!(&bytes[SECTOR..], &[0x71; SECTOR]);
        assert_eq!(disk.read_attempts, 2);
        disk.fails = true;
        assert!(!disk.read_sectors_with_work(0, &mut bytes, &mut unexpected));
        assert_eq!(disk.read_attempts, 3);
    }

    #[test]
    fn multi_sector_io_preflights_the_whole_address_and_size() {
        struct Count(usize);
        impl SectorDevice for Count {
            fn read_sector(&mut self, _: u32, out: &mut [u8; SECTOR]) -> bool {
                self.0 += 1;
                out.fill(1);
                true
            }
            fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
                self.0 += 1;
                true
            }
        }
        let mut io = Count(0);
        let mut data = [42; 2 * SECTOR];
        for (lba, len) in [(0, 1), (12, SECTOR + 1), (u32::MAX, 2 * SECTOR)] {
            assert!(!io.read_sectors(lba, &mut data[..len]));
            assert!(!io.write_sectors(lba, &data[..len]));
        }
        assert!(io.read_sectors(u32::MAX, &mut []));
        assert!(io.write_sectors(u32::MAX, &[]));
        assert_eq!(io.0, 0);
        assert!(data.iter().all(|&b| b == 42));
        assert!(io.read_sectors(u32::MAX - 1, &mut data));
        assert_eq!(io.0, 2);
        assert!(data.iter().all(|&b| b == 1));
        assert!(io.write_sectors(u32::MAX, &data[..SECTOR]));
        assert_eq!(io.0, 3);
    }

    #[test]
    fn bounded_reads_accept_exact_size_and_reject_larger_or_nonfiles() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "/config/prefs", b"12345678"));
        assert_eq!(fs.read_file_limited(&mut disk, "/config/prefs", 8).as_deref(), Some(&b"12345678"[..]));
        assert_eq!(fs.read_file_limited(&mut disk, "/config/prefs", 7), None);
        assert_eq!(fs.read_file_limited(&mut disk, "/config", 8), None);
        assert_eq!(fs.read_file_limited(&mut disk, "/config/missing", 8), None);
    }

    #[test]
    fn checked_read_distinguishes_absence_and_rejects_oversize_before_data_reads() {
        use ReadFileError::{Incomplete, NotAFile, NotFound, TooLarge};
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let bytes = [0x4a; BLOCK_PAYLOAD + 20];
        assert!(fs.write_file(&mut disk, "/config/prefs", &bytes));
        let before = disk.read_attempts;
        assert_eq!(fs.read_file_checked(&mut disk, "/config/missing", bytes.len()), Err(NotFound));
        assert_eq!(fs.read_file_checked(&mut disk, "/config", bytes.len()), Err(NotAFile));
        assert_eq!(fs.read_file_checked(&mut disk, "/config/prefs", bytes.len() - 1), Err(TooLarge));
        assert_eq!(disk.read_attempts, before);
        assert_eq!(fs.read_file_checked(&mut disk, "/config/prefs", bytes.len()).unwrap(), bytes);
        assert_eq!(disk.read_attempts - before, 2);

        disk.fails = true;
        assert_eq!(fs.read_file_checked(&mut disk, "/config/prefs", bytes.len()), Err(Incomplete));
        disk.fails = false;
        let first = fs.find_inode("/config/prefs").unwrap().first_block as usize;
        disk.sectors[first][..8].fill(0); // The second sector is no longer linked.
        assert_eq!(fs.read_file_checked(&mut disk, "/config/prefs", bytes.len()), Err(Incomplete));
        assert_eq!(fs.read_file_limited(&mut disk, "/config/prefs", bytes.len()), None);
    }

    #[test]
    fn replacing_a_file_on_a_full_volume_keeps_the_old_contents() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "/report", b"old"));
        let fill = vec![4; fs.free_blocks_count() as usize * BLOCK_PAYLOAD];
        assert!(fs.write_file(&mut disk, "/fill", &fill));
        assert!(!fs.write_file(&mut disk, "/report", b"new"));
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.read_file(&mut disk, "/report").unwrap(), b"old");
        assert!(fs.delete_file(&mut disk, "/fill"));
        assert!(fs.write_file(&mut disk, "/report", b"new, longer than before"));
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.read_file(&mut disk, "/report").unwrap(), b"new, longer than before");
    }

    #[test]
    fn failed_data_or_inode_write_does_not_replace_contents() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "/report", b"old bytes"));
        let slot = fs.resolve_index("/report").unwrap();
        let inode_lba = fs.inode_table_sector + (slot / INODES_PER_SECTOR) as u32;
        let available = fs.free_blocks_count();
        disk.fail_on_write = Some(fs.alloc_cursor as u32);
        assert!(!fs.write_file(&mut disk, "/report", b"new bytes"));
        assert_eq!(fs.free_blocks_count(), available);

        disk.fail_on_write = Some(inode_lba);
        assert!(!fs.write_file(&mut disk, "/report", b"new bytes"));
        assert_eq!(fs.free_blocks_count(), available - 1); // quarantine uncertain branch
        disk.fail_on_write = None;
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.read_file(&mut disk, "/report").unwrap(), b"old bytes");
    }

    #[test]
    fn format_mount_roundtrip() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.total_blocks(), 1024);
        assert_eq!(fs.file_count(), 0);
    }


    #[test]
    fn directories_nested_lifecycle() {
        let mut disk = RamDisk::new(2048);
        OrbitaDiskFs::format(&mut disk, 2048).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "/etc/net/wifi.cfg", b"ssid=orbita"));
        assert!(fs.write_file(&mut disk, "/etc/net/eth.cfg", b"dhcp"));
        assert!(fs.write_file(&mut disk, "/home/user/notes/todo.txt", b"build os"));
        // Directories auto-created, visible in listings.
        let root = fs.list_dir("/").unwrap();
        assert!(root.contains(&String::from("etc")) && root.contains(&String::from("home")));
        let net = fs.list_dir("/etc/net").unwrap();
        assert_eq!(net.len(), 2);
        assert_eq!(fs.file_count(), 3);
        assert!(fs.dir_count() >= 4); // root + etc + net + home + user
        // Remount: hierarchy survives.
        drop(fs);
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.read_file(&mut disk, "/etc/net/wifi.cfg").unwrap(), b"ssid=orbita".to_vec());
        assert_eq!(fs.list_dir("/home/user").unwrap()[0], "notes");
    }

    #[test]
    fn delete_rules_for_dirs() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        fs.write_file(&mut disk, "docs/a.txt", b"x");
        assert!(!fs.delete_file(&mut disk, "docs"), "non-empty dir must stay");
        assert!(fs.delete_file(&mut disk, "docs/a.txt"));
        assert!(fs.delete_file(&mut disk, "docs"), "empty dir removable");
        assert!(!fs.delete_file(&mut disk, "/"), "root immutable");
        // File cannot replace a directory.
        fs.create_dir(&mut disk, "cfg");
        assert!(!fs.write_file(&mut disk, "cfg", b"not allowed"));
    }

    #[test]
    fn capacity_and_usage_api() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let capacity = fs.capacity_bytes();
        assert!(capacity > 0);
        assert_eq!(fs.used_bytes(), 0);
        fs.write_file(&mut disk, "/big.bin", &[7u8; 2000]);
        let used = fs.used_bytes();
        assert!(used >= 2000 && used < capacity);
        assert!(fs.usage_percent_hundredths() > 0);
        assert_eq!(fs.free_bytes() + fs.used_bytes(), fs.capacity_bytes());
    }

    #[test]
    fn root_listing_excludes_itself_and_dirs_not_readable() {
        let mut disk = RamDisk::new(128);
        OrbitaDiskFs::format(&mut disk, 128).expect("format");
        let mut fs = OrbitaDiskFs::mount(&mut disk).expect("mount");

        let root = fs.list_dir("/").expect("root listing");
        assert!(
            !root.iter().any(|name| name.contains('/') || name.is_empty()),
            "root must not list itself or garbage: {root:?}"
        );
        assert!(fs.read_file(&mut disk, "/").is_none(), "directories are not readable as files");

        assert!(fs.write_file(&mut disk, "/bin/tool", b"payload"));
        let bin = fs.list_dir("/bin").expect("bin listing");
        assert_eq!(bin, vec![String::from("tool")]);
        assert!(fs.is_dir("/bin"));
        assert!(!fs.is_dir("/bin/tool"));
    }

    #[test]
    fn boot_rejects_unknown_truncated_or_invalid_media_before_writing() {
        let mut disk = RamDisk::new(1024);
        disk.sectors[0][510..].copy_from_slice(&[0x55,0xaa]);
        disk.sectors[1][0..8].copy_from_slice(b"EFI PART");
        let old = disk.sectors.clone();
        assert_eq!(OrbitaDiskFs::mount_for_device(&mut disk,1024).err(),Some(MountError::NotFormatted));
        disk.fails = true;
        assert_eq!(OrbitaDiskFs::mount_for_device(&mut disk,1024).err(),Some(MountError::IoFailure));
        assert_eq!(disk.sectors,old);
        disk.fails = false;
        OrbitaDiskFs::format(&mut disk,1024).unwrap();
        let original = disk.sectors.clone();
        let good = decode_superblock(&original[0]).unwrap();
        for (mutated,capacity) in [
            (good,1023),
            (Superblock{total_blocks:u32::MAX,..good},1024),
            (Superblock{bitmap_sector:0,..good},1024),
            (Superblock{inode_table_sector:u32::MAX,..good},1024),
            (Superblock{inode_count:3,..good},1024),
            (Superblock{data_start_block:1,..good},1024),
        ] {
            disk.read_attempts = 0;
            encode_superblock(&mutated,&mut disk.sectors[0]);
            let old = disk.sectors.clone();
            assert_eq!(OrbitaDiskFs::mount_for_device(&mut disk,capacity).err(),Some(MountError::GeometryInvalid));
            assert_eq!(disk.read_attempts,1);
            assert_eq!(disk.sectors,old);
        }
        for (sector,byte) in [(0,510),(1,0),(good.inode_table_sector as usize,0)] {
            disk.sectors.clone_from(&original);
            disk.sectors[sector][byte] ^= 1;
            let old = disk.sectors.clone();
            assert_eq!(OrbitaDiskFs::mount_for_device(&mut disk,1024).err(),Some(MountError::GeometryInvalid));
            assert_eq!(disk.sectors,old);
        }
    }

    #[test]
    fn mount_unformatted_fails() {
        let mut disk = RamDisk::new(1024);
        assert_eq!(OrbitaDiskFs::mount(&mut disk).err(), Some(MountError::NotFormatted));
    }

    #[test]
    fn write_read_persist_across_remount() {
        let mut disk = RamDisk::new(2048);
        OrbitaDiskFs::format(&mut disk, 2048).unwrap();

        {
            let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
            assert!(fs.write_file(&mut disk, "/boot/marker.txt", b"orbita boot #1"));
            assert!(fs.write_file(&mut disk, "/etc/note.md", &[0xA5u8; 2000])); // multi-block
        }
        // Remount = fresh in-memory state from disk.
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.file_count(), 2);
        assert_eq!(
            fs.read_file(&mut disk, "/boot/marker.txt").unwrap(),
            b"orbita boot #1".to_vec()
        );
        let big = fs.read_file(&mut disk, "/etc/note.md").unwrap();
        assert_eq!(big.len(), 2000);
        assert!(big.iter().all(|&b| b == 0xA5));
    }

    #[test]
    fn delete_frees_blocks() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let free_before = fs.free_blocks_count();
        assert!(fs.write_file(&mut disk, "a.bin", &[1u8; 4000]));
        assert!(fs.free_blocks_count() < free_before);
        assert!(fs.delete_file(&mut disk, "a.bin"));
        assert_eq!(fs.free_blocks_count(), free_before);
        assert!(fs.read_file(&mut disk, "a.bin").is_none());
    }

    #[test]
    fn replace_file_reuses_slot() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "cfg", b"v1"));
        assert!(fs.write_file(&mut disk, "cfg", b"version-two-longer"));
        assert_eq!(fs.file_count(), 1);
        assert_eq!(
            fs.read_file(&mut disk, "cfg").unwrap(),
            b"version-two-longer".to_vec()
        );
    }

    #[test]
    fn io_failure_reported() {
        let mut disk = RamDisk::new(1024);
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        disk.fails = true;
        assert_eq!(OrbitaDiskFs::mount(&mut disk).err(), Some(MountError::IoFailure));
    }
    #[test]
    fn failed_data_write_returns_allocated_sectors() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let free = fs.free_blocks_count();
        disk.fails = true;
        assert!(!fs.write_file(&mut disk, "failed", &[0; 2000]));
        assert_eq!(fs.free_blocks_count(), free);
        disk.fails = false;
        assert!(fs.write_file(&mut disk, "retry", b"ok"));
    }

    #[test]
    fn allocation_wraps_to_the_prefix_of_the_starting_word() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let before = fs.free_blocks_count();
        let first = fs.alloc_blocks(2).unwrap();
        assert_eq!(first[0] as usize / 64, fs.alloc_cursor / 64);
        fs.free_blocks(&[first[0], first[0]]);
        assert_eq!(fs.free_blocks_count(), before - 1);
        let available = fs.free_blocks_count() as usize;
        let all = fs.alloc_blocks(available).unwrap();
        assert_eq!(all.last(), Some(&first[0]));
        assert_eq!(fs.free_blocks_count(), 0);
        assert!(fs.alloc_blocks(1).is_none());
        assert!(fs.alloc_blocks(0).unwrap().is_empty());
    }

    #[test]
    fn writes_empty_files_and_counts_free_sectors_after_remount() {
        let mut disk = RamDisk::new(512);
        OrbitaDiskFs::format(&mut disk, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        let before = fs.free_blocks_count();
        assert!(fs.write_file(&mut disk, "empty", b""));
        assert_eq!(fs.free_blocks_count(), before);
        assert!(fs.write_file(&mut disk, "large", &[0x5a; 2000]));
        assert_eq!(fs.free_blocks_count(), before - 4);
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.free_blocks_count(), before - 4);
        assert_eq!(fs.read_file(&mut disk, "empty").unwrap().len(), 0);
        assert_eq!(fs.read_file(&mut disk, "large").unwrap(), &[0x5a; 2000]);
        assert!(fs.delete_file(&mut disk, "large"));
        assert_eq!(fs.free_blocks_count(), before);
    }
}
