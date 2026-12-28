//! A deferred file has a stable archive identity and length, never a
//! dereferenceable slice. A name change cannot redirect an authenticated read.
use super::{Bytes, Result, Store};
use alloc::{collections::BTreeMap, rc::Rc, string::String, vec::Vec};
use core::{cell::OnceCell, ops::Range};

pub(crate) trait Reader {
    fn failed(&self) -> bool;
    // Cached content must belong to the same stopped owner as fresh reads.
    fn authorized(&self) -> bool {
        !self.failed()
    }

    // None means ineligible for the immutable mapping shortcut. A device
    // failure is always an error, including after a successful first block.
    fn load(&self, name: &str, range: Range<usize>, rights: Option<u32>)
    -> Result<Option<Vec<u8>>>;
}

pub(crate) struct Member {
    name: String,
    pub(crate) len: usize,
    reader: Rc<dyn Reader>,
    ready: OnceCell<Bytes>,
}

impl Member {
    pub(crate) fn new(name: String, len: usize, reader: Rc<dyn Reader>) -> Self {
        Self {
            name,
            len,
            reader,
            ready: OnceCell::new(),
        }
    }

    pub(crate) fn full(&self) -> Result<Bytes> {
        if !self.reader.authorized() {
            return Err(5);
        }
        if let Some(file) = self.ready.get() {
            return Ok(file.clone());
        }
        let bytes = self.reader.load(&self.name, 0..self.len, None)?.ok_or(5)?;
        if bytes.len() != self.len {
            return Err(5);
        }
        let file: Bytes = Rc::new(bytes.into());
        self.ready.set(file.clone()).map_err(|_| 5)?;
        Ok(file)
    }

    pub(crate) fn read(&self, start: usize, size: usize) -> Result<Vec<u8>> {
        let start = start.min(self.len);
        let end = start + size.min(self.len - start);
        if let Some(file) = self.ready.get() {
            if !self.reader.authorized() {
                return Err(5);
            }
            let mut part = Vec::new();
            part.try_reserve_exact(end - start).map_err(|_| 12)?;
            part.extend_from_slice(&file[start..end]);
            return Ok(part);
        }
        self.reader.load(&self.name, start..end, None)?.ok_or(5)
    }

    pub(crate) fn pages(&self, start: u64, len: u64, rights: u32) -> Result<Option<Bytes>> {
        let Some(end) = start.checked_add(len).filter(|&end| end <= self.len as u64) else {
            return Ok(None);
        };
        if self.ready.get().is_some() {
            // Reuse the one full object through the normal mapping path.
            return Ok(None);
        }
        let bounds = start as usize..end as usize;
        Ok(self
            .reader
            .load(&self.name, bounds, Some(rights))?
            .map(|b| Rc::new(b.into())))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Pending {
    pub(crate) files: BTreeMap<String, Rc<Member>>,
    // Keep the health check independent of namespace operations and of
    // the lifetime of any one file descriptor in a forked process.
    pub(crate) owner: Option<Rc<dyn Reader>>,
}

impl Pending {
    pub(crate) fn failed(&self) -> bool {
        self.owner.as_ref().is_some_and(|r| r.failed())
    }
}

impl Store {
    // Writers, shared mappings and hard links must use the regular COW
    // object. Only replace a handle after its entire member has verified.
    pub(crate) fn promote(&mut self, key: &str) -> Result<()> {
        if let Some(file) = self.pending.files.get(key) {
            let bytes = file.full()?;
            self.files.insert(key.into(), bytes);
            self.pending.files.remove(key);
        }
        Ok(())
    }
}
