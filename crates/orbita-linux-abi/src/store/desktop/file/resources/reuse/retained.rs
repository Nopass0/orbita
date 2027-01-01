//! Reuse only bytes already held by the current family. Neither a short
//! read nor a partial mapping may reserve or load the rest of a file.
use super::{Access, Bound, Bytes, DENIED, IO, Member, Result, Store};
use core::ops::Range;

pub(crate) struct Retained<'a> {
    bytes: &'a Bytes,
    #[cfg(feature = "source-outcome")]
    reader: &'a super::super::Data,
}

impl Bound {
    /// Borrow the input of a previous full mmap, subject to the same
    /// authority checks as a new full mapping on the stopped root.
    pub(crate) fn retained(
        &self,
        store: &Store,
        access: Option<&Access<'_>>,
        key: &str,
        member: &Member,
    ) -> Result<Option<Retained<'_>>> {
        if !key.starts_with("/opt/") {
            return Ok(None);
        }
        let Some(i) = self.plan.files.iter().position(|file| file.guest == key) else {
            return Ok(None);
        };
        let Some(bytes) = self.readers[i].mapped.get() else {
            return Ok(None);
        };
        let reader = self.reader_at(store, access, i, member)?;
        if bytes.len() != reader.file.len() {
            return Err(IO);
        }
        Ok(Some(Retained {
            bytes,
            #[cfg(feature = "source-outcome")]
            reader,
        }))
    }
}

impl Retained<'_> {
    /// Preserve ordinary read limits, EOF and the successful delivery count.
    pub(crate) fn read(
        &self,
        start: usize,
        size: usize,
        copy: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<usize> {
        if size > super::super::MAX_COPY {
            return Err(DENIED);
        }
        let rest = self.bytes.get(start..).unwrap_or_default();
        let count = rest.len().min(size);
        if count != 0 {
            copy(&rest[..count])?;
            #[cfg(feature = "source-outcome")]
            self.reader.count(1, count as u64);
        }
        Ok(count)
    }

    /// The mapper clips this input to the requested pages and zeroes the
    /// last page past EOF. No range-sized allocation or storage I/O.
    pub(crate) fn partial_mapping(&self, range: Range<usize>) -> Result<Bytes> {
        if range.is_empty() || range.end > self.bytes.len() || range.len() == self.bytes.len() {
            return Err(DENIED);
        }
        #[cfg(feature = "source-resource-stats")]
        self.reader.mapping(range.len(), 0);
        #[cfg(feature = "source-outcome")]
        self.reader.count(2, range.len() as u64);
        Ok(self.bytes.clone())
    }
}
