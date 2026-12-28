//! Install image bytes only in a fresh private reservation. This is a
//! kernel-only operation. No guest address is used as the source buffer.
use super::{EINVAL, ENOMEM, MAP_BASE, MAP_CHUNK, Memory, PAGE, RELEASE, Result, extent};

impl Memory {
    /// Fill a reservation in a stopped root with the final page rights.
    /// The kernel initializes the bytes preceding the end of the image
    /// and zeros the entire remaining tail, including partial pages.
    pub(crate) fn commit_image(
        &mut self,
        at: u64,
        len: u64,
        prot: u32,
        bytes: &[u8],
    ) -> Result<()> {
        self.initialize(at, len, prot, bytes, false)
    }

    pub(super) fn initialize(
        &mut self,
        at: u64,
        len: u64,
        prot: u32,
        mut bytes: &[u8],
        primary: bool,
    ) -> Result<()> {
        let end = extent(at, len)?;
        if self.parked != 0
            || at < MAP_BASE
            || !len.is_multiple_of(PAGE)
            || !matches!(prot, 1 | 3 | 5)
            || bytes.len() as u64 > len
        {
            return Err(EINVAL);
        }
        let a = self.areas.get(self.first(at)).ok_or(ENOMEM)?;
        if a.lo > at
            || a.hi < end
            || a.backed
            || if primary {
                !a.deferred_primary() || prot != a.prot || bytes.len() as u64 != len
            } else {
                a.prot != 0 || a.immutable
            }
            || a.anonymous
            || a.noexec
            || a.shared.is_some()
        {
            return Err(EINVAL);
        }
        // No VMA editing or allocation after the first page is published,
        // other than the two boundary splits already reserved here.
        self.areas.try_reserve(2).map_err(|_| ENOMEM)?;
        let mut cursor = at;
        while cursor < end {
            // A table frame may never be initialized with image data.
            // Each batch is restricted to the leaves of exactly one PT.
            let n = (end - cursor).min(MAP_CHUNK - cursor % MAP_CHUNK);
            let (src, rest) = bytes.split_at(bytes.len().min(n as usize));
            #[cfg(target_os = "uefi")]
            let ok = crate::context::commit_image(cursor, n, prot, src);
            #[cfg(not(target_os = "uefi"))]
            let ok = self.simulate_image(cursor, n, prot, src);
            if !ok {
                if cursor > at {
                    self.change(RELEASE, at, cursor, 0)?;
                }
                return Err(ENOMEM);
            }
            cursor += n;
            bytes = rest;
        }
        let first = self.split(at);
        let last = self.split(end);
        self.areas[first].prot = prot;
        self.areas[first].backed = true;
        self.resident.add(end - at);
        self.merge(first, last);
        Ok(())
    }

    #[cfg(not(target_os = "uefi"))]
    fn simulate_image(&mut self, at: u64, n: u64, prot: u32, bytes: &[u8]) -> bool {
        if !self.simulate(super::COMMIT, at, n, prot) {
            return false;
        }
        for (i, chunk) in bytes.chunks(PAGE as usize).enumerate() {
            let addr = at + i as u64 * PAGE;
            self.pages[&addr].borrow_mut()[..chunk.len()].copy_from_slice(chunk);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn initialized_pages_split_only_a_fresh_reservation_and_preserve_unaligned_tails() {
        let mut m = Memory::default();
        let base = MAP_BASE + MAP_CHUNK - PAGE;
        let len = MAP_CHUNK + 2 * PAGE;
        let mut bytes = vec![0x11; len as usize - 19];
        bytes[PAGE as usize..(PAGE + MAP_CHUNK) as usize].fill(0x22);
        bytes[(PAGE + MAP_CHUNK) as usize..].fill(0x33);
        m.map(base - PAGE, len + 2 * PAGE, 0).unwrap();
        m.commit_image(base, len, 5, &bytes).unwrap();
        assert_eq!(&m.read(base, bytes.len()).unwrap()[..], &bytes[..]);
        assert_eq!(m.read(base + len - 19, 19).unwrap(), [0; 19]);
        assert!(m.executable_at(base));
        assert!(m.executable_at(base + len - 1));
        assert_eq!(m.write(base, b"x"), Err(14));
        assert_eq!(m.read(base - 1, 1), Err(14));
        assert_eq!(m.read(base + len, 1), Err(14));
        assert_eq!(m.commit_image(base, PAGE, 3, b"y"), Err(EINVAL));
        assert!(!m.areas[0].backed && !m.areas[2].backed);
        assert_eq!(m.areas.len(), 3);
    }

    #[test]
    fn late_shortage_releases_every_completed_chunk_and_preserves_a_neighbor() {
        let mut m = Memory::default();
        let at = MAP_BASE + MAP_CHUNK - PAGE;
        let len = MAP_CHUNK + 2 * PAGE;
        m.map(at - PAGE, PAGE, 3).unwrap();
        m.write(at - PAGE, b"keep").unwrap();
        m.map(at, len, 0).unwrap();
        for limit in [1, 2, 2 + (MAP_CHUNK / PAGE) as usize] {
            m.budget = Some(limit);
            assert_eq!(m.commit_image(at, len, 1, b"bytes"), Err(ENOMEM));
            assert_eq!(m.pages.len(), 1);
            assert_eq!(m.read(at - PAGE, 4).unwrap(), b"keep");
            assert_eq!(m.read(at, 1), Err(14));
            assert_eq!(m.areas.len(), 2);
            assert!(!m.areas[1].backed);
        }
        m.budget = None;
        m.commit_image(at, len, 1, b"done").unwrap();
        assert_eq!(m.read(at, 6).unwrap(), b"done\0\0");
    }

    #[test]
    fn rejects_bad_rights_bounds_live_frames_and_parked_spaces_before_allocation() {
        let at = MAP_BASE + PAGE;
        let mut m = Memory::default();
        m.map(at, PAGE, 0).unwrap();
        for rights in [0, 2, 4, 6, 7, 8] {
            assert_eq!(m.commit_image(at, PAGE, rights, &[]), Err(EINVAL));
        }
        for (addr, len) in [(at + 1, PAGE), (at, PAGE - 1), (at, 2 * PAGE), (at, 0)] {
            assert_eq!(m.commit_image(addr, len, 1, &[]), Err(EINVAL));
        }
        assert_eq!(m.commit_image(at, PAGE, 1, &[7; 4097]), Err(EINVAL));
        assert!(m.pages.is_empty());
        let mut parked = m.fork(1).unwrap();
        assert_eq!(parked.commit_image(at, PAGE, 1, &[]), Err(EINVAL));
        m.protect(at, PAGE, 3).unwrap();
        m.write(at, b"preserve").unwrap();
        m.protect(at, PAGE, 0).unwrap();
        assert_eq!(m.commit_image(at, PAGE, 1, &[]), Err(EINVAL));
        m.protect(at, PAGE, 1).unwrap();
        assert_eq!(m.read(at, 8).unwrap(), b"preserve");
    }
}
