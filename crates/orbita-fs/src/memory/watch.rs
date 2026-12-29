//! Observe the lifetime of one already loaded, verified file. No pathname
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

/// Weak observation of a single verified version. Keeping this object
/// does not pin the payload, an inode, a mount or a desktop session.
#[derive(Clone)]
pub struct FileVersionWatch {
    state: Arc<State>,
    bytes: Weak<Vec<u8>>,
    source: Option<Weak<source::CheckedSource>>,
}

/// A revocable read pin. Neither the pin nor the originating watch can
/// rebind to a replacement, including one with exactly the same bytes.
#[derive(Clone)]
pub struct FileVersionView {
    watch: FileVersionWatch,
    pin: Arc<Pin>,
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
        let node = self.nodes.get(&inode).ok_or(FsError::Corrupted)?;
        let source = match &node.data {
            MemoryNodeData::File(FileData::Resident(_)) => None,
            MemoryNodeData::File(FileData::Deferred { source, .. }) => Some(Arc::downgrade(source)),
            _ => return Err(FsError::Corrupted),
        };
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
        Ok(FileVersionWatch {
            state,
            bytes: Arc::downgrade(verified),
            source,
        })
    }
}

impl FileVersionWatch {
    fn check_source(&self) -> Result<(), FsError> {
        if let Some(source) = &self.source
            && source.upgrade().is_none_or(|s| s.range_failed())
        {
            revoke(&self.state);
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    }

    /// Start reading the same verification buffer, without any device I/O.
    /// A deferred file stays pinned only while one or more readers are live.
    pub fn open(&self) -> Result<FileVersionView, FsError> {
        self.check_source()?;
        let bytes = self.bytes.upgrade().ok_or(FsError::InvalidHandle)?;
        let mut status = self.state.lock();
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
        self.watch.check_source()?;
        let bytes = self.pin.lock().clone().ok_or(FsError::InvalidHandle)?;
        Ok(read(&bytes))
    }
}

#[cfg(test)]
mod tests;
