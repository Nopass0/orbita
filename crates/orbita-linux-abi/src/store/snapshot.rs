//! Indexed views of an immutable package. The kernel heap often cannot
//! hold both the mounted volume and another copy of every executable.
use super::{Bytes, Result, Source};
use crate::image::command::plan::Code;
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
    Program(Arc<Code>),
}

impl From<Vec<u8>> for Content {
    fn from(data: Vec<u8>) -> Self {
        Self(Backing::Private(data))
    }
}

impl Content {
    pub(crate) fn program(code: &Arc<Code>) -> Self {
        Self(Backing::Program(code.clone()))
    }

    pub(crate) fn plan(&self) -> Option<&crate::image::Image> {
        match &self.0 {
            Backing::Program(code) => Some(code.image()),
            _ => None,
        }
    }

    pub(crate) fn window(volume: Arc<Vec<u8>>, range: Range<usize>) -> Self {
        debug_assert!(volume.get(range.clone()).is_some());
        Self(Backing::Slice(volume, range))
    }

    #[cfg(all(feature = "pinned-rx", feature = "desktop-profile"))]
    pub(crate) fn belongs_to(&self, owner: &Arc<Vec<u8>>, member: Range<usize>) -> bool {
        matches!(&self.0, Backing::Slice(volume, range)
            if Arc::ptr_eq(volume, owner) && *range == member)
    }

    pub(crate) fn is_private(&self) -> bool {
        matches!(self.0, Backing::Private(_))
    }

    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        match &self.0 {
            Backing::Private(data) => data.capacity(),
            Backing::Slice(_, range) => range.len(),
            Backing::Program(code) => code.bytes().len(),
        }
    }

    /// Borrow the contents of this file without copying a mounted volume.
    pub fn as_slice(&self) -> &[u8] {
        match &self.0 {
            Backing::Private(data) => data,
            Backing::Slice(volume, range) => &volume[range.clone()],
            Backing::Program(code) => code.bytes(),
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
    if Rc::strong_count(bytes) == 1 && bytes.is_private() {
        if Rc::weak_count(bytes) != 0 {
            // A mapping hint owns only a Weak. Retire that identity by
            // moving the Vec into a new owner instead of copying its bytes.
            let old = core::mem::replace(bytes, Rc::new(Vec::new().into()));
            let content = match Rc::try_unwrap(old) {
                Ok(content) => content,
                Err(old) => {
                    *bytes = old;
                    return Err(12);
                }
            };
            *Rc::get_mut(bytes).expect("new file identity is exclusive") = content;
        }
    } else {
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

#[test]
fn weak_file_hint_expires_without_copying_an_exclusive_private_allocation() {
    let mut data = Vec::with_capacity(65536);
    data.extend_from_slice(b"old");
    let mut file: Bytes = Rc::new(data.into());
    let (ptr, capacity) = (file.as_ptr(), file.capacity());
    let hint = Rc::downgrade(&file);
    let writable = edit(&mut file).unwrap();
    writable.extend_from_slice(b" and new");
    assert!(hint.upgrade().is_none());
    assert_eq!((file.as_ptr(), file.capacity()), (ptr, capacity));
    assert_eq!(file.as_slice(), b"old and new");

    // A real snapshot still requires a private copy.
    let held = file.clone();
    let hint = Rc::downgrade(&held);
    edit(&mut file).unwrap()[0] = b'O';
    assert_eq!(file.as_slice(), b"Old and new");
    assert_eq!(hint.upgrade().unwrap().as_slice(), b"old and new");
    assert!(!Rc::ptr_eq(&file, &held));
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
