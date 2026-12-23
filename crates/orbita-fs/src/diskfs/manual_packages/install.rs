//! Cooperative installation with a single reserved replacement per volume.
use super::*;

pub(crate) struct Install {
    parent: usize,
    file: String,
    previous: Option<Inode>,
    old_chain: Vec<u32>,
    next: u32,
    bytes: Vec<u8>,
    pub(super) chain: Vec<u32>,
    written: usize,
}

impl Install {
    // Compare resolved directory identities, not path spelling. A sequence
    // of delete/recreate operations can otherwise reuse the inode's first
    // block and size with a different tail while validation is suspended.
    pub(in crate::diskfs) fn owns_entry(&self, parent: usize, name: &str) -> bool {
        self.parent == parent && self.file == name
    }

    pub(in crate::diskfs) fn protects(&self, slot: usize, inode: &Inode) -> bool {
        slot == self.parent || self.owns_entry(inode.parent as usize, &inode.name_text())
    }
}

/// The old image remains visible until the final poll publishes its replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Percentage of old-chain validation and data writes completed (0–99).
    Writing(u8),
    /// The new image is visible in the managed directory.
    Installed,
}

impl<D: SectorDevice> ManualPackageStore<'_, D> {
    /// Begin a validated ORBEXEC replacement. The caller checks identity and
    /// privileges before transferring ownership of the bytes.
    pub fn begin_install(&mut self, name: PackageName<'_>, bytes: Vec<u8>) -> Result<(), Error> {
        if self.fs.pending_install.is_some() {
            return Err(Error::Busy);
        }
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(Error::InvalidLength);
        }
        let parent = self
            .fs
            .ensure_dir(self.device, DIRECTORY)
            .ok_or(Error::Storage)?;
        let previous = self.fs.find_inode(&name.path()).copied();
        if previous.is_some_and(|i| i.kind != INODE_KIND_FILE || i.size as usize > MAX_IMAGE_BYTES) {
            return Err(Error::InvalidRecord);
        }
        self.fs.pending_install = Some(Install {
            parent,
            file: format!("{}.orbexec", name.as_str()),
            previous,
            next: previous.map_or(0, |i| i.first_block),
            old_chain: Vec::new(),
            bytes,
            chain: Vec::new(),
            written: 0,
        });
        Ok(())
    }

    /// Abandon unpublished sectors, including reservations flushed by other writes.
    pub fn cancel_install(&mut self) -> bool {
        let Some(job) = self.fs.pending_install.take() else {
            return false;
        };
        self.fs.free_blocks(&job.chain);
        self.fs.flush_bitmap(self.device)
    }

    /// Process up to `budget` sectors. Publishing also flushes changed bitmap
    /// sectors and the inode. An error ends the job without publishing partial data.
    pub fn poll_install(&mut self, mut budget: usize) -> Result<Progress, Error> {
        let mut job = self.fs.pending_install.take().ok_or(Error::InvalidRecord)?;
        let slot = self.fs.child_index(job.parent as u32, &job.file);
        if self.fs.resolve_index(DIRECTORY) != Some(job.parent)
            || slot.map(|i| self.fs.inodes[i]) != job.previous
        {
            self.fs.free_blocks(&job.chain);
            let _ = self.fs.flush_bitmap(self.device);
            return Err(Error::InvalidRecord);
        }
        let old = job
            .previous
            .map_or(0, |i| (i.size as usize).div_ceil(BLOCK_PAYLOAD));
        let blocks = job.bytes.len().div_ceil(BLOCK_PAYLOAD);
        while budget > 0 && job.old_chain.len() < old {
            let block = job.next;
            let mut sector = [0; SECTOR];
            if block < self.fs.data_start_block
                || block >= self.fs.total_blocks
                || bit_set(&self.fs.bitmap, block as usize)
                || !self.device.read_sector(block, &mut sector)
            {
                return Err(Error::InvalidRecord);
            }
            job.old_chain.push(block);
            job.next = u32::try_from(u64::from_le_bytes(sector[..8].try_into().unwrap()))
                .map_err(|_| Error::InvalidRecord)?;
            budget -= 1;
        }
        if job.old_chain.len() == old {
            if job.next != 0 {
                return Err(Error::InvalidRecord);
            }
            if job.chain.is_empty() {
                job.chain = self.fs.alloc_blocks(blocks).ok_or(Error::Storage)?;
            }
            while budget > 0 && job.written < blocks {
                if !OrbitaDiskFs::write_payload(self.device, &job.chain, job.written, &job.bytes) {
                    self.fs.free_blocks(&job.chain);
                    let _ = self.fs.flush_bitmap(self.device);
                    return Err(Error::Storage);
                }
                job.written += 1;
                budget -= 1;
            }
        }
        if job.written < blocks {
            let percent = (job.old_chain.len() + job.written) * 100 / (old + blocks);
            self.fs.pending_install = Some(job);
            return Ok(Progress::Writing(percent as u8));
        }
        // Unrelated files may claim any vacant slot between polls.
        let Some(slot) = slot.or_else(|| self.fs.inodes.iter().position(|i| i.valid == 0)) else {
            self.fs.free_blocks(&job.chain);
            let _ = self.fs.flush_bitmap(self.device);
            return Err(Error::Storage);
        };
        if !self.fs.commit_replacement(
            self.device,
            slot,
            job.parent,
            &job.file,
            job.bytes.len(),
            &job.chain,
            &job.old_chain,
        ) {
            return Err(Error::Storage);
        }
        Ok(Progress::Installed)
    }
}
