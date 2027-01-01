//! Resize one stopped, private anonymous Linux mapping. A live mapping is
//! never used as temporary writable storage, even when its current rights
//! would permit that. No guest address is dereferenced by this module.
use super::{
    Area, EFAULT, EINVAL, ENOMEM, FileSnapshot, MAP_CHUNK, Memory, PAGE, Result, extent, up,
};

const MAYMOVE: u64 = 1;
const UNSUPPORTED: i32 = 95;

impl Memory {
    /// Linux mremap without FIXED, DONTUNMAP or the shared old_size=0 form.
    pub(crate) fn mremap(&mut self, at: u64, old: u64, new: u64, flags: u64) -> Result<u64> {
        if self.parked != 0 || at % PAGE != 0 || old == 0 || new == 0 || flags & !MAYMOVE != 0 {
            return Err(EINVAL);
        }
        let old = up(old).ok_or(EINVAL)?;
        let new = up(new).ok_or(EINVAL)?;
        let end = extent(at, old).map_err(|_| EFAULT)?;
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        self.prepare_thread_resize(at, end)?;
        let &source = self.areas.get(self.first(at)).ok_or(EFAULT)?;
        if source.lo > at || source.hi < end {
            // Do not cross a hole or inherit the rights of a different VMA.
            return Err(EFAULT);
        }
        if !source.anonymous
            || source.shared.is_some()
            || source.immutable
            || source.file != FileSnapshot::None
            || (!source.backed && source.prot != 0)
        {
            return Err(UNSUPPORTED);
        }
        if source.prot & 6 == 6 || source.noexec && source.prot & 4 != 0 {
            return Err(13);
        }
        if new == old {
            return Ok(at);
        }
        if new < old {
            self.retire_private(source, at + new, old - new)?;
            return Ok(at);
        }

        // Adjacent pages of another allocation may have merged into the
        // same Area. Only a real hole immediately after old_size is ours.
        if let Ok(target) = extent(at, new)
            && self
                .areas
                .get(self.first(end))
                .is_none_or(|next| next.lo >= target)
        {
            self.areas.try_reserve(3).map_err(|_| ENOMEM)?;
            self.map(end, new - old, source.prot)?;
            self.inherit_private(end, target, source);
            return Ok(at);
        }
        if flags & MAYMOVE == 0 {
            return Err(ENOMEM);
        }
        // The page API cannot read an existing PROT_NONE page. A never
        // populated reservation, on the other hand, has no bytes to copy.
        if source.backed && (source.prot == 0 || old > MAP_CHUNK) {
            return Err(UNSUPPORTED);
        }
        // Reserve metadata for a fresh VMA, two cuts at each end of the
        // original and destination ranges, and the final permission change.
        self.areas.try_reserve(7).map_err(|_| ENOMEM)?;
        let temporary = if source.backed { 3 } else { 0 };
        let dest = self.allocate(new, PAGE, temporary)?;
        let mut publish = || -> Result<()> {
            if source.backed {
                self.copy_private(at, dest, old)?;
                if source.prot != temporary {
                    // No code is executable during the writable copy phase.
                    self.protect(dest, new, source.prot)?;
                }
            }
            // No more fallible work after retiring the original.
            self.retire_private(source, at, old)
        };
        if let Err(e) = publish() {
            self.release(dest, new)?;
            return Err(e);
        }
        self.inherit_private(dest, dest + new, source);
        Ok(dest)
    }

    // Transfer only the original pages. The committed extension is zeroed
    // by the page allocator, and an untouched reservation stays sparse.
    #[inline(never)]
    fn copy_private(&mut self, from: u64, to: u64, len: u64) -> Result<()> {
        let mut page = [0; PAGE as usize];
        for offset in (0..len).step_by(PAGE as usize) {
            self.copy_out(from + offset, &mut page)?;
            self.write(to + offset, &page)?;
        }
        Ok(())
    }

    fn retire_private(&mut self, source: Area, at: u64, len: u64) -> Result<()> {
        // RELEASE is atomic for one chunk. A later chunk can fail after
        // physical frames from an earlier one have already been returned.
        // Never start such a transaction on pages containing caller data.
        if source.backed && len > MAP_CHUNK {
            return Err(UNSUPPORTED);
        }
        let first = self.first(at);
        if let Err(error) = self.release(at, len) {
            self.merge(first, self.first(at + len));
            return Err(error);
        }
        Ok(())
    }

    fn inherit_private(&mut self, at: u64, end: u64, source: Area) {
        // map() and protect() may have coalesced an unrelated neighbour.
        // Restore attributes only inside the freshly allocated interval.
        let first = self.split(at);
        let last = self.split(end);
        for area in &mut self.areas[first..last] {
            area.anonymous = true;
            area.name = source.name;
            area.dont_fork = source.dont_fork;
            area.wipe_on_fork = source.wipe_on_fork;
            area.dont_dump = source.dont_dump;
            area.noexec = source.noexec;
        }
        self.merge(first, last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::MAP_BASE;
    #[cfg(not(feature = "tools"))]
    use crate::context::{COMMIT, PROTECT, RELEASE};

    const P: u64 = MAP_BASE + PAGE;
    const DEST: u64 = P + 2 * PAGE;

    fn blocked(prot: u32) -> Memory {
        let mut m = Memory::default();
        m.map(P, 2 * PAGE, 3).unwrap();
        m.anonymous(P, PAGE).unwrap();
        m.put(P, 41).unwrap();
        m.put(P + PAGE, 61).unwrap();
        m.protect(P, PAGE, prot).unwrap();
        m
    }

    fn original(m: &Memory) {
        assert_eq!(m.word(P), Ok(41));
        assert_eq!(m.word(P + PAGE), Ok(61));
        assert_eq!(m.word(DEST), Err(EFAULT));
        assert_eq!(m.pages.len(), 2);
        assert_eq!(m.areas.len(), 2);
        assert!(m.areas[0].anonymous);
        assert!(!m.areas[1].anonymous);
    }

    #[test]
    fn failed_commit_removes_all_temporary_chunks() {
        let mut m = blocked(3);
        let new = MAP_CHUNK + PAGE;
        for extra in [0, 1, (MAP_CHUNK / PAGE) as usize] {
            m.budget = Some(2 + extra);
            assert_eq!(m.mremap(P, PAGE, new, MAYMOVE), Err(ENOMEM));
            original(&m);
        }
        m.budget = None;
        assert_eq!(m.mremap(P, PAGE, new, MAYMOVE), Ok(DEST));
        assert_eq!(m.word(DEST), Ok(41));
        assert_eq!(m.word(DEST + new - 8), Ok(0));
        assert_eq!(m.word(P + PAGE), Ok(61));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn allocation_protection_and_source_release_failure_preserve_old_mapping() {
        type Probe = fn(u64, u64, u64, u32) -> bool;
        for probe in [
            (|op, at, _, _| op != COMMIT || at != DEST) as Probe,
            |op, at, _, _| op != PROTECT || at != DEST,
            |op, at, _, _| op != RELEASE || at != P,
        ] {
            let mut m = blocked(1);
            m.page_probe = Some(probe);
            assert_eq!(m.mremap(P, PAGE, PAGE * 2, MAYMOVE), Err(ENOMEM));
            original(&m);
            assert_eq!(m.put(P, 0), Err(EFAULT));
            m.page_probe = None;
            assert_eq!(m.mremap(P, PAGE, PAGE * 2, MAYMOVE), Ok(DEST));
            assert_eq!(m.word(DEST), Ok(41));
            assert_eq!(m.put(DEST, 0), Err(EFAULT));
        }
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn failed_shrink_undoes_both_metadata_splits() {
        let mut m = Memory::default();
        m.map(P, 4 * PAGE, 3).unwrap();
        m.anonymous(P, 4 * PAGE).unwrap();
        m.put(P + 2 * PAGE, 81).unwrap();
        m.page_probe = Some(|op, _, _, _| op != RELEASE);
        assert_eq!(m.mremap(P + PAGE, 2 * PAGE, PAGE, 0), Err(ENOMEM));
        assert_eq!(m.areas.len(), 1);
        assert_eq!(m.word(P + 2 * PAGE), Ok(81));
        assert_eq!(m.pages.len(), 4);
    }

    #[test]
    fn backed_none_and_unpopulated_reservations_are_distinct() {
        let mut m = blocked(0);
        assert_eq!(m.mremap(P, PAGE, 2 * PAGE, MAYMOVE), Err(UNSUPPORTED));
        assert_eq!(m.word(P), Err(EFAULT));
        m.protect(P, PAGE, 3).unwrap();
        original(&m);
        let mut m = Memory::default();
        let old = MAP_CHUNK + PAGE;
        m.map(P, old, 0).unwrap();
        m.anonymous(P, old).unwrap();
        m.map(P + old, PAGE, 3).unwrap();
        let dest = m.mremap(P, old, old + PAGE, MAYMOVE).unwrap();
        assert_ne!(dest, P);
        assert_eq!(m.pages.len(), 1);
        assert_eq!(m.protect(P, PAGE, 3), Err(ENOMEM));
        m.protect(dest + old, PAGE, 3).unwrap();
        assert_eq!(m.word(dest + old), Ok(0));
    }

    #[test]
    fn only_private_memory_of_the_stopped_root_can_move() {
        let mut m = blocked(3);
        assert_eq!(
            m.mremap(P + PAGE, PAGE, 2 * PAGE, MAYMOVE),
            Err(UNSUPPORTED)
        );
        original(&m);
        let mut parked = m.fork(1).unwrap();
        assert_eq!(parked.mremap(P, PAGE, 2 * PAGE, MAYMOVE), Err(EINVAL));
        original(&m);
        assert_eq!(m.mremap(P, PAGE, 2 * PAGE, MAYMOVE), Ok(DEST));
        m.put(DEST, 90).unwrap();
        m.exchange(&mut parked).unwrap();
        original(&m);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn exec_is_restored_only_after_copying_and_no_writable_code_is_created() {
        let mut m = blocked(5);
        m.page_probe = Some(|op, at, _, prot| {
            assert_ne!(prot & 6, 6);
            if op == COMMIT {
                assert_eq!((at, prot), (DEST, 3));
            }
            if op == PROTECT {
                assert_eq!((at, prot), (DEST, 5));
            }
            true
        });
        assert_eq!(m.mremap(P, PAGE, PAGE * 2, MAYMOVE), Ok(DEST));
        assert!(m.executable_at(DEST));
        assert!(m.executable_at(DEST + PAGE));
        assert_eq!(m.put(DEST, 0), Err(EFAULT));
        assert_eq!(m.word(DEST), Ok(41));
        assert_eq!(m.word(P + PAGE), Ok(61));
    }

    #[test]
    fn wipe_on_fork_survives_relocation_and_subsequent_in_place_growth() {
        let mut m = blocked(3);
        m.advise(P, PAGE, 18).unwrap();
        let dest = m.mremap(P, PAGE, 2 * PAGE, MAYMOVE).unwrap();
        assert_eq!(m.mremap(dest, 2 * PAGE, 3 * PAGE, 0), Ok(dest));
        m.put(dest + PAGE, 42).unwrap();
        m.put(dest + 2 * PAGE, 43).unwrap();
        let mut child = m.fork(1).unwrap();
        m.exchange(&mut child).unwrap();
        assert_eq!(m.word(P + PAGE), Ok(61));
        for i in 0..3 {
            assert_eq!(m.word(dest + i * PAGE), Ok(0));
        }
        m.exchange(&mut child).unwrap();
        for i in 0..3 {
            assert_eq!(m.word(dest + i * PAGE), Ok(41 + i));
        }
    }

    #[test]
    fn oversized_reclamation_never_partially_discards_live_data() {
        let mut m = Memory::default();
        let len = MAP_CHUNK + 2 * PAGE;
        m.map(P, len, 3).unwrap();
        m.anonymous(P, len).unwrap();
        m.put(P + MAP_CHUNK, 88).unwrap();
        assert_eq!(m.mremap(P, len - PAGE, len, MAYMOVE), Err(UNSUPPORTED));
        assert_eq!(m.mremap(P, len, PAGE, 0), Err(UNSUPPORTED));
        assert_eq!(m.word(P + MAP_CHUNK), Ok(88));
        // In-place growth does not retire pages, so it needs no such limit.
        assert_eq!(m.mremap(P, len, len + PAGE, 0), Ok(P));
        assert_eq!(m.word(P + len), Ok(0));
    }
}
