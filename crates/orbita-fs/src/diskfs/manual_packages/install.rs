//! Cooperative installation with a single reserved replacement per volume.
use super::*;
use crate::diskfs::edit::{ChainEdit, Failure};
use alloc::sync::Arc;

pub(crate) struct Install {
    parent: usize,
    file: String,
    previous: Option<Inode>,
    bytes: Arc<Vec<u8>>,
    pub(super) edit: ChainEdit,
}

impl Install {
    // Compare resolved directory identities, not path spelling. A sequence
    // of delete/recreate operations can otherwise reuse the inode's first
    // block and size with a different tail while validation is suspended.
    pub(in crate::diskfs) fn owns_entry(&self, parent: usize, name: &str) -> bool {
        // Reserve the original spelling and any spelling that a legacy
        // fixed-width writer would truncate to this pending 56-byte key.
        self.parent == parent
            && (self.file == name || self.file.len() == 56 && name.starts_with(&self.file))
    }

    pub(in crate::diskfs) fn protects(&self, slot: usize, inode: &Inode) -> bool {
        slot == self.parent
            || (self.parent == inode.parent as usize && inode.matches_name(&self.file))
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
        self.begin_install_version(name, Arc::new(bytes))
    }

    /// Install an immutable file snapshot without copying its payload.
    pub fn begin_install_version(
        &mut self,
        name: PackageName<'_>,
        bytes: Arc<Vec<u8>>,
    ) -> Result<(), Error> {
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
        if previous.is_some_and(|i| i.kind != INODE_KIND_FILE || i.size as usize > MAX_IMAGE_BYTES)
        {
            return Err(Error::InvalidRecord);
        }
        self.fs.pending_install = Some(Install {
            parent,
            file: format!("{}.orbexec", name.as_str()),
            previous,
            edit: ChainEdit::new(previous),
            bytes,
        });
        Ok(())
    }

    /// Abandon unpublished sectors, including reservations flushed by other writes.
    pub fn cancel_install(&mut self) -> bool {
        let Some(job) = self.fs.pending_install.take() else {
            return false;
        };
        job.edit.abandon(self.fs, self.device)
    }

    /// Process up to `budget` sectors. Publishing also flushes changed bitmap
    /// sectors and the inode. An error ends the job without publishing partial data.
    pub fn poll_install(&mut self, budget: usize) -> Result<Progress, Error> {
        let mut job = self.fs.pending_install.take().ok_or(Error::InvalidRecord)?;
        let slot = self.fs.child_index(job.parent as u32, &job.file);
        if self.fs.resolve_index(DIRECTORY) != Some(job.parent)
            || slot.map(|i| self.fs.inodes[i]) != job.previous
        {
            let _ = job.edit.abandon(self.fs, self.device);
            return Err(Error::InvalidRecord);
        }
        match job
            .edit
            .advance(self.fs, self.device, job.previous, &job.bytes, budget)
        {
            Ok(Some(percent)) => {
                self.fs.pending_install = Some(job);
                return Ok(Progress::Writing(percent));
            }
            Err(reason) => {
                let _ = job.edit.abandon(self.fs, self.device);
                return Err(match reason {
                    Failure::Invalid => Error::InvalidRecord,
                    Failure::Io => Error::Storage,
                });
            }
            Ok(None) => {}
        }
        // Unrelated files may claim any vacant slot between polls.
        let Some(slot) = slot.or_else(|| self.fs.inodes.iter().position(|i| i.valid == 0)) else {
            let _ = job.edit.abandon(self.fs, self.device);
            return Err(Error::Storage);
        };
        if !self.fs.commit_replacement(
            self.device,
            crate::diskfs::Destination {
                home: Default::default(),
                slot,
                parent: job.parent,
                name: &job.file,
            },
            job.bytes.len(),
            &job.edit.chain,
            &job.edit.old,
        ) {
            return Err(Error::Storage);
        }
        self.remember(slot, job.bytes);
        Ok(Progress::Installed)
    }
}
