//! A result stays private until every contributing page and the stopped
//! owner are verified. A short last page hashes only real archive bytes.
use super::{
    Digest, HEADER, Indexed, PAGE, Range, Reader, Sha256, Vec, immutable_directory,
    library,
};
use crate::memory::Result;

const IO: i32 = 5;
const NO_MEMORY: i32 = 12;

impl<const BYTES: usize> Indexed<BYTES> {
    pub(super) fn copy(&self, range: Range<usize>) -> Result<Vec<u8>> {
        if range.start > range.end || range.end > BYTES || !self.authorized() {
            return Err(IO);
        }
        if range.is_empty() {
            return Ok(Vec::new());
        }
        let begin = range.start / PAGE * PAGE;
        let end = range.end.next_multiple_of(PAGE).min(BYTES);
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(end - begin)
            .map_err(|_| NO_MEMORY)?;
        bytes.resize(end - begin, 0);
        // The same bounded, synchronous BSP transport as the primary file.
        // Abort at the first damaged group. Do not publish a valid prefix.
        let mut offset = begin;
        while offset < end {
            let remaining = &mut bytes[offset - begin..];
            let Ok(n) = self.file.archive_group(offset, remaining) else {
                self.failed.set(true);
                return Err(IO);
            };
            for page in remaining[..n].chunks(PAGE) {
                let at = HEADER + offset / PAGE * 32;
                if Sha256::digest(page)[..] != self.index[at..at + 32] {
                    self.failed.set(true);
                    return Err(IO);
                }
                offset += page.len();
            }
        }
        if offset != end || !self.authorized() {
            return Err(IO);
        }
        let skip = range.start - begin;
        bytes.copy_within(skip..skip + range.len(), 0);
        bytes[range.len()..].fill(0);
        bytes.truncate(range.len());
        Ok(bytes)
    }

    fn exact(&self, extent: &Range<usize>, range: &Range<usize>, rights: u32) -> Result<bool> {
        if !matches!(rights, 1 | 5)
            || range.is_empty()
            || !(range.start | range.end).is_multiple_of(PAGE)
        {
            return Ok(false);
        }
        let mut exact = false;
        immutable_directory(
            self.prefix(extent).map_err(|_| IO)?,
            extent.len(),
            |_, offset, size, access, unique| {
                exact |= unique
                    && rights == access
                    && range.start >= offset as usize
                    && range.end <= offset as usize + size as usize;
            },
        )
        .map_err(|_| IO)?;
        Ok(exact)
    }
}

impl<const BYTES: usize> Reader for Indexed<BYTES> {
    #[cfg(feature = "source-index-reads")]
    fn index_reads(&self) -> Option<super::reads::Report> {
        if self.failed() { return None; }
        self.reads.finish()
    }

    #[cfg(feature = "source-index-reads")]
    fn index_promoted(&self, bytes: usize) {
        self.reads.promote(bytes);
    }

    fn io_usage(&self) -> Option<(u64, u64)> {
        self.file.io_usage()
    }

    fn failed(&self) -> bool {
        self.failed.get() || self.file.failed()
    }

    fn authorized(&self) -> bool {
        !self.failed.get() && self.file.authorized()
    }

    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        if !self.authorized() {
            return Err(IO);
        }
        // This is the immutable canonical member name, never a reopened
        // process path. Namespace edits cannot redirect an existing member.
        let member = self.directory.files.get(name).ok_or(IO)?;
        if range.start > range.end || range.end > member.len() {
            return Err(IO);
        }
        if let Some(access) = rights
            && (!library(name) || !self.exact(member, &range, access)?)
        {
            return Ok(None);
        }
        let absolute = member.start + range.start..member.start + range.end;
        let data = self.copy(absolute.clone())?;
        #[cfg(feature = "source-index-reads")]
        self.reads.read(
            super::reads::Role::for_read(library(name), member.len(), &range, rights.is_some()),
            absolute, || self.file.io_usage(),
        );
        Ok(Some(data))
    }
}
