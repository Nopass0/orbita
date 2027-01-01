//! A dynamic linker can map a whole file read-only before mapping its
//! individual segments over the same offsets. Keep just the last such
//! range in the isolated process. A fork starts without this hint and an
//! exchange moves it with its address space.
use super::{FileSnapshot, MAP_BASE, Memory, PAGE, Result, down, extent};
use crate::store::{Bytes, Content};
use alloc::rc::{Rc, Weak};

#[cfg(test)]
mod tests;

pub(super) struct FilePages {
    file: Weak<Content>,
    offset: u64,
    pub(super) lo: u64,
    pub(super) hi: u64,
}

impl Memory {
    /// Record only complete pages just copied from this private file and
    /// protected against writes. Store edits detach from weak identities.
    pub(crate) fn remember_file(&mut self, at: u64, len: u64, file: &Bytes, offset: u64) {
        let full = down(len.min((file.len() as u64).saturating_sub(offset)));
        let Ok(end) = extent(at, full) else { return };
        if self.parked != 0 || at < MAP_BASE || offset % PAGE != 0 {
            return;
        }
        // The entire prefix must belong to this fresh, private R/RX
        // mapping. No partial tail, zero fill or pre-existing alias qualifies.
        let Some(area) = self.areas.get(self.first(at)) else {
            return;
        };
        if area.lo > at
            || area.hi < end
            || !area.program_pages()
            || area.immutable
            || area.file != FileSnapshot::None
        {
            return;
        }
        self.last_file = Some(FilePages {
            file: Rc::downgrade(file),
            offset,
            lo: at,
            hi: end,
        });
        // The last-file hint is process-local and expires on replacement.
        // Fork needs only the current bytes at the identical address. Mark
        // each eligible span independently, without retaining its file.
        // If the two splits do not fit, keep the ordinary private copy.
        #[cfg(not(target_os = "orbita"))]
        if let Ok((first, last)) = self.split_range(at, end) {
            for a in &mut self.areas[first..last] {
                a.file = FileSnapshot::Clean;
            }
            self.merge(first, last);
        }
    }

    /// Reuse only the exact, still unmodified bytes of a single private
    /// mapping. All guest writes and kernel copies require writable leaves.
    /// Memory::change invalidates the hint before granting write access.
    pub(crate) fn remap_file(
        &mut self,
        at: u64,
        len: u64,
        prot: u32,
        file: &Bytes,
        offset: u64,
    ) -> Result<bool> {
        let Some(old) = &self.last_file else {
            return Ok(false);
        };
        let end = extent(at, len)?;
        if self.parked != 0
            || len % PAGE != 0
            || prot & 6 == 6
            || at < old.lo
            || end > old.hi
            || old.offset.checked_add(at - old.lo) != Some(offset)
            || !old.file.ptr_eq(&Rc::downgrade(file))
        {
            return Ok(false);
        }
        let Some(&area) = self.areas.get(self.first(at)) else {
            return Ok(false);
        };
        if area.lo > at
            || area.hi < end
            || area.prot & 2 != 0
            || !area.backed
            // MAP_FIXED replaces the mapping, including advice flags.
            || area.dont_fork
            || area.dont_dump
            || area.anonymous
            || area.immutable
            || area.noexec
            || area.shared.is_some()
        {
            return Ok(false);
        }
        self.protect(at, len, prot)?;
        Ok(true)
    }
}
