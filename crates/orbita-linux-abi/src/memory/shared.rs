//! File-backed and inherited MAP_SHARED ranges of one ELF address space.
//! Each area records an inode and file offset independently of the fd,
//! so close, rename, dup and descriptor reuse do not change its backing.
use super::{EINVAL, ENOMEM, MAP_BASE, MAP_CHUNK, Memory, PAGE, Result, extent};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Shared {
    // Zero denotes an anonymous shared mapping, inherited only by fork.
    pub(super) inode: u64,
    // At virtual address p the offset is p.wrapping_add(bias). The file
    // extent is checked once and the relation survives splitting an area.
    pub(super) bias: u64,
    pub(super) writable: bool,
    // An alias imported after exec must not later gain extra permissions
    // via mprotect or a second alias of the same shared pages.
    pub(super) ceiling: u32,
}

impl Memory {
    /// A Wayland client gives the compositor a readable open description.
    /// Copy only the requested bytes of that inode, from already committed
    /// and readable shared mappings of a stopped process in this family. The
    /// guest cannot use an address in a protocol message as a pointer.
    pub(crate) fn read_shared_range(
        &self, inode: u64, offset: u64, out: &mut [u8],
    ) -> Result<()> {
        self.read_shared_slice(inode, offset, out.len(), 0, out)
    }

    /// Validate every mapping in a shared buffer even when a compositor
    /// already owns unchanged pixels before and after the requested slice.
    pub(crate) fn read_shared_slice(
        &self, inode: u64, offset: u64, len: usize, first: usize, out: &mut [u8],
    ) -> Result<()> {
        if inode == 0 || offset.checked_add(len as u64).is_none() {
            return Err(EINVAL);
        }
        let last = first.checked_add(out.len()).filter(|&n| n <= len).ok_or(EINVAL)?;
        let mut pos = 0;
        while pos < len {
            let next = offset + pos as u64;
            let (address, n) = self.areas.iter().find_map(|a| {
                let shared = a.shared?;
                if shared.inode != inode || !a.backed || a.prot & shared.ceiling & 1 == 0 {
                    return None;
                }
                let start = a.lo.wrapping_add(shared.bias);
                let delta = next.checked_sub(start)?;
                if delta >= a.hi - a.lo { return None; }
                let address = a.lo + delta;
                Some((address, (a.hi - address).min((len - pos) as u64) as usize))
            }).ok_or(14)?;
            let start = pos.max(first);
            let end = (pos + n).min(last);
            if start < end {
                let source = address + (start - pos) as u64;
                let target = &mut out[start - first..end - first];
                if self.parked == 0 {
                    self.copy_out(source, target)?;
                } else {
                    // Never interpret a parked address in the active root.
                    // This range is fully inside one readable shared area
                    // selected by inode, offset, backing and rights above.
                    #[cfg(target_os = "uefi")]
                    for (i, chunk) in target.chunks_mut(MAP_CHUNK as usize).enumerate() {
                        let at = source + (i as u64) * MAP_CHUNK;
                        if !crate::context::read_parked(self.parked, at, chunk) {
                            return Err(14);
                        }
                    }
                    #[cfg(target_os = "orbita")]
                    return Err(14);
                    #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
                    self.copy_out(source, target)?;
                }
            }
            pos += n;
        }
        Ok(())
    }

    /// The in-memory file can be older than a writable mapping. Never
    /// substitute its contents for a live, inaccessible or partial mapping.
    pub(crate) fn has_shared_file(&self, inode: u64) -> bool {
        self.areas.iter().any(|area| area.shared.is_some_and(|s| s.inode == inode))
    }

    /// A read-only view of an O_RDWR file may still be promoted by
    /// mprotect. Treat it as a writer for F_SEAL_WRITE as well.
    pub(crate) fn shared_writable(&self, inode: u64) -> bool {
        self.areas.iter().any(|area| {
            area.shared.is_some_and(|s| s.inode == inode && s.writable && s.ceiling & 2 != 0)
        })
    }

    // Unlike the conservative seal check, this answers whether the
    // requested file pages currently overlap a writable shared mapping.
    // No mapping is created and neither mapping contents nor IDs are logged.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(crate) fn shared_writer_overlap(&self, inode: u64, start: u64, end: u64) -> bool {
        self.areas.iter().any(|a| {
            let Some(s) = a.shared else { return false };
            if inode == 0 || s.inode != inode || !s.writable || !a.backed || a.prot & 2 == 0 {
                return false;
            }
            let off = a.lo.wrapping_add(s.bias);
            off < end && off.checked_add(a.hi - a.lo).is_some_and(|hi| hi > start)
        })
    }

    /// Validate a page range before visiting its writable shared file spans.
    /// Holes are valid for munmap and MAP_FIXED replacement only.
    pub(crate) fn writebacks(
        &self,
        at: u64,
        len: u64,
        holes: bool,
    ) -> Result<impl Iterator<Item = (u64, u64, u64, u64)> + '_> {
        let end = extent(at, len)?;
        if !holes {
            self.checked(at, end - at, 0).map_err(|_| ENOMEM)?;
        }
        Ok(self.areas[self.first(at)..]
            .iter()
            .take_while(move |a| a.lo < end)
            .filter_map(move |a| {
                let s = a.shared?;
                if s.inode == 0 || !s.writable || !a.backed || a.prot & 2 == 0 {
                    return None;
                }
                let start = at.max(a.lo);
                let size = end.min(a.hi) - start;
                Some((s.inode, start.wrapping_add(s.bias), start, size))
            }))
    }

    /// Mark a fresh mapping shared and give any parts that overlap an
    /// existing mapping of the same inode the same underlying frames.
    /// On failure the caller discards the entire fresh mapping.
    #[cfg(test)]
    fn share(&mut self, at: u64, len: u64, inode: u64, offset: u64, writable: bool) -> Result<()> {
        self.share_with(at, len, inode, offset, writable, core::iter::empty())
    }

    pub(crate) fn share_with<'p>(
        &mut self,
        at: u64,
        len: u64,
        inode: u64,
        offset: u64,
        writable: bool,
        parked: impl Iterator<Item = &'p Self> + Clone,
    ) -> Result<()> {
        if self.parked != 0 {
            return Err(EINVAL);
        }
        let end = extent(at, len)?;
        if at < MAP_BASE || offset % PAGE != 0 || len % PAGE != 0 {
            return Err(EINVAL);
        }
        let limit = offset.checked_add(len).ok_or(EINVAL)?;
        self.checked(at, len, 0).map_err(|_| ENOMEM)?;
        let first = self.split(at);
        let last = self.split(end);
        let mut requested = 0;
        let mut ceiling = 7;
        for a in &self.areas[first..last] {
            requested |= a.prot;
            if a.shared.is_some()
                || a.anonymous
                || a.immutable
                || a.file != super::FileSnapshot::None
                || !a.backed
            {
                return Err(EINVAL);
            }
            if !writable && a.prot & 2 != 0 {
                return Err(13);
            }
        }
        if inode != 0 {
            let mut cursor = offset;
            while cursor < limit {
                let mut next = limit;
                let mut source = None;
                for a in &self.areas {
                    let Some(shared) = a.shared.filter(|s| s.inode == inode) else {
                        continue;
                    };
                    let start = a.lo.wrapping_add(shared.bias);
                    let stop = a.hi.wrapping_add(shared.bias);
                    if start <= cursor && cursor < stop {
                        if requested & !shared.ceiling != 0 {
                            return Err(13);
                        }
                        ceiling &= shared.ceiling;
                        source = Some((None, a.lo + (cursor - start)));
                        next = limit.min(stop);
                        break;
                    }
                    if start > cursor {
                        next = next.min(start);
                    }
                }
                // Reopening an inherited descriptor after exec replaces all
                // old mappings. The backing can still be live in another
                // stopped branch. Never use its address without both an
                // inode match and overlap in file offsets.
                if source.is_none() {
                    let mut denied = false;
                    'branches: for peer in parked.clone() {
                        if peer.parked == 0 {
                            return Err(EINVAL);
                        }
                        for area in &peer.areas {
                            let Some(shared) = area.shared.filter(|s| s.inode == inode) else {
                                continue;
                            };
                            let start = area.lo.wrapping_add(shared.bias);
                            let stop = area.hi.wrapping_add(shared.bias);
                            if start > cursor {
                                next = next.min(start);
                            } else if cursor < stop {
                                let allowed = area.prot & shared.ceiling & 3;
                                if !area.backed || requested == 0 || requested & !allowed != 0 {
                                    denied = true;
                                    continue;
                                }
                                ceiling &= allowed;
                                source = Some((Some(peer), area.lo + (cursor - start)));
                                next = next.min(stop);
                                break 'branches;
                            }
                        }
                    }
                    if denied && source.is_none() {
                        return Err(13);
                    }
                }
                if let Some((peer, source)) = source {
                    self.alias(peer, source, at + (cursor - offset), next - cursor)?;
                }
                cursor = next;
            }
        }
        for area in &mut self.areas[first..last] {
            area.shared = Some(Shared {
                inode,
                bias: offset.wrapping_sub(at),
                writable,
                ceiling,
            });
        }
        self.merge(first, last);
        Ok(())
    }

    pub(super) fn alias(
        &mut self,
        peer: Option<&Self>,
        source: u64,
        target: u64,
        length: u64,
    ) -> Result<()> {
        let mut copied = 0;
        while copied < length {
            let len = (length - copied).min(MAP_CHUNK);
            #[cfg(any(target_os = "orbita", target_os = "uefi"))]
            // SAFETY: this operation runs while every ELF thread is stopped.
            // Both addresses are checked committed guest pages, disjoint
            // from native allocations, and no Rust borrow enters them.
            if !unsafe {
                if let Some(other) = peer {
                    crate::context::alias_from(
                        other.parked,
                        source + copied,
                        target + copied,
                        len,
                    )
                } else {
                    crate::context::alias_range(0, source + copied, target + copied, len)
                }
            } {
                return Err(ENOMEM);
            }
            #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
            for i in (copied..copied + len).step_by(PAGE as usize) {
                let original = peer
                    .unwrap_or(self)
                    .pages
                    .get(&(source + i))
                    .ok_or(ENOMEM)?
                    .clone();
                *self.pages.get_mut(&(target + i)).ok_or(ENOMEM)? = original;
            }
            copied += len;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_slice_crosses_splits_but_rejects_unreadable_unchanged_pages_and_overflow() {
        let mut m = Memory::default();
        let at = m.allocate(3 * PAGE, PAGE, 3).unwrap();
        m.share(at, 3 * PAGE, 7, PAGE, true).unwrap();
        m.write(at + PAGE - 1, &[7, 8, 9]).unwrap();
        m.protect(at + PAGE, PAGE, 1).unwrap();
        let mut bytes = [0; 3];
        let len = (3 * PAGE - 8) as usize;
        let first = (PAGE - 5) as usize;
        m.read_shared_slice(7, PAGE + 4, len, first, &mut bytes).unwrap();
        assert_eq!(bytes, [7, 8, 9]);
        for (start, pos) in [(u64::MAX, 0), (PAGE, usize::MAX), (PAGE, len - 2)] {
            assert_eq!(m.read_shared_slice(7, start, len, pos, &mut bytes), Err(EINVAL));
        }
        m.protect(at + 2 * PAGE, PAGE, 0).unwrap();
        assert_eq!(m.read_shared_slice(7, PAGE + 4, len, first, &mut bytes), Err(14));
        m.protect(at + 2 * PAGE, PAGE, 1).unwrap();
        m.release(at, PAGE).unwrap();
        assert_eq!(m.read_shared_slice(7, PAGE + 4, len, first + 2, &mut bytes), Err(14));
    }

    #[test]
    fn overlapping_offsets_share_bytes_without_sharing_rights_or_lifetime() {
        let mut m = Memory::default();
        let data = m.allocate(3 * PAGE, PAGE, 3).unwrap();
        m.share(data, 3 * PAGE, 8, PAGE, true).unwrap();
        let peer = m.allocate(3 * PAGE, PAGE, 1).unwrap();
        m.share(peer, 3 * PAGE, 8, 0, false).unwrap();
        let independent = m.allocate(PAGE, PAGE, 3).unwrap();
        m.share(independent, PAGE, 9, PAGE, true).unwrap();
        m.write(data + PAGE - 1, &[11, 12, 13]).unwrap();
        assert_eq!(m.read(peer + 2 * PAGE - 1, 3).unwrap(), [11, 12, 13]);
        assert_eq!(m.read(peer, 1).unwrap(), [0]);
        assert_eq!(m.read(independent + PAGE - 1, 1).unwrap(), [0]);
        assert!(m.write(peer + PAGE, &[5]).is_err());
        assert_eq!(m.protect(peer, 3 * PAGE, 3), Err(13));
        m.release(data, PAGE).unwrap();
        assert_eq!(m.read(peer + 2 * PAGE - 1, 1).unwrap(), [11]);
        m.map(data, PAGE, 3).unwrap();
        assert_eq!(m.read(data + PAGE - 1, 1).unwrap(), [0]);
        let third = m.allocate(3 * PAGE, PAGE, 3).unwrap();
        m.share(third, 3 * PAGE, 8, PAGE, true).unwrap();
        m.write(third + PAGE - 1, &[41, 42, 43]).unwrap();
        assert_eq!(m.read(peer + 2 * PAGE - 1, 3).unwrap(), [41, 42, 43]);
        assert_eq!(m.read(data + PAGE, 2).unwrap(), [42, 43]);
    }

    #[test]
    fn child_writes_and_unmaps_only_the_shared_pages() {
        let mut parent = Memory::default();
        let a = parent.allocate(4 * PAGE, PAGE, 3).unwrap();
        parent.share(a, PAGE, 0, 0, true).unwrap();
        parent.share(a + PAGE, PAGE, 4, 0, true).unwrap();
        parent.share(a + 2 * PAGE, PAGE, 4, 0, true).unwrap();
        let mut child = parent.fork(1).unwrap();
        parent.exchange(&mut child).unwrap();
        parent.write(a, &[41]).unwrap();
        parent.write(a + PAGE, &[42]).unwrap();
        parent.write(a + 3 * PAGE, &[43]).unwrap();
        parent.release(a, 4 * PAGE).unwrap();
        parent.exchange(&mut child).unwrap();
        drop(child);
        assert_eq!(parent.read(a, 1).unwrap(), [41]);
        assert_eq!(parent.read(a + 2 * PAGE, 1).unwrap(), [42]);
        assert_eq!(parent.read(a + 3 * PAGE, 1).unwrap(), [0]);
    }

    #[test]
    fn imports_require_a_shared_file_match_and_never_upgrade_parked_pages() {
        let mut owner = Memory::default();
        let source = owner.allocate(3 * PAGE, PAGE, 3).unwrap();
        owner.share(source, PAGE, 7, PAGE, true).unwrap();
        owner.share(source + PAGE, PAGE, 0, 0, true).unwrap();
        owner.write(source, b"s").unwrap();
        owner.write(source + PAGE, b"a").unwrap();
        owner.write(source + 2 * PAGE, b"p").unwrap();
        owner.protect(source, PAGE, 1).unwrap();
        let parked = owner.fork(1).unwrap();
        let mut guest = Memory::default();
        let target = guest.allocate(PAGE, PAGE, 3).unwrap();
        assert_eq!(
            guest.share_with(target, PAGE, 7, PAGE, true, [&owner].into_iter()),
            Err(EINVAL)
        );
        assert_eq!(
            guest.share_with(target, PAGE, 7, PAGE, true, [&parked].into_iter()),
            Err(13)
        );
        assert_eq!(guest.read(target, 1).unwrap(), [0]);
        guest.protect(target, PAGE, 1).unwrap();
        guest
            .share_with(target, PAGE, 7, PAGE, true, [&parked].into_iter())
            .unwrap();
        assert_eq!(guest.read(target, 1).unwrap(), b"s");
        assert_eq!(guest.protect(target, PAGE, 3), Err(13));
        let new = guest.allocate(PAGE, PAGE, 3).unwrap();
        assert_eq!(guest.share(new, PAGE, 7, PAGE, true), Err(13));
        for (inode, offset) in [(8, PAGE), (7, 0), (0, 0)] {
            let at = guest.allocate(PAGE, PAGE, 3).unwrap();
            guest
                .share_with(at, PAGE, inode, offset, true, [&parked].into_iter())
                .unwrap();
            assert_eq!(guest.read(at, 1).unwrap(), [0]);
        }
        drop(parked);
        drop(owner);
        assert_eq!(guest.read(target, 1).unwrap(), b"s");
    }

    #[test]
    fn sharing_rejects_bad_offsets_holes_permissions_and_replacement() {
        let mut m = Memory::default();
        let a = m.allocate(PAGE, PAGE, 3).unwrap();
        assert_eq!(m.share(a, PAGE, 1, 0, false), Err(13));
        assert_eq!(m.share(a, PAGE, 1, 42, true), Err(EINVAL));
        assert_eq!(
            m.share(a, PAGE, 1, 0u64.wrapping_sub(PAGE), true),
            Err(EINVAL)
        );
        assert_eq!(m.share(a, 2 * PAGE, 1, 0, true), Err(ENOMEM));
        m.share(a, PAGE, 1, 0, true).unwrap();
        assert_eq!(m.share(a, PAGE, 2, 0, true), Err(EINVAL));
    }
}
