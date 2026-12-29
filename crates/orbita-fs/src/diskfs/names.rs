//! Long UTF-8 component names in OrbitaFS. Keep legacy records byte-for-byte
//! identical. The discriminator is impossible at the start of a UTF-8 name,
//! so a legacy reader cannot resolve a truncated prefix of an extended name.
//! Only extended entries need additional memory. The index is built once,
//! and pathname lookups never issue disk requests.
use super::*;
use crate::portable::crc32;
use alloc::collections::{BTreeMap, BTreeSet};

pub(super) const LIMIT: usize = 255;
const TAG: &[u8; 7] = b"\xffORB.N1";
const HEADER: usize = 16;
const PREFIX: usize = 56 - HEADER;
const INLINE: usize = PREFIX + INODE_SIZE - 76;
const BLOCK_TAG: &[u8; 8] = b"ORBNAM1\0";

#[derive(Default)]
pub(super) struct Names {
    entries: BTreeMap<usize, Extended>,
    blocks: BTreeSet<u32>,
}

struct Extended {
    text: String,
    block: u32,
}

impl Names {
    pub(super) fn has_block(&self, block: u32) -> bool {
        self.blocks.contains(&block)
    }

    pub(super) fn text(&self, slot: usize, inode: &Inode) -> String {
        if inode.name[0] == 0xff
            && let Some(value) = self.entries.get(&slot)
        {
            return value.text.clone();
        }
        inode.name_text()
    }

    pub(super) fn matches(&self, slot: usize, inode: &Inode, name: &str) -> bool {
        if name.len() <= 56 {
            return inode.matches_name(name);
        }
        inode.name.starts_with(TAG)
            && name.len() == inode.name[7] as usize
            && self.entries.get(&slot).is_some_and(|v| v.text == name)
    }

    pub(super) fn forget(&mut self, slot: usize) -> Option<u32> {
        let block = self.entries.remove(&slot)?.block;
        (block != 0 && self.blocks.remove(&block)).then_some(block)
    }

    pub(super) fn encode(&self, slot: usize, inode: &Inode) -> [u8; INODE_SIZE] {
        let mut out = encode_inode(inode);
        if inode.valid != 0
            && let Some(entry) = self.entries.get(&slot)
        {
            let bytes = entry.text.as_bytes();
            let tail = &bytes[PREFIX..bytes.len().min(INLINE)];
            out[76..76 + tail.len()].copy_from_slice(tail);
        }
        out
    }

    pub(super) fn restore<D: SectorDevice>(
        &mut self,
        dev: &mut D,
        geometry: (&Superblock, &[u8]),
        slot: usize,
        inode: &Inode,
        raw: &[u8],
    ) -> Result<(), MountError> {
        use MountError::GeometryInvalid as Invalid;
        if inode.valid == 0 || !inode.name.starts_with(TAG) {
            return Ok(());
        }
        let (sb, bitmap) = geometry;
        let len = inode.name[7] as usize;
        let crc = u32::from_le_bytes(inode.name[8..12].try_into().unwrap());
        let block = u32::from_le_bytes(inode.name[12..16].try_into().unwrap());
        if slot == 0
            || len <= 56
            || (block == 0) != (len <= INLINE)
            || inode.valid != 1
            || inode.parent >= sb.inode_count
            || inode.parent as usize == slot
            || !matches!(inode.kind, INODE_KIND_DIR | INODE_KIND_FILE)
        {
            return Err(Invalid);
        }
        let mut bytes = [0; LIMIT];
        bytes[..PREFIX].copy_from_slice(&inode.name[HEADER..]);
        bytes[PREFIX..INLINE].copy_from_slice(&raw[76..INODE_SIZE]);
        if block != 0 {
            if block < sb.data_start_block
                || block >= sb.total_blocks
                || bit_set(bitmap, block as usize)
                || !self.blocks.insert(block)
            {
                return Err(Invalid);
            }
            let mut sector = [0; SECTOR];
            if !dev.read_sector(block, &mut sector) {
                return Err(MountError::IoFailure);
            }
            if &sector[..8] != BLOCK_TAG
                || sector[8..12] != (slot as u32).to_le_bytes()
                || sector[12..16] != inode.parent.to_le_bytes()
                || sector[16 + len - INLINE..].iter().any(|&b| b != 0)
            {
                return Err(Invalid);
            }
            bytes[INLINE..len].copy_from_slice(&sector[16..16 + len - INLINE]);
        }
        let text = core::str::from_utf8(&bytes[..len]).map_err(|_| Invalid)?;
        if bytes[len..].iter().any(|&b| b != 0)
            || text.contains(['/', '\0'])
            || crc32(text.as_bytes()) != crc
        {
            return Err(Invalid);
        }
        self.entries.insert(
            slot,
            Extended {
                text: text.into(),
                block,
            },
        );
        Ok(())
    }
}

impl OrbitaDiskFs {
    /// The overflow block belongs to the inode, never to the file payload.
    /// A replacement with the same name reuses it without any extra I/O.
    fn prepare_name<D: SectorDevice>(
        &mut self,
        dev: &mut D,
        slot: usize,
        inode: &mut Inode,
        text: &str,
    ) -> bool {
        let old = self.inodes[slot];
        if text.len() > LIMIT || text.contains(['/', '\0']) || text.is_empty() {
            return false;
        }
        if old.valid != 0 {
            if old.parent != inode.parent || !self.names.matches(slot, &old, text) {
                return false;
            }
            inode.name = old.name;
            return true;
        }
        if text.len() <= 56 {
            inode.set_name(text);
            return true;
        }
        let bytes = text.as_bytes();
        let block = if bytes.len() > INLINE {
            let Some(reserved) = self.alloc_blocks(1) else {
                return false;
            };
            let mut sector = [0; SECTOR];
            sector[..8].copy_from_slice(BLOCK_TAG);
            sector[8..12].copy_from_slice(&(slot as u32).to_le_bytes());
            sector[12..16].copy_from_slice(&inode.parent.to_le_bytes());
            sector[16..16 + bytes.len() - INLINE].copy_from_slice(&bytes[INLINE..]);
            if !dev.write_sector(reserved[0], &sector) {
                self.free_blocks(&reserved);
                return false;
            }
            self.names.blocks.insert(reserved[0]);
            reserved[0]
        } else {
            0
        };
        inode.name[..7].copy_from_slice(TAG);
        inode.name[7] = bytes.len() as u8;
        inode.name[8..12].copy_from_slice(&crc32(bytes).to_le_bytes());
        inode.name[12..16].copy_from_slice(&block.to_le_bytes());
        inode.name[HEADER..].copy_from_slice(&bytes[..PREFIX]);
        self.names.entries.insert(
            slot,
            Extended {
                text: text.into(),
                block,
            },
        );
        true
    }

    /// Publish the name, size and first block together. A reported device
    /// failure during inode publication is ambiguous. Preserve both sets of
    /// sectors until recovery instead of allowing another file to reuse them.
    pub(super) fn publish_named<D: SectorDevice>(
        &mut self,
        dev: &mut D,
        slot: usize,
        mut inode: Inode,
        name: &str,
        chain: &[u32],
    ) -> bool {
        let previous = self.inodes[slot];
        if !self.prepare_name(dev, slot, &mut inode, name) {
            self.free_blocks(chain);
            return false;
        }
        let new = previous.valid == 0;
        if (inode.kind == INODE_KIND_FILE || name.len() > INLINE) && !self.flush_bitmap(dev) {
            if new && let Some(block) = self.names.forget(slot) {
                self.free_blocks(&[block]);
            }
            self.free_blocks(chain);
            let _ = self.flush_bitmap(dev);
            return false;
        }
        self.inodes[slot] = inode;
        if self.flush_inode(dev, slot) {
            return true;
        }
        self.inodes[slot] = previous;
        if new {
            // Drop the lookup but leave an ambiguous allocation quarantined.
            self.names.entries.remove(&slot);
        }
        false
    }
}
