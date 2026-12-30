//! Observe the lifetime of one exact resident or deferred version. No pathname
//! lookup, payload load or reference to a volume survives the initial check.
//! Unlike a normal open file description an unlinked version is revoked.
use super::*;
use alloc::sync::Weak;
use spin::Mutex;

type Pin = Mutex<Option<Arc<Vec<u8>>>>;
// None is final. A live watch has at most one shared active read pin.
type State = Mutex<Option<Weak<Pin>>>;

struct Entry {
    parents: Vec<InodeId>,
    state: Weak<State>,
}

fn revoke(state: &State) {
    if let Some(pin) = state.lock().take().and_then(|weak| weak.upgrade()) {
        pin.lock().take();
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            revoke(&state);
        }
    }
}

#[derive(Default)]
pub(super) struct Watches(Mutex<BTreeMap<InodeId, Entry>>);

impl Watches {
    pub(super) fn invalidate(&mut self, inode: InodeId) {
        self.0.get_mut().remove(&inode);
    }

    pub(super) fn moved(&mut self, inode: InodeId) {
        self.0
            .get_mut()
            .retain(|_, entry| !entry.parents.contains(&inode));
    }

    pub(super) fn clear(&mut self) {
        self.0.get_mut().clear();
    }
}

/// Lifetime of one authorized desktop file or a checked absent child.
/// This observer can only detect revocation. It cannot read or reopen a
/// file, retain its contents, or grant access to any other object.
#[derive(Clone)]
pub struct FileAccessWatch {
    state: Arc<State>,
    source: Option<Weak<source::CheckedSource>>,
}

/// Weak observation of a single verified version. Keeping this object
/// does not pin the payload, an inode, a mount or a desktop session.
#[derive(Clone)]
pub struct FileVersionWatch {
    access: FileAccessWatch,
    bytes: Weak<Vec<u8>>,
}

/// A revocable read pin. Neither the pin nor the originating watch can
/// rebind to a replacement, including one with exactly the same bytes.
#[derive(Clone)]
pub struct FileVersionView {
    watch: FileVersionWatch,
    pin: Arc<Pin>,
}

/// Revocable, range-only access to one immutable source. Neither the
/// filesystem nor the medium stays alive solely because of this view.
pub struct FileRangeView {
    state: Arc<State>,
    source: Weak<source::CheckedSource>,
    size: usize,
}

impl MemoryVolume {
    /// Observe the exact cached allocation already held by the caller.
    /// The caller must have authorized access to this file. Observation
    /// cannot fetch a payload, follow links or grant access to a new file.
    pub fn watch_file_version(
        &self,
        path: &str,
        verified: &Arc<Vec<u8>>,
    ) -> Result<FileVersionWatch, FsError> {
        let inode = self.metadata_literal_file(path)?.inode;
        let current = self.cached_version(inode).ok_or(FsError::InvalidHandle)?;
        if !Arc::ptr_eq(&current, verified) {
            return Err(FsError::InvalidHandle);
        }
        Ok(FileVersionWatch {
            access: self.observe(inode)?,
            bytes: Arc::downgrade(verified),
        })
    }

    /// Observe an owned regular file readable by the active login. Neither
    /// a privileged desktop session nor aliases confer additional rights.
    /// This never loads a file or holds a reference to the volume.
    pub fn watch_desktop_read(&self, path: &str) -> Result<FileAccessWatch, FsError> {
        let meta = self.desktop_owned(path, AccessRequest::READ)?;
        if !meta.is_file() {
            return Err(FsError::IsDirectory);
        }
        let watch = self.observe(meta.inode)?;
        watch.check()?;
        Ok(watch)
    }

    /// Observe absence of a literal child in an owned, searchable directory.
    /// No path or directory handle is retained. A new entry in the same
    /// directory can also revoke the observation. A missing ancestor,
    /// inaccessible name or alias never counts as an absent child.
    pub fn watch_desktop_absence(&self, path: &str) -> Result<FileAccessWatch, FsError> {
        let (parent, _) = path.rsplit_once('/').ok_or(FsError::InvalidPath)?;
        let dir = self.desktop_owned(parent, AccessRequest::EXECUTE)?;
        if !dir.is_directory() {
            return Err(FsError::NotDirectory);
        }
        match self.desktop_owned(path, AccessRequest::NONE) {
            Err(FsError::NotFound) => (),
            Ok(_) => return Err(FsError::AlreadyExists),
            Err(error) => return Err(error),
        }
        // An insertion, including a move into a previously vacant name,
        // goes through node_mut on this parent before publishing the child.
        Ok(FileAccessWatch {
            state: self.watch_state(dir.inode, self.node(dir.inode)?)?,
            source: None,
        })
    }

    fn observe(&self, inode: InodeId) -> Result<FileAccessWatch, FsError> {
        let node = self.nodes.get(&inode).ok_or(FsError::Corrupted)?;
        let source = match &node.data {
            MemoryNodeData::File(FileData::Resident(_)) => None,
            MemoryNodeData::File(FileData::Deferred { source, .. }) => Some(Arc::downgrade(source)),
            _ => return Err(FsError::Corrupted),
        };
        Ok(FileAccessWatch {
            state: self.watch_state(inode, node)?,
            source,
        })
    }

    /// Observe only the exact range source returned by `file_source`.
    /// The caller must first check the login and access rights. No device
    /// I/O, link following, resident fallback or permanent mount pin.
    pub fn watch_file_source(
        &self,
        path: &str,
        verified: &Arc<dyn FileSource>,
    ) -> Result<FileRangeView, FsError> {
        let meta = self.metadata_literal_file(path)?;
        let node = self.nodes.get(&meta.inode).ok_or(FsError::Corrupted)?;
        let MemoryNodeData::File(FileData::Deferred { source, .. }) = &node.data else {
            return Err(FsError::InvalidHandle);
        };
        let current: Arc<dyn FileSource> = source.clone();
        let size = usize::try_from(meta.size_bytes).map_err(|_| FsError::Corrupted)?;
        if !Arc::ptr_eq(&current, verified)
            || source.range_failed()
            || source.range_len() != Some(size)
        {
            return Err(FsError::InvalidHandle);
        }
        Ok(FileRangeView {
            state: self.watch_state(meta.inode, node)?,
            source: Arc::downgrade(source),
            size,
        })
    }

    fn watch_state(&self, inode: InodeId, node: &MemoryNode) -> Result<Arc<State>, FsError> {
        let mut entries = self.watched.0.lock();
        let state = if let Some(state) = entries.get(&inode).and_then(|e| e.state.upgrade()) {
            state
        } else {
            // Only a directory move can move an ancestor. Sibling writes
            // (in particular the program's own preferences) must not revoke.
            let mut parents = Vec::new();
            let mut parent = node.parent;
            while let Some(id) = parent {
                if parents.len() >= self.nodes.len() {
                    return Err(FsError::Corrupted);
                }
                parents.try_reserve(1).map_err(|_| FsError::NoSpace)?;
                parents.push(id);
                parent = self.nodes.get(&id).ok_or(FsError::Corrupted)?.parent;
            }
            let state = Arc::new(Mutex::new(Some(Weak::new())));
            entries.retain(|_, entry| entry.state.strong_count() != 0);
            entries.insert(
                inode,
                Entry {
                    parents,
                    state: Arc::downgrade(&state),
                },
            );
            state
        };
        Ok(state)
    }
}

impl FileAccessWatch {
    /// Reject changed access, a new login, replacement, removal or failed
    /// media. As for a read pin, an operation already underway may finish.
    pub fn check(&self) -> Result<(), FsError> {
        self.check_source()?;
        if self.state.lock().is_none() {
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }

    fn check_source(&self) -> Result<(), FsError> {
        if let Some(source) = &self.source
            && source.upgrade().is_none_or(|s| s.range_failed())
        {
            revoke(&self.state);
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }
}

impl FileVersionWatch {
    /// Start reading the same verification buffer, without any device I/O.
    /// A deferred file stays pinned only while one or more readers are live.
    pub fn open(&self) -> Result<FileVersionView, FsError> {
        self.access.check_source()?;
        let bytes = self.bytes.upgrade().ok_or(FsError::InvalidHandle)?;
        let mut status = self.access.state.lock();
        let live = status.as_mut().ok_or(FsError::InvalidHandle)?;
        let pin = live.upgrade().unwrap_or_else(|| {
            let pin = Arc::new(Mutex::new(Some(bytes)));
            *live = Arc::downgrade(&pin);
            pin
        });
        Ok(FileVersionView {
            watch: self.clone(),
            pin,
        })
    }
}

impl FileVersionView {
    /// Lend bytes for one operation. Only an in-progress operation may
    /// finish after revocation. Never run the caller under a volume lock.
    pub fn with_bytes<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Result<T, FsError> {
        self.watch.access.check_source()?;
        let bytes = self.pin.lock().clone().ok_or(FsError::InvalidHandle)?;
        Ok(read(&bytes))
    }
}

impl FileRangeView {
    fn live(&self) -> Result<Arc<source::CheckedSource>, FsError> {
        let source = self.source.upgrade().ok_or(FsError::InvalidHandle)?;
        if source.range_failed() || source.range_len() != Some(self.size) {
            revoke(&self.state);
            return Err(FsError::InvalidHandle);
        }
        if self.state.lock().is_none() {
            return Err(FsError::InvalidHandle);
        }
        Ok(source)
    }

    /// Check that the original version remains available, without I/O.
    pub fn checked_size(&self) -> Result<usize, FsError> {
        self.live().map(|_| self.size)
    }

    /// Read exactly this range. No mutex is held over device I/O. A short
    /// read, media error or revocation during I/O invalidates the result.
    /// On error the destination contains no data from this file.
    pub fn read_exact_at(&self, offset: usize, out: &mut [u8]) -> Result<(), FsError> {
        let result = (|| {
            let source = self.live()?;
            if offset.checked_add(out.len()).is_none_or(|n| n > self.size) {
                return Err(FsError::InvalidPath);
            }
            source.read_at(offset, out)?;
            self.live()?;
            Ok(())
        })();
        if result.is_err() {
            out.fill(0);
        }
        result
    }
}

#[cfg(test)]
mod tests;
