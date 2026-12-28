//! Private pages of the active ELF image. A read-only page can only be
//! borrowed from a stopped sibling running the same unchanged file object.
//! The loader detaches it before making it writable or inaccessible.
#[cfg(all(not(feature = "tools"), not(target_os = "uefi")))]
use crate::prelude::*;
use super::{EINVAL, ENOMEM, MAP_BASE, MAP_CHUNK, Memory, PAGE, Result, extent};
use crate::store::Bytes;
use alloc::rc::{Rc, Weak};

#[derive(Clone)]
pub(super) struct Program {
    // Store uses checked copy-on-write for writes. Weak identity expires on replace
    // or modification without pinning the content of a previous executable.
    image: Weak<crate::store::Content>,
    base: u64,
}

impl Memory {
    fn eligible(&self, start: u64, len: u64, prot: u32, borrowed: bool) -> Option<u64> {
        let end = extent(start, len).ok()?;
        if start < MAP_BASE || len % PAGE != 0 || !matches!(prot, 1 | 5) {
            return None;
        }
        self.checked(start, len, 1).ok()?;
        self.areas[self.first(start)..]
            .iter()
            .take_while(|a| a.lo < end)
            .all(|a| a.prot == prot && a.program_pages() && (!borrowed || a.immutable))
            .then_some(end)
    }

    /// Identify a matching read-only span in a stopped process. Matching
    /// only a path, inode or virtual address would allow stale data reuse.
    pub(crate) fn program_source(
        &self,
        file: &Bytes,
        offset: u64,
        len: u64,
        prot: u32,
    ) -> Option<u64> {
        let image = self.program.as_ref()?;
        if self.parked == 0 || !image.image.ptr_eq(&Rc::downgrade(file)) {
            return None;
        }
        let start = image.base.checked_add(offset)?;
        self.eligible(start, len, prot, true)?;
        Some(start)
    }

    fn mark_program(&mut self, start: u64, end: u64) {
        let first = self.split(start);
        let last = self.split(end);
        for area in &mut self.areas[first..last] {
            area.immutable = true;
            area.file = super::FileSnapshot::None;
        }
        self.merge(first, last);
    }

    /// Record complete file pages of the newly loaded program. Kernels
    /// without PRIVATE_COPY keep the conventional private mappings.
    pub(crate) fn freeze_program(
        &mut self,
        file: &Bytes,
        base: u64,
        offset: u64,
        len: u64,
        prot: u32,
    ) {
        let Some(start) = base.checked_add(offset) else {
            return;
        };
        let Some(end) = self.eligible(start, len, prot, false) else {
            return;
        };
        if self.parked != 0 || base < MAP_BASE || base % PAGE != 0 {
            return;
        }
        if let Some(image) = &self.program {
            if image.base != base || !image.image.ptr_eq(&Rc::downgrade(file)) {
                return;
            }
        } else {
            // Imported pages were already checked when the source was
            // loaded. Probe only a fresh, uniquely owned, read-only page.
            #[cfg(any(target_os = "orbita", target_os = "uefi"))]
            if !self.areas[self.first(start)].immutable
                // SAFETY: the just-loaded executable has not started and
                // the loader holds no references to its sparse mappings.
                && !unsafe { crate::context::private_copy(start, PAGE) }
            {
                return;
            }
            self.program = Some(Program {
                image: Rc::downgrade(file),
                base,
            });
        }
        self.mark_program(start, end);
    }

    /// Import into an uncommitted part of the new image. On failure the
    /// loader discards this whole not-yet-runnable executable.
    pub(crate) fn import_program(
        &mut self,
        peer: &Self,
        source: u64,
        target: u64,
        len: u64,
        prot: u32,
    ) -> Result<()> {
        let end = extent(target, len)?;
        if self.parked != 0
            || peer.parked == 0
            || target < MAP_BASE
            || peer.eligible(source, len, prot, true).is_none()
            || self.checked(target, len, 0).is_err()
            || self.areas[self.first(target)..]
                .iter()
                .take_while(|a| a.lo < end)
                .any(|a| {
                    a.backed || a.prot != 0 || a.immutable || a.shared.is_some()
                        || a.anonymous || a.noexec
                })
        {
            return Err(EINVAL);
        }
        let mut copied = 0;
        while copied < len {
            let dst = target + copied;
            #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
            let n = (len - copied).min(MAP_CHUNK - dst % MAP_CHUNK);
            #[cfg(any(feature = "tools", target_os = "orbita"))]
            let n = (len - copied).min(MAP_CHUNK);
            #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
            self.import_program_chunk(peer, source + copied, dst, n, prot)?;
            #[cfg(any(feature = "tools", target_os = "orbita"))]
            {
                self.protect(dst, n, prot)?;
                self.mark_program(dst, dst + n);
                self.alias(Some(peer), source + copied, dst, n)?;
            }
            copied += n;
        }
        Ok(())
    }

    // The source must consist of unchanged program leaves, and the target
    // must be the exact deferred area whose identity the caller checked.
    #[cfg(all(feature = "demand-reuse", not(any(feature = "tools", target_os = "orbita"))))]
    pub(super) fn import_primary_chunk(
        &mut self,
        peer: &Self,
        source: u64,
        target: u64,
        len: u64,
        prot: u32,
    ) -> Result<()> {
        let end = extent(target, len)?;
        let dest = self.areas.get(self.first(target)).ok_or(EINVAL)?;
        if self.parked != 0 || peer.parked == 0 || target < MAP_BASE
            || len > MAP_CHUNK - target % MAP_CHUNK
            || len > MAP_CHUNK - source % MAP_CHUNK
            || peer.eligible(source, len, prot, true).is_none()
            || dest.lo > target || dest.hi < end || dest.prot != prot
            || !dest.deferred_primary()
        {
            return Err(EINVAL);
        }
        self.import_program_chunk(peer, source, target, len, prot)
    }

    #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
    fn import_program_chunk(
        &mut self,
        peer: &Self,
        source: u64,
        target: u64,
        len: u64,
        prot: u32,
    ) -> Result<()> {
        // A successful publication must always be visible to release()
        // during image rollback, even if the next table cannot be created.
        self.areas.try_reserve(2).map_err(|_| ENOMEM)?;
        #[cfg(target_os = "uefi")]
        {
            let mapping = crate::kernel::ProgramMapping::Exec {
                slot: peer.parked,
                source,
                target,
            };
            if !crate::context::map_program(mapping, len, prot) {
                return Err(ENOMEM);
            }
        }
        #[cfg(not(target_os = "uefi"))]
        {
            let pages = (len / PAGE) as usize;
            #[cfg(test)]
            if self.budget.is_some_and(|b| b < self.pages.len() + pages) {
                return Err(ENOMEM);
            }
            if self.pages.range(target..target + len).next().is_some()
                || peer.pages.range(source..source + len).count() != pages
            {
                return Err(EINVAL);
            }
            for (&at, page) in peer.pages.range(source..source + len) {
                self.pages.insert(target + (at - source), page.clone());
            }
        }
        let first = self.split(target);
        let last = self.split(target + len);
        for area in &mut self.areas[first..last] {
            area.backed = true;
            self.resident.add(area.hi - area.lo);
            area.prot = prot;
            area.immutable = true;
        }
        self.merge(first, last);
        Ok(())
    }

    pub(super) fn private_program(&mut self, start: u64, end: u64) -> Result<()> {
        #[cfg(any(target_os = "orbita", target_os = "uefi"))]
        {
            let mut at = start;
            while at < end {
                let size = (end - at).min(MAP_CHUNK);
                // SAFETY: every leaf is still read-only. The guest is
                // stopped and no references into the image are live.
                if !unsafe { crate::context::private_copy(at, size) } {
                    return Err(ENOMEM);
                }
                at += size;
            }
        }
        #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
        {
            let mut plan = Vec::new();
            for (&at, page) in self.pages.range(start..end) {
                if Rc::strong_count(page) > 1 {
                    #[cfg(test)]
                    if self
                        .budget
                        .is_some_and(|n| n <= self.pages.len() + plan.len())
                    {
                        return Err(ENOMEM);
                    }
                    plan.try_reserve(1).map_err(|_| ENOMEM)?;
                    plan.push((at, Rc::new(core::cell::RefCell::new(page.borrow().clone()))));
                }
            }
            for (at, fresh) in plan {
                *self.pages.get_mut(&at).expect("validated image page") = fresh;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Image, tests::sample};

    fn program(size: u64) -> Bytes {
        let mut data = sample();
        data.resize(size as usize, 0x45);
        for at in [96, 104] {
            data[at..at + 8].copy_from_slice(&size.to_le_bytes());
        }
        Rc::new(data.into())
    }

    fn load(file: &Bytes) -> (Memory, u64) {
        let mut vm = Memory::default();
        let (image, n) = Image::parse(file)
            .unwrap()
            .load_program(file, &mut vm, core::iter::empty())
            .unwrap();
        assert_eq!(n, 0);
        (vm, image.base)
    }

    #[test]
    fn exec_reuses_matching_pages_at_a_different_base_and_excludes_the_tail() {
        let file = program(2 * PAGE + 10);
        let (mut parent, base) = load(&file);
        let parked = parent.fork(1).unwrap();
        let mut child = Memory::default();
        child.allocate(4 * PAGE, PAGE, 3).unwrap();
        let (exe, n) = Image::parse(&file)
            .unwrap()
            .load_program(&file, &mut child, [&parked].into_iter())
            .unwrap();
        assert_ne!(base, exe.base);
        assert_eq!(n, 2 * PAGE);
        for offset in [0, PAGE, 2 * PAGE] {
            assert_eq!(
                Rc::ptr_eq(
                    &parent.pages[&(base + offset)],
                    &child.pages[&(exe.base + offset)]
                ),
                offset < 2 * PAGE
            );
        }
        assert_eq!(child.read(exe.base + 2 * PAGE + 9, 2).unwrap(), [0x45, 0]);
        assert!(child.write(exe.base, b"x").is_err());
        child.protect(exe.base, PAGE, 3).unwrap();
        child.write(exe.base, b"x").unwrap();
        assert_eq!(parent.read(base, 1).unwrap(), [0x7f]);
        assert!(Rc::ptr_eq(
            &parent.pages[&(base + PAGE)],
            &child.pages[&(exe.base + PAGE)]
        ));
        drop(parent);
        drop(parked);
        child.protect(exe.base + PAGE, PAGE, 3).unwrap();
        child.write(exe.base + PAGE, b"y").unwrap();
        assert_eq!(child.read(exe.base + PAGE, 1).unwrap(), b"y");
    }

    #[test]
    fn private_writes_after_fork_or_prot_none_cannot_reach_the_original_or_be_reused() {
        let file = program(2 * PAGE);
        let (mut active, base) = load(&file);
        let parked = active.fork(1).unwrap();
        assert!(Rc::ptr_eq(&active.pages[&base], &parked.pages[&base]));
        assert_eq!(
            active.share_with(base, PAGE, 7, 0, true, core::iter::empty()),
            Err(EINVAL)
        );
        active.protect(base + PAGE, PAGE, 0).unwrap();
        assert!(active.read(base + PAGE, 1).is_err());
        active.protect(base, 2 * PAGE, 3).unwrap();
        active.write(base, b"x").unwrap();
        active.write(base + PAGE, b"y").unwrap();
        assert_eq!(parked.read(base, 1).unwrap(), [0x7f]);
        assert_eq!(parked.read(base + PAGE, 1).unwrap(), [0x45]);
        active.protect(base, 2 * PAGE, 5).unwrap();
        let modified = active.fork(2).unwrap();
        assert_eq!(modified.program_source(&file, 0, PAGE, 5), None);
        assert_eq!(modified.program_source(&file, PAGE, PAGE, 5), None);
    }

    #[test]
    fn private_copy_oom_and_invalid_ranges_keep_every_original_page_read_only() {
        let file = program(2 * PAGE);
        let (mut active, base) = load(&file);
        let parked = active.fork(1).unwrap();
        active.budget = Some(active.pages.len() + 1);
        assert_eq!(active.protect(base, 2 * PAGE, 3), Err(ENOMEM));
        assert_eq!(active.protect(base, 2 * PAGE, 0), Err(ENOMEM));
        assert_eq!(active.protect(base, 3 * PAGE, 3), Err(ENOMEM));
        for address in [base, base + PAGE] {
            assert!(Rc::ptr_eq(&active.pages[&address], &parked.pages[&address]));
            assert!(active.write(address, b"x").is_err());
            assert_eq!(active.read(address, 1), parked.read(address, 1));
        }
        active.budget = None;
        active.protect(base, 2 * PAGE, 3).unwrap();
        active.write(base, b"x").unwrap();
        assert_eq!(parked.read(base, 1).unwrap(), [0x7f]);
    }

    #[test]
    fn file_identity_active_peer_rights_offsets_and_replaced_pages_are_checked() {
        let mut file = program(3 * PAGE);
        let (mut active, base) = load(&file);
        let parked = active.fork(1).unwrap();
        let clone = Rc::new(file.to_vec().into());
        assert_eq!(active.program_source(&file, 0, PAGE, 5), None);
        assert_eq!(parked.program_source(&file, 0, PAGE, 5), Some(base));
        assert_eq!(parked.program_source(&clone, 0, PAGE, 5), None);
        for (start, length, rights) in [
            (0, PAGE, 3),
            (0, PAGE, 1),
            (0, PAGE + 1, 5),
            (1, PAGE, 5),
            (u64::MAX, PAGE, 5),
            (2 * PAGE, 2 * PAGE, 5),
        ] {
            assert_eq!(parked.program_source(&file, start, length, rights), None);
        }
        active.release(base + PAGE, PAGE).unwrap();
        let hole = active.fork(2).unwrap();
        assert_eq!(hole.program_source(&file, 0, 3 * PAGE, 5), None);
        active.map(base + PAGE, PAGE, 5).unwrap();
        let remapped = active.fork(3).unwrap();
        assert_eq!(remapped.program_source(&file, 0, 3 * PAGE, 5), None);
        crate::store::edit(&mut file).unwrap()[128] = 0x84;
        assert_eq!(parked.program_source(&file, 0, PAGE, 5), None);
        let mut isolated = Memory::default();
        let (image, n) = Image::parse(&file)
            .unwrap()
            .load_program(&file, &mut isolated, [&parked].into_iter())
            .unwrap();
        assert_eq!(n, 0);
        assert_eq!(isolated.read(image.entry, 1).unwrap(), [0x84]);
        assert_eq!(parked.read(base + 128, 1).unwrap(), [0xcc]);
    }

    #[test]
    fn failed_import_discards_every_partial_mapping_before_retry() {
        let file = program(MAP_CHUNK + PAGE);
        let (mut active, base) = load(&file);
        let parked = active.fork(1).unwrap();
        let mut guest = Memory::default();
        guest.budget = Some((MAP_CHUNK / PAGE) as usize);
        assert!(
            Image::parse(&file)
                .unwrap()
                .load_program(&file, &mut guest, [&parked].into_iter())
                .is_err()
        );
        assert!(guest.pages.is_empty());
        assert!(guest.areas.is_empty());
        assert_eq!(Rc::strong_count(&parked.pages[&base]), 2);
        guest.budget = None;
        let (image, n) = Image::parse(&file)
            .unwrap()
            .load_program(&file, &mut guest, [&parked].into_iter())
            .unwrap();
        assert_eq!(n, MAP_CHUNK + PAGE);
        assert_eq!(guest.read(image.base + MAP_CHUNK, 1).unwrap(), [0x45]);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn direct_import_records_only_the_successful_prefix_on_table_shortage() {
        let file = program(2 * PAGE);
        let (mut parent, base) = load(&file);
        let parked = parent.fork(1).unwrap();
        let mut guest = Memory::default();
        let dst = MAP_BASE + MAP_CHUNK - PAGE;
        guest.map(dst - PAGE, 4 * PAGE, 0).unwrap();
        // A temporary private commit would fail even on the first page.
        guest.page_probe = Some(|op, _, _, _| op != crate::context::COMMIT);
        guest.budget = Some(1);
        assert_eq!(
            guest.import_program(&parked, base, dst, 2 * PAGE, 5),
            Err(ENOMEM)
        );
        assert!(guest.executable_at(dst));
        assert!(guest.write(dst, b"x").is_err());
        assert!(guest.areas[guest.first(dst)].immutable);
        assert!(Rc::ptr_eq(&guest.pages[&dst], &parent.pages[&base]));
        assert_eq!(Rc::strong_count(&parent.pages[&base]), 3);
        for at in [dst - PAGE, dst + PAGE, dst + 2 * PAGE] {
            assert!(!guest.areas[guest.first(at)].backed);
            assert!(!guest.pages.contains_key(&at));
        }
        guest.release(dst, 2 * PAGE).unwrap();
        assert!(guest.pages.is_empty());
        assert_eq!(Rc::strong_count(&parent.pages[&base]), 2);
        assert_eq!(Rc::strong_count(&parent.pages[&(base + PAGE)]), 2);
        guest.map(dst, 2 * PAGE, 0).unwrap();
        guest.budget = None;
        guest.import_program(&parked, base, dst, 2 * PAGE, 5).unwrap();
        assert_eq!(guest.eligible(dst, 2 * PAGE, 5, true), Some(dst + 2 * PAGE));
        assert_eq!(guest.areas.len(), 3);
    }

    #[test]
    fn fork_exchange_and_replacement_cannot_modify_a_siblings_program_pages() {
        let file = program(3 * PAGE);
        let (mut live, base) = load(&file);
        let mut parked = live.fork(1).unwrap();
        live.exchange(&mut parked).unwrap();
        assert!(live.write(base, b"x").is_err());
        live.protect(base, PAGE, 3).unwrap();
        live.write(base, b"x").unwrap();
        live.exchange(&mut parked).unwrap();
        assert_eq!(live.read(base, 1).unwrap(), [0x7f]);
        let middle = base + PAGE;
        live.protect(middle, PAGE, 0).unwrap();
        live.protect(middle, PAGE, 3).unwrap();
        live.write(middle, b"y").unwrap();
        let last = base + 2 * PAGE;
        live.release(last, PAGE).unwrap();
        live.map(last, PAGE, 3).unwrap();
        live.write(last, b"z").unwrap();
        live.exchange(&mut parked).unwrap();
        assert_eq!(live.read(base, 1).unwrap(), b"x");
        assert_eq!(live.read(middle, 1).unwrap(), [0x45]);
        assert_eq!(live.read(last, 1).unwrap(), [0x45]);
        assert_eq!(parked.program_source(&file, 0, PAGE, 5), Some(base));
        assert_eq!(parked.program_source(&file, PAGE, PAGE, 5), None);
        assert_eq!(parked.program_source(&file, 2 * PAGE, PAGE, 5), None);
    }

    #[test]
    fn writable_and_bss_segments_never_acquire_aliases() {
        // Separate execute and write access, just as in a desktop image.
        // The text segment has a page of BSS and the data segment has
        // exactly one fully file-backed, writable page.
        let mut file = program(PAGE);
        let data = crate::store::edit(&mut file).unwrap();
        data.resize((2 * PAGE) as usize, 0x46);
        data[56] = 2;
        data[24..32].copy_from_slice(&192u64.to_le_bytes());
        data[104..112].copy_from_slice(&(2 * PAGE).to_le_bytes());
        data[120..176].fill(0);
        data[120] = 1;
        data[124] = 6;
        for (at, value) in [(128, PAGE), (136, 2 * PAGE), (152, PAGE), (160, PAGE), (168, PAGE)] {
            data[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let (mut active, base) = load(&file);
        assert!(active.program.is_none());
        let parked = active.fork(1).unwrap();
        for page in [base, base + PAGE, base + 2 * PAGE] {
            assert!(!Rc::ptr_eq(&active.pages[&page], &parked.pages[&page]));
        }
        assert_eq!(parked.word(base + PAGE), Ok(0));
        active.write(base + 2 * PAGE, b"x").unwrap();
        assert_eq!(parked.read(base + 2 * PAGE, 1).unwrap(), [0x46]);
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn a_writable_executable_segment_cannot_be_published() {
        let mut file = program(PAGE);
        crate::store::edit(&mut file).unwrap()[68] = 7;
        let mut vm = Memory::default();
        let result = Image::parse(&file)
            .unwrap()
            .load_program(&file, &mut vm, core::iter::empty());
        assert!(matches!(result, Err("memory protection failed")));
        assert!(vm.program.is_none());
        assert!(vm.areas.iter().all(|a| a.prot & 6 != 6));
    }
}
