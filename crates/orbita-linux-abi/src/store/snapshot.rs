//! Indexed views of an immutable package. The kernel heap often cannot
//! hold both the mounted volume and another copy of every executable.
use super::{Bytes, Result, Source};
use alloc::{rc::Rc, string::String, sync::Arc, vec::Vec};
use core::{
    fmt,
    ops::{Deref, Range},
};

/// A file is either a range of a pinned volume or private mutable bytes.
/// The original allocation remains inaccessible to a process on writes.
pub struct Content(Backing);
enum Backing {
    Private(Vec<u8>),
    Slice(Arc<Vec<u8>>, Range<usize>),
}

impl From<Vec<u8>> for Content {
    fn from(data: Vec<u8>) -> Self {
        Self(Backing::Private(data))
    }
}

impl Content {
    pub(super) fn window(volume: Arc<Vec<u8>>, range: Range<usize>) -> Self {
        debug_assert!(volume.get(range.clone()).is_some());
        Self(Backing::Slice(volume, range))
    }

    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        match &self.0 {
            Backing::Private(data) => data.capacity(),
            Backing::Slice(_, range) => range.len(),
        }
    }

    /// Borrow the contents of this file without copying a mounted volume.
    pub fn as_slice(&self) -> &[u8] {
        match &self.0 {
            Backing::Private(data) => data,
            Backing::Slice(volume, range) => &volume[range.clone()],
        }
    }
}

impl Deref for Content {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl Eq for Content {}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Content").field("len", &self.len()).finish()
    }
}

/// Do not invalidate the original contents if allocation fails. Even an
/// outstanding Weak program reference must lose its identity on mutation.
pub(crate) fn edit(bytes: &mut Bytes) -> Result<&mut Vec<u8>> {
    if !matches!(Rc::get_mut(bytes), Some(Content(Backing::Private(_)))) {
        let mut copy = Vec::new();
        copy.try_reserve_exact(bytes.len()).map_err(|_| 12)?;
        copy.extend_from_slice(bytes);
        *bytes = Rc::new(copy.into());
    }
    let Some(Content(Backing::Private(data))) = Rc::get_mut(bytes) else {
        return Err(12);
    };
    Ok(data)
}

/// The caller verifies the exact snapshot before parsing any tar records.
pub(super) struct Snapshot {
    pub volume: Arc<Vec<u8>>,
    pub position: usize,
}

impl Source for Snapshot {
    fn consume(&mut self, dst: &mut [u8]) -> core::result::Result<usize, String> {
        let data = self
            .volume
            .get(self.position..)
            .ok_or("offset beyond volume")?;
        let n = dst.len().min(data.len());
        dst[..n].copy_from_slice(&data[..n]);
        self.position += n;
        Ok(n)
    }
    fn view(&mut self, len: usize) -> core::result::Result<Option<Content>, String> {
        let end = self
            .position
            .checked_add(len)
            .filter(|n| *n <= self.volume.len())
            .ok_or("short volume entry")?;
        let range = self.position..end;
        self.position = end;
        Ok(Some(Content(Backing::Slice(self.volume.clone(), range))))
    }
}
