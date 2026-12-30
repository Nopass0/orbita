//! The app may inspect its own immutable file using read or pread.
//! Preserve only the two ranges replaced by the native directory builder.
//! No source header is parsed, fetched again or used to load code.
use super::{Member, Module};
use super::{Bound, BYTES, FIRST, GUEST, IO, LAST, Rc, Reader, Result, Store, Vec};

pub(super) struct Edges(Vec<u8>);

impl Edges {
    // Held locally until both the source and native digests have matched.
    pub(super) fn save(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != BYTES {
            return Err(IO);
        }
        let mut edges = Vec::new();
        edges.try_reserve_exact(FIRST + (BYTES - LAST)).map_err(|_| 12)?;
        edges.extend_from_slice(&bytes[..FIRST]);
        edges.extend_from_slice(&bytes[LAST..]);
        Ok(Self(edges))
    }

    fn read(&self, checked: &[u8], start: usize, size: usize) -> Result<Vec<u8>> {
        if checked.len() != BYTES {
            return Err(IO);
        }
        let start = start.min(BYTES);
        let end = start + size.min(BYTES - start);
        let mut result = Vec::new();
        result.try_reserve_exact(end - start).map_err(|_| 12)?;
        result.extend_from_slice(&checked[start..end]);
        self.overlay(start, end, |at, bytes| {
            result[at..at + bytes.len()].copy_from_slice(bytes);
            Ok(())
        })?;
        Ok(result)
    }

    fn overlay(
        &self,
        start: usize,
        end: usize,
        mut write: impl FnMut(usize, &[u8]) -> Result<()>,
    ) -> Result<()> {
        if start < end && start < FIRST {
            write(0, &self.0[start..end.min(FIRST)])?;
        }
        if start < end && end > LAST {
            let at = start.max(LAST);
            write(at - start, &self.0[FIRST + (at - LAST)..FIRST + (end - LAST)])?;
        }
        Ok(())
    }
}

impl Bound {
    // The same member must still own the name. After promotion the store
    // must hold exactly that member's cached native bytes, even after fork.
    fn owner(&self, store: &Store) -> Result<(&Rc<Module>, &Rc<Member>)> {
        let tool = self.tool.as_ref().ok_or(IO)?;
        let module = tool.widget.as_ref().ok_or(IO)?;
        let member = tool.widget_file.as_ref().ok_or(IO)?;
        if !module.authorized()
            || !store.pending.system.as_ref().is_some_and(|source| source.authorized())
            || !store.pending.owner.as_ref().is_some_and(|source| source.authorized())
        {
            return Err(IO);
        }
        Ok((module, member))
    }

    pub(crate) fn widget_file(&self, store: &Store, start: usize, size: usize) -> Result<Vec<u8>> {
        let (module, member) = self.owner(store)?;
        if start >= BYTES || size == 0 {
            return Ok(Vec::new());
        }
        let native = match (store.pending.files.get(GUEST), store.files.get(GUEST)) {
            (Some(pending), None) if Rc::ptr_eq(member, pending) => member.full()?,
            (None, Some(data)) if member.owns_cached(data) => data.clone(),
            _ => return Err(IO),
        };
        module.edges.get().ok_or(IO)?.read(&native, start, size)
    }

    // Check ownership before demand_mapping can consume a pending entry
    // or MAP_FIXED can touch its destination. The ordinary promotion path
    // still authenticates both digests and supplies all of the file body.
    #[cfg(feature = "source-widget-map")]
    pub(crate) fn widget_mapping(
        &self, store: &Store, offset: u64, len: u64, rights: u64,
    ) -> Result<Option<WidgetMap>> {
        let (module, member) = self.owner(store)?;
        match (store.pending.files.get(GUEST), store.files.get(GUEST)) {
            (Some(pending), None) if Rc::ptr_eq(member, pending) => {}
            (None, Some(data)) if member.owns_cached(data) => {}
            _ => return Err(IO),
        }
        if rights != 1 {
            return Ok(None);
        }
        let end = offset.checked_add(len).ok_or(22)?;
        if offset >= BYTES as u64 || end > crate::memory::up(BYTES as u64).ok_or(22)? {
            return Err(13);
        }
        Ok(Some(WidgetMap {
            module: module.clone(),
            start: offset as usize,
            end: BYTES.min(end as usize),
        }))
    }
}

#[cfg(feature = "source-widget-map")]
pub(crate) struct WidgetMap {
    module: Rc<Module>,
    start: usize,
    end: usize,
}

#[cfg(feature = "source-widget-map")]
impl WidgetMap {
    // Only after the ordinary path installed the verified body. The
    // original bytes never enter the native module or its file cache.
    pub(crate) fn overlay(&self, write: impl FnMut(usize, &[u8]) -> Result<()>) -> Result<()> {
        self.module.edges.get().ok_or(IO)?.overlay(self.start, self.end, write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn split_reads_reproduce_the_file_without_changing_the_checked_module() {
        let mut raw = vec![0x53; BYTES];
        let (head, tail) = raw.split_at_mut(LAST);
        for (index, b) in head[..FIRST].iter_mut().chain(tail).enumerate() {
            *b = index as u8;
        }
        let edges = Edges::save(&raw).unwrap();
        assert_eq!(edges.0.len(), 1256);
        assert!(Edges::save(&raw[1..]).is_err());
        let mut image = raw.clone();
        image[..FIRST].fill(0);
        image[LAST..].fill(0);
        assert_eq!(edges.read(&image[..LAST], 0, 736), Err(IO));
        for (at, len) in [
            (0, 0), (0, 64), (0, 736), (FIRST - 1, 2), (FIRST, 1024), (LAST - 1, 2),
            (LAST, 1), (LAST + 2, usize::MAX), (BYTES - 1, 16), (BYTES, 16),
            (usize::MAX, usize::MAX), (1, BYTES), (0, usize::MAX),
        ] {
            let start = at.min(BYTES);
            let stop = start + len.min(BYTES - start);
            assert_eq!(edges.read(&image, at, len).unwrap(), raw[start..stop]);
        }
        assert!(image[..FIRST].iter().chain(&image[LAST..]).all(|&b| b == 0));
    }
}
