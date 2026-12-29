//! Publish a regular file under an existing desktop name. The two directory
//! entries are checked under one exclusive borrow. No user path is re-parsed
//! after validation and the commit does not allocate a new directory entry.
use super::*;

impl DesktopFiles<'_> {
    /// Move a regular file within this login. Set `replace` to false for
    /// RENAME_NOREPLACE. The volume checks all live DesktopDescriptions.
    /// The caller can additionally reject local locks and pending transfers.
    /// A private mapping retains its own immutable version independently.
    ///
    /// On replacement both parents need create/search rights. In addition
    /// the two files must belong to this login and the target must permit
    /// writing. The source retains its inode, permissions, ACL and bytes.
    /// This operation is atomic in RAM. The disk mirror runs separately.
    pub fn rename_file(
        &mut self,
        old: &str,
        new: &str,
        replace: bool,
        busy: impl FnOnce(InodeId) -> bool,
    ) -> Result<(), FsError> {
        self.rename_checked(old, new, replace, false, busy)
    }

    /// As rename_file, but hold an open target as an unnamed file unless
    /// a Win64 handle denies deletion. Existing source handles stay linked.
    pub fn rename_posix(&mut self, old: &str, new: &str, replace: bool) -> Result<(), FsError> {
        self.rename_checked(old, new, replace, true, |_| false)
    }

    fn rename_checked(
        &mut self,
        old: &str,
        new: &str,
        replace: bool,
        detach: bool,
        busy: impl FnOnce(InodeId) -> bool,
    ) -> Result<(), FsError> {
        let (from, old_name) = self.parent(old)?;
        let (to, new_name) = self.parent(new)?;
        let source = self.lookup(old, AccessRequest::NONE)?;
        if !source.is_file() {
            return Err(FsError::IsDirectory);
        }
        let target = match self.lookup(new, AccessRequest::NONE) {
            Err(FsError::NotFound) => return self.rename(old, new),
            result => result?,
        };
        if !replace {
            return Err(FsError::AlreadyExists);
        }
        if old == new {
            return Ok(());
        }
        if !target.is_file() {
            return Err(FsError::IsDirectory);
        }
        if source.uid != self.uid || target.uid != self.uid {
            return Err(FsError::PermissionDenied);
        }
        self.authorize(target.inode, AccessRequest::WRITE)?;
        self.fs.check_delete_share(source.inode)?;
        if (!detach && self.fs.desktop_busy(target.inode)) || busy(target.inode) {
            return Err(FsError::Busy);
        }

        let moved = source.inode;
        let retired = target.inode;
        if moved == retired {
            return Err(FsError::Corrupted);
        }
        for inode in [from, to, moved, retired] {
            self.fs.session_access(inode, true)?;
        }

        // Pin a deferred source before retiring the last usable version.
        // A short or failed read must leave the names and revision intact.
        let file = self.fs.node(moved)?;
        let names = file.desktop_names_after(Some(old_name), Some(new_name))?;
        let MemoryNodeData::File(data) = &file.data else {
            return Err(FsError::Corrupted);
        };
        let version = data.load()?;
        if version.len() as u64 != source.size_bytes {
            return Err(FsError::Corrupted);
        }
        let plan = if detach {
            self.fs.prepare_detach(retired)?
        } else {
            None
        };
        self.fs.release_borrows();

        // lookup checked both exact parent/name pairs and rejected aliases.
        // The alias for the active home is above both file names.
        // No allocation, path walk, ACL check or fallible I/O follows.
        let revision = self.fs.revision.wrapping_add(1);
        let nodes = &mut self.fs.nodes;
        let destination = nodes.get_mut(&to).ok_or(FsError::Corrupted)?;
        let MemoryNodeData::Directory(children) = &mut destination.data else {
            return Err(FsError::Corrupted);
        };
        let slot = children.get_mut(new_name).ok_or(FsError::Corrupted)?;
        if *slot != retired {
            return Err(FsError::Corrupted);
        }
        *slot = moved;
        destination.metadata.generation = revision;

        // Parents can be identical. Only the already validated leaf is
        // removed. A directory cannot be either of the regular file inodes.
        let original = nodes.get_mut(&from).expect("validated source directory");
        let MemoryNodeData::Directory(children) = &mut original.data else {
            unreachable!("validated directory remained a directory");
        };
        let detached = children.remove(old_name);
        debug_assert_eq!(detached, Some(moved));
        original.metadata.generation = revision;
        let file = nodes.get_mut(&moved).expect("validated source file");
        file.parent = Some(to);
        file.desktop_names = names;
        file.data = MemoryNodeData::File(FileData::Resident(version));
        file.metadata.generation = revision;
        self.fs.revision = revision;
        self.fs.watched.invalidate(moved);
        self.fs.retire_file(retired, plan);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
