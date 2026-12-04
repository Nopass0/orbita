//! Read-only metadata checks for ORBFS1 images.

use super::{
    BLOCK_PAYLOAD, INODE_KIND_DIR, INODE_KIND_FILE, INODE_SIZE, INODES_PER_SECTOR, MAGIC,
    MAX_INODES, SECTOR, SectorDevice, bit_set, bitmap_sectors_for, decode_inode, decode_superblock,
};
use alloc::{collections::BTreeSet, vec::Vec};
use core::{fmt, str};

/// Geometry and counts read from a checked ORBFS1 image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    /// Version recorded in the superblock.
    pub version: u32,
    /// Number of sectors described by the filesystem.
    pub total_sectors: u32,
    /// Number of available data sectors recorded in the bitmap.
    pub free_sectors: u32,
    /// Number of live regular files.
    pub files: usize,
    /// Number of live directories, including the root.
    pub directories: usize,
}

/// Reason an ORBFS1 image's metadata could not be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectError {
    /// A required sector could not be read.
    Read(u32),
    /// The superblock checksum is invalid.
    Checksum,
    /// The superblock version is unsupported.
    Version(u32),
    /// Geometry exceeds the device or describes overlapping/invalid regions.
    Geometry,
    /// The bitmap marks reserved sectors as free.
    Bitmap,
    /// Insufficient memory for the bitmap.
    Memory,
    /// A live inode has invalid metadata or belongs to a directory cycle.
    Inode(usize),
}

impl fmt::Display for InspectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(lba) => write!(f, "unable to read sector {lba}"),
            Self::Checksum => f.write_str("invalid superblock checksum"),
            Self::Version(version) => write!(f, "unsupported superblock version {version}"),
            Self::Geometry => f.write_str("invalid filesystem geometry for the image size"),
            Self::Bitmap => f.write_str("free-space bitmap marks reserved sectors as free"),
            Self::Memory => f.write_str("insufficient memory for free-space bitmap"),
            Self::Inode(index) => write!(f, "invalid inode {index}"),
        }
    }
}

/// Checks the superblock, bitmap, inode table and directory ancestry.
///
/// Returns `Ok(None)` for an image without ORBFS1 magic. Device capacity in
/// sectors is supplied by the caller and is checked before reading metadata
/// beyond the superblock. File payloads and later links in file chains are
/// outside the scope of the check. The device is only read.
///
/// # Errors
/// Returns an error if ORBFS1 metadata is malformed or unreadable.
pub fn metadata<D: SectorDevice>(
    device: &mut D,
    capacity_sectors: u32,
) -> Result<Option<Metadata>, InspectError> {
    let mut sector = [0; SECTOR];
    if capacity_sectors == 0 || !device.read_sector(0, &mut sector) {
        return Err(InspectError::Read(0));
    }
    if sector[..MAGIC.len()] != MAGIC {
        return Ok(None);
    }
    let sb = decode_superblock(&sector).ok_or(InspectError::Checksum)?;
    if sb.version != 1 {
        return Err(InspectError::Version(sb.version));
    }
    let bitmap_sectors = bitmap_sectors_for(sb.total_blocks);
    let slots = sb.inode_count as usize;
    let inode_sectors = (slots / INODES_PER_SECTOR) as u32;
    // Check the version-1 layout without assuming the formatter's current
    // inode-count heuristic. Existing images can have fewer slots.
    if sb.total_blocks < 64
        || sb.total_blocks > capacity_sectors
        || !(INODES_PER_SECTOR..=MAX_INODES).contains(&slots)
        || !slots.is_multiple_of(INODES_PER_SECTOR)
        || sb.bitmap_sector != 1
        || sb.inode_table_sector != 1 + bitmap_sectors
        || sb.data_start_block != 1 + bitmap_sectors + inode_sectors
        || sb.data_start_block >= sb.total_blocks
    {
        return Err(InspectError::Geometry);
    }

    let mut bitmap = Vec::new();
    let bitmap_len = bitmap_sectors as usize * SECTOR;
    bitmap
        .try_reserve_exact(bitmap_len)
        .map_err(|_| InspectError::Memory)?;
    bitmap.resize(bitmap_len, 0);
    if !device.read_sectors(sb.bitmap_sector, &mut bitmap) {
        return Err(InspectError::Read(sb.bitmap_sector));
    }
    if (0..sb.data_start_block as usize).any(|block| bit_set(&bitmap, block))
        || (sb.total_blocks as usize..bitmap.len() * 8).any(|block| bit_set(&bitmap, block))
    {
        return Err(InspectError::Bitmap);
    }

    let mut inodes = Vec::with_capacity(slots);
    for lba in sb.inode_table_sector..sb.data_start_block {
        if !device.read_sector(lba, &mut sector) {
            return Err(InspectError::Read(lba));
        }
        inodes.extend(sector.chunks_exact(INODE_SIZE).map(decode_inode));
    }
    let root = &inodes[0];
    if root.valid != 1 || !root.is_dir() || root.parent != 0 || root.name_text() != "/" {
        return Err(InspectError::Inode(0));
    }

    let mut metadata = Metadata {
        version: sb.version,
        total_sectors: sb.total_blocks,
        free_sectors: bitmap.iter().map(|byte| byte.count_ones()).sum(),
        files: 0,
        directories: 0,
    };
    let mut names = BTreeSet::new();
    let mut starts = BTreeSet::new();
    for (index, inode) in inodes
        .iter()
        .enumerate()
        .filter(|(_, inode)| inode.valid != 0)
    {
        if inode.valid != 1 {
            return Err(InspectError::Inode(index));
        }
        if index != 0 {
            let end = inode
                .name
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(inode.name.len());
            let name =
                str::from_utf8(&inode.name[..end]).map_err(|_| InspectError::Inode(index))?;
            if name.is_empty() || name.contains('/') || !names.insert((inode.parent, name)) {
                return Err(InspectError::Inode(index));
            }
            let mut parent = inode.parent as usize;
            for _ in 0..slots {
                if parent == 0 {
                    break;
                }
                parent = inodes
                    .get(parent)
                    .filter(|item| item.valid == 1 && item.is_dir())
                    .ok_or(InspectError::Inode(index))?
                    .parent as usize;
            }
            if parent != 0 {
                return Err(InspectError::Inode(index));
            }
        }
        match inode.kind {
            INODE_KIND_DIR if inode.first_block == 0 && inode.size == 0 => {
                metadata.directories += 1
            }
            INODE_KIND_FILE if inode.size == 0 && inode.first_block == 0 => metadata.files += 1,
            INODE_KIND_FILE
                if inode.size != 0
                    && inode.size.div_ceil(BLOCK_PAYLOAD as u32)
                        <= sb.total_blocks - sb.data_start_block
                    && (sb.data_start_block..sb.total_blocks).contains(&inode.first_block)
                    && !bit_set(&bitmap, inode.first_block as usize)
                    && starts.insert(inode.first_block) =>
            {
                metadata.files += 1;
            }
            _ => return Err(InspectError::Inode(index)),
        }
    }
    Ok(Some(metadata))
}
