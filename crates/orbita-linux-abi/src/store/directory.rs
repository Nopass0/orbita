//! Detached file extents over a bounded archive. This is intentionally
//! not a Source of file contents and cannot be mounted in a process.
use super::{Archive, Limited, Source, Store};
use alloc::{collections::BTreeMap, string::String};
use core::ops::Range;

#[derive(Default)]
pub(crate) struct Directory {
    pub(crate) files: BTreeMap<String, Range<usize>>,
    #[cfg(feature = "demand-libraries")]
    pub(crate) dirs: alloc::collections::BTreeSet<String>,
    pub(crate) links: BTreeMap<String, String>,
}

pub(crate) enum Record<'a> {
    Read(usize, &'a mut [u8]),
    // The caller may inspect resident bytes. An extent never authorizes
    // a read or guarantees that this file survives later records.
    Extent(Range<usize>),
}

// The outer reader authenticates complete blocks even for a short header.
struct Cursor<F> {
    read: F,
    pos: usize,
    size: usize,
}

impl<F: FnMut(Record<'_>) -> Result<(), &'static str>> Source for Cursor<F> {
    fn consume(&mut self, dst: &mut [u8]) -> Result<usize, String> {
        let count = dst.len().min(self.size - self.pos);
        if count != 0 {
            (self.read)(Record::Read(self.pos, &mut dst[..count]))?;
            self.pos += count;
        }
        Ok(count)
    }
}

impl<F: FnMut(Record<'_>) -> Result<(), &'static str>> Archive<Cursor<F>> for Directory {
    type Entry = Range<usize>;

    fn payload(
        input: &mut Limited<Cursor<F>>,
        size: usize,
        pad: usize,
    ) -> Result<Self::Entry, String> {
        // Charge both the body and padding against the archive budget.
        // Neither can change the name or size of a later member.
        let len = size.checked_add(pad).ok_or("oversized padding")?;
        input.skip(len, |cursor| {
            let start = cursor.pos;
            if len > cursor.size - start {
                return Err("short archive extent".into());
            }
            let range = start..start + size;
            if size != 0 {
                (cursor.read)(Record::Extent(range.clone()))?;
            }
            cursor.pos += len;
            Ok(range)
        })
    }

    fn regular(&mut self, key: &str, extent: Self::Entry) {
        self.links.remove(key);
        self.files.insert(key.into(), extent);
    }

    fn directory(&mut self, _key: &str) {
        #[cfg(feature = "demand-libraries")]
        self.dirs.insert(_key.into());
    }

    fn link(&mut self, key: String, target: String) {
        self.files.remove(&key);
        self.links.insert(key, target);
    }
}

impl Directory {
    pub(crate) fn scan(
        size: usize,
        read: impl FnMut(Record<'_>) -> Result<(), &'static str>,
    ) -> Result<Self, String> {
        let mut index = Self::default();
        index.tar_tree(Cursor { read, size, pos: 0 }, None)?;
        Ok(index)
    }

    pub(crate) fn extents(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.files.values().cloned()
    }

    pub(crate) fn alias(&mut self, key: &str, target: &str) {
        self.links.insert(key.into(), target.into());
    }

    pub(crate) fn file(&self, key: &str) -> Result<Range<usize>, &'static str> {
        if !key.starts_with('/') || key.len() > 4096 || key.contains('\0') {
            return Err("invalid profile path");
        }
        let resolved = Store::follow(&self.links, key).map_err(|_| "invalid profile link")?;
        self.files
            .get(&resolved)
            .cloned()
            .ok_or("missing profile file")
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
impl Directory {
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.files.len(), self.links.len())
    }
}
