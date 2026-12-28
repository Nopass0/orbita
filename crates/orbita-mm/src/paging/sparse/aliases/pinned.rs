//! A pinned, immutable owner is the first reference. Every process leaf
//! is an additional reference, including the original program's first map.
//! This makes the last process detach exactly like an earlier fork sibling.
use super::super::{BASE, CommitPlan, LEVELS, LIMIT, PRESENT, Protection};
use super::{
    ADDR_MASK, Aliases, FrameMemory, PAGE, Runs, USER, Vec, WRITABLE, bank, committed_table, index,
    runs,
};
use crate::paging::HUGE;
use core::ops::Range;

// The kernel heap lies in supervisor-only identity RAM. Accept only the
// ordinary WB 2 MiB identity leaves of a direct root. The 4 KiB user alias
// will use exactly that same cache type. Never follow a huge upper link.
fn supervisor_ram(mem: &dyn FrameMemory, root: u64, address: u64) -> Option<()> {
    let mut page = root;
    for shift in LEVELS {
        let entry = mem.frame(page)?[index(address, shift)];
        if entry & PRESENT == 0 {
            return None;
        }
        if shift == 21 {
            const PWT_PCD: u64 = (1 << 3) | (1 << 4);
            // ADDR_MASK includes the large-page PAT and reserved low bits.
            return (entry & (WRITABLE | USER | HUGE | PWT_PCD) == WRITABLE | HUGE
                && entry & ADDR_MASK == address & !(LIMIT - 1))
                .then_some(());
        }
        page = entry & ADDR_MASK;
        if entry & HUGE != 0 || page == 0 {
            return None;
        }
    }
    None
}

impl Aliases {
    /// Borrow whole, consecutive RX frames of an immutable, identity-mapped
    /// kernel allocation into one stopped root. The caller must verify the
    /// exact member, rights and complete source interval, hold its owner
    /// through every root's last TLB invalidation and keep that allocation
    /// separate from the persistent frame allocator. Pass no user pointer.
    ///
    /// Use this ledger for all forks, detachments and releases. Check
    /// [Self::intersects_pin] before changing rights or creating a mutable
    /// alias and detach first. On failure no references or mappings change.
    pub fn commit_pinned_rx(
        &mut self,
        plan: CommitPlan<'_>,
        tables: &[u64],
        source: u64,
    ) -> Option<()> {
        let end = source.checked_add(plan.len)?;
        if plan.rights != 5
            || plan.leaf != Protection::isolated(5).flags()?
            || source == 0
            || source % PAGE != 0
            || end > BASE
            || plan.data_frame_start()? != tables.len()
            || tables.iter().any(|&t| self.count(t) != 0)
        {
            return None;
        }
        supervisor_ram(plan.mem, plan.root, source)?;
        if source / LIMIT != (end - 1) / LIMIT {
            supervisor_ram(plan.mem, plan.root, end - 1)?;
        }
        let n = (plan.len / PAGE) as usize;
        let extra = self.extra.checked_add(n)?;
        let mut frames = Vec::new();
        frames.try_reserve_exact(n).ok()?;
        frames.extend((source..end).step_by(PAGE as usize));
        // Reserve at most one descriptor per physical bank. Refuse a
        // repeated initial registration. Later mappings use map_program.
        let mut banks = Vec::new();
        banks
            .try_reserve_exact(n.div_ceil(super::BANK_PAGES) + 1)
            .ok()?;
        for span in frames.chunk_by(|&a, &b| bank(a).0 == bank(b).0) {
            if span.iter().any(|&frame| self.count(frame) != 0) {
                return None;
            }
            banks.push((0, 0, span[0]));
        }
        self.reserve_banks(&banks)?;
        for span in frames.chunk_by(|&a, &b| bank(a).0 == bank(b).0) {
            let (base, first) = bank(span[0]);
            let i = self.find(base).expect("reserved pinned bank");
            let entry = &mut self.banks[i];
            entry.counts[first..first + span.len()].fill(1);
            entry.extra += span.len();
        }
        self.extra = extra;
        if plan.commit_readonly(tables, &frames).is_none() {
            for frame in frames {
                let free = self.release(frame);
                debug_assert!(!free);
            }
            return None;
        }
        Some(())
    }

    /// Check a committed range against an external owner's *physical*
    /// interval. This also finds relocated or inherited mappings. A
    /// writable or unaccounted external leaf is never eligible for reuse.
    pub fn intersects_pin(
        &self,
        mem: &dyn FrameMemory,
        root: u64,
        start: u64,
        len: u64,
        source: Range<u64>,
    ) -> Option<bool> {
        if source.is_empty() || (source.start | source.end) % PAGE != 0 {
            return None;
        }
        let mut found = false;
        for (addr, slots) in Runs::new(start, len)? {
            let table = committed_table(mem, root, addr)?;
            for &entry in &mem.frame(table)?[slots] {
                if !runs::valid(entry) {
                    return None;
                }
                let frame = entry & ADDR_MASK;
                if source.contains(&frame) {
                    if entry & (USER | WRITABLE) != USER || self.count(frame) == 0 {
                        return None;
                    }
                    found = true;
                }
            }
        }
        Some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paging::{
        ENTRIES,
        alloc::vec,
        sparse::{self, executable, prepare_commit, protect, readable, writable},
    };

    // The first two data pages are in the preceding 2 MiB identity leaf.
    const SOURCE: u64 = LIMIT - 2 * PAGE;
    const ROOT: u64 = PAGE;
    const VA: u64 = BASE + 7 * LIMIT;
    const N: u64 = 5 * PAGE;
    const TABLES: [u64; 3] = [4 * PAGE, 5 * PAGE, 6 * PAGE];
    const IDENTITY: u64 = PRESENT | WRITABLE | HUGE;

    struct Memory(Vec<[u64; ENTRIES]>);

    impl Memory {
        fn new() -> Self {
            let mut ram = vec![[0; ENTRIES]; 2 * ENTRIES];
            ram[1][0] = 2 * PAGE | PRESENT | WRITABLE | USER;
            ram[2][0] = 3 * PAGE | PRESENT | WRITABLE | USER;
            ram[3][0] = IDENTITY;
            ram[3][1] = LIMIT | IDENTITY;
            for (i, page) in ram[(SOURCE / PAGE) as usize..].iter_mut().enumerate() {
                page.fill(0xabab_0000 + i as u64);
            }
            Self(ram)
        }
    }

    impl FrameMemory for Memory {
        fn alloc_frame(&mut self) -> Option<u64> {
            panic!("unexpected frame request");
        }

        fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
            self.0.get((frame / PAGE) as usize)
        }

        fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
            assert!(frame < SOURCE, "write through external storage");
            self.0.get_mut((frame / PAGE) as usize)
        }
    }

    fn map(mem: &mut Memory, ledger: &mut Aliases, len: u64) {
        let plan = prepare_commit(mem, ROOT, VA, len, Protection::isolated(5)).unwrap();
        ledger.commit_pinned_rx(plan, &TABLES, SOURCE).unwrap();
    }

    fn release(mem: &mut Memory, ledger: &mut Aliases, root: u64) -> Vec<u64> {
        let mut free = Vec::new();
        let tree = sparse::detach(mem, root);
        let bad = tree.release_checked(
            mem,
            |f| f < SOURCE,
            |f| {
                if ledger.release(f) {
                    assert!(f < SOURCE, "attempt to free a pinned frame");
                    free.push(f);
                }
            },
        );
        assert!(bad.is_none());
        free.sort_unstable();
        free
    }

    #[test]
    fn a_full_leaf_table_keeps_the_owner_and_never_copies_a_data_byte() {
        let mut mem = Memory::new();
        let mut aliases = Aliases::default();
        map(&mut mem, &mut aliases, LIMIT);
        assert_eq!(aliases.extra(), ENTRIES);
        for (i, &entry) in mem.0[6].iter().enumerate() {
            let va = VA + i as u64 * PAGE;
            let frame = entry & ADDR_MASK;
            assert_eq!(frame, SOURCE + i as u64 * PAGE);
            assert_eq!(mem.frame(frame).unwrap()[511], 0xabab_0000 + i as u64);
            assert!(executable(&mem, ROOT, va));
            assert!(readable(&mem, ROOT, va, PAGE));
            assert!(!writable(&mem, ROOT, va, 1));
        }
        assert!(readable(&mem, ROOT, VA + PAGE - 2, PAGE + 7));
        assert!(!readable(&mem, ROOT, VA + LIMIT - 1, 2));
        assert_eq!(release(&mut mem, &mut aliases, ROOT), TABLES);
        assert!(aliases.banks.is_empty());
        assert_eq!(aliases.extra(), 0);
    }

    #[test]
    fn two_forks_a_relocated_exec_and_both_release_orders_preserve_the_source() {
        for first in [ROOT, 7 * PAGE] {
            let mut mem = Memory::new();
            let mut aliases = Aliases::default();
            map(&mut mem, &mut aliases, N);
            let second = 7 * PAGE;
            let third = 8 * PAGE;
            let exec = 9 * PAGE;
            let relocated = VA + LIMIT + 3 * PAGE;
            for (from, to, dest, next) in [
                (ROOT, second, VA, 10),
                (ROOT, third, VA, 13),
                (second, exec, relocated, 16),
            ] {
                let tables = [next, next + 1, next + 2].map(|n| n * PAGE);
                aliases
                    .map_program(&mut mem, (from, VA), (to, dest), N, 5, &tables)
                    .unwrap();
                assert!(
                    aliases
                        .intersects_pin(&mem, to, dest, N, SOURCE..SOURCE + N)
                        .unwrap()
                );
            }
            assert_eq!(aliases.extra(), 20);
            assert_eq!(release(&mut mem, &mut aliases, first).len(), 3);
            assert_eq!(release(&mut mem, &mut aliases, third).len(), 3);
            let last = if first == ROOT { second } else { ROOT };
            assert_eq!(release(&mut mem, &mut aliases, last).len(), 3);
            assert_eq!(aliases.extra(), 5);
            // The final process must still copy all changed pages, even
            // though no other process holds a leaf.
            let page = relocated + PAGE;
            protect(&mut mem, exec, page, 2 * PAGE, Protection::isolated(1)).unwrap();
            assert!(!executable(&mem, exec, page));
            assert_eq!(aliases.private_count(&mem, exec, page, 2 * PAGE), Some(2));
            assert_eq!(
                aliases.private_copy(&mut mem, exec, page, 2 * PAGE, &[19 * PAGE]),
                None
            );
            assert_eq!(aliases.extra(), 5);
            let fresh = [19 * PAGE, 20 * PAGE];
            aliases
                .private_copy(&mut mem, exec, page, 2 * PAGE, &fresh)
                .unwrap();
            assert!(
                !aliases
                    .intersects_pin(&mem, exec, page, 2 * PAGE, SOURCE..SOURCE + N)
                    .unwrap()
            );
            protect(&mut mem, exec, page, 2 * PAGE, Protection::isolated(3)).unwrap();
            assert!(writable(&mem, exec, page, 2 * PAGE));
            assert!(!executable(&mem, exec, page));
            assert_eq!(mem.0[19][0], 0xabab_0001);
            mem.0[19][0] = 42;
            assert_eq!(mem.frame(SOURCE + PAGE).unwrap()[0], 0xabab_0001);
            assert_eq!(aliases.extra(), 3);
            assert_eq!(
                release(&mut mem, &mut aliases, exec),
                [16, 17, 18, 19, 20].map(|n| n * PAGE)
            );
            assert_eq!(aliases.extra(), 0);
        }
    }

    #[test]
    fn replaced_pages_never_regain_a_pin_after_exchange_or_map_fixed() {
        let mut mem = Memory::new();
        let mut aliases = Aliases::default();
        map(&mut mem, &mut aliases, N);
        let slot = 7 * PAGE;
        sparse::exchange(&mut mem, ROOT, slot).unwrap();
        let va = VA + 2 * PAGE;
        assert!(
            aliases
                .intersects_pin(&mem, slot, va, PAGE, SOURCE..SOURCE + N)
                .unwrap()
        );
        assert_eq!(
            sparse::unmap(&mut mem, slot, va, PAGE, |f| assert!(!aliases.release(f))),
            Some(1)
        );
        let flags = Protection::isolated(3);
        sparse::commit(&mut mem, slot, va, PAGE, flags, &[8 * PAGE]).unwrap();
        sparse::exchange(&mut mem, ROOT, slot).unwrap();
        assert!(
            !aliases
                .intersects_pin(&mem, ROOT, va, PAGE, SOURCE..SOURCE + N)
                .unwrap()
        );
        assert!(writable(&mem, ROOT, va, 1));
        assert!(!executable(&mem, ROOT, va));
        assert!(
            aliases
                .intersects_pin(&mem, ROOT, VA, N, SOURCE..SOURCE + N)
                .unwrap()
        );
        assert_eq!(aliases.extra(), 4);
        assert_eq!(
            release(&mut mem, &mut aliases, ROOT),
            [4, 5, 6, 8].map(|n| n * PAGE)
        );
        assert_eq!(aliases.extra(), 0);
    }

    #[test]
    fn parked_import_cannot_grant_write_and_the_active_copy_survives_prot_none() {
        let mut mem = Memory::new();
        let mut aliases = Aliases::default();
        map(&mut mem, &mut aliases, N);
        let active = 7 * PAGE;
        let dest = VA + 2 * LIMIT;
        let frames = [8, 9, 10, 11, 12].map(|p| p * PAGE);
        sparse::commit(
            &mut mem,
            active,
            dest,
            2 * PAGE,
            Protection::isolated(3),
            &frames,
        )
        .unwrap();
        let import = |mem: &mut Memory, aliases: &mut Aliases| {
            aliases.share_from(mem, ROOT, active, VA, dest, PAGE)
        };
        assert_eq!(import(&mut mem, &mut aliases), None);
        assert_eq!(aliases.extra(), 5);
        assert_eq!(mem.0[10][0] & ADDR_MASK, frames[3]);
        protect(&mut mem, active, dest, PAGE, Protection::isolated(1)).unwrap();
        assert_eq!(import(&mut mem, &mut aliases), Some(vec![frames[3]]));
        assert!(!writable(&mem, active, dest, 1));
        assert!(!executable(&mem, active, dest));
        assert_eq!(aliases.extra(), 6);
        // A borrowed destination can never be a displaced, reclaimable frame.
        assert_eq!(
            aliases.share(&mut mem, active, active, dest + PAGE, dest, PAGE),
            None
        );
        assert_eq!(release(&mut mem, &mut aliases, ROOT), TABLES);
        let bounds = SOURCE..SOURCE + N;
        assert_eq!(
            aliases.intersects_pin(&mem, active, dest, PAGE, bounds.clone()),
            Some(true)
        );
        aliases
            .private_copy(&mut mem, active, dest, PAGE, &[frames[3]])
            .unwrap();
        protect(&mut mem, active, dest, PAGE, Protection::isolated(0)).unwrap();
        assert!(!readable(&mem, active, dest, 1));
        assert!(!writable(&mem, active, dest, 1));
        assert!(!executable(&mem, active, dest));
        assert_eq!(
            aliases.intersects_pin(&mem, active, dest, 2 * PAGE, bounds),
            Some(false)
        );
        protect(&mut mem, active, dest, PAGE, Protection::isolated(3)).unwrap();
        assert_eq!(mem.0[11][0], 0xabab_0000);
        mem.0[11][0] = 77;
        assert_eq!(mem.frame(SOURCE).unwrap()[0], 0xabab_0000);
        assert_eq!(release(&mut mem, &mut aliases, active), frames);
        assert_eq!(aliases.extra(), 0);
    }

    #[test]
    fn rollback_in_an_existing_bank_keeps_the_earlier_mappings_and_counters() {
        let mut mem = Memory::new();
        let mut aliases = Aliases::default();
        map(&mut mem, &mut aliases, N);
        let check = |mem: &Memory, aliases: &Aliases| {
            aliases.intersects_pin(mem, ROOT, VA, N, SOURCE..SOURCE + 2 * N)
        };
        assert_eq!(check(&mem, &Aliases::default()), None);
        assert_eq!(check(&mem, &aliases), Some(true));
        let next = |mem: &mut Memory, aliases: &mut Aliases| {
            let plan = prepare_commit(mem, ROOT, VA + LIMIT, N, Protection::isolated(5))?;
            aliases.commit_pinned_rx(plan, &[7 * PAGE], SOURCE + N)
        };
        // The new source and the old tail occupy the same counter bank.
        mem.0[7][511] = 1;
        assert_eq!(next(&mut mem, &mut aliases), None);
        assert_eq!(aliases.extra(), 5);
        assert_eq!(aliases.count(SOURCE + N - PAGE), 1);
        assert_eq!(aliases.count(SOURCE + N), 0);
        assert_eq!(check(&mem, &aliases), Some(true));
        assert!(!readable(&mem, ROOT, VA + LIMIT, 1));
        mem.0[7][511] = 0;
        assert_eq!(next(&mut mem, &mut aliases), Some(()));
        assert_eq!(aliases.extra(), 10);
        assert_eq!(
            release(&mut mem, &mut aliases, ROOT),
            [4, 5, 6, 7].map(|n| n * PAGE)
        );
        assert!(aliases.banks.is_empty());
        assert_eq!(aliases.extra(), 0);
    }

    #[test]
    fn invalid_identities_rights_and_late_table_conflicts_are_atomic() {
        let mut mem = Memory::new();
        let mut aliases = Aliases::default();
        let attempt = |mem: &mut Memory, aliases: &mut Aliases, prot, source| {
            let plan = prepare_commit(mem, ROOT, VA, N, Protection::isolated(prot))?;
            aliases.commit_pinned_rx(plan, &TABLES, source)
        };
        for invalid in [
            0,
            USER | IDENTITY | LIMIT,
            IDENTITY,
            LIMIT | IDENTITY | 8,
            LIMIT | IDENTITY | PAGE,
            LIMIT | PRESENT | WRITABLE,
        ] {
            mem.0[3][1] = invalid;
            assert_eq!(attempt(&mut mem, &mut aliases, 5, SOURCE), None);
        }
        mem.0[3][1] = IDENTITY | LIMIT;
        for rights in [0, 1, 2, 3, 4, 6, 7] {
            assert_eq!(attempt(&mut mem, &mut aliases, rights, SOURCE), None);
        }
        for source in [0, 1, u64::MAX, BASE, SOURCE + 1] {
            assert_eq!(attempt(&mut mem, &mut aliases, 5, source), None);
        }
        mem.0[6][511] = 0x55;
        assert_eq!(attempt(&mut mem, &mut aliases, 5, SOURCE), None);
        assert!(aliases.banks.is_empty());
        assert_eq!(aliases.extra(), 0);
        assert!(!readable(&mem, ROOT, VA, 1));
        assert_eq!(mem.0[1][super::super::super::SLOTS.start], 0);
        mem.0[6][511] = 0;
        map(&mut mem, &mut aliases, N);
        let next = prepare_commit(&mut mem, ROOT, VA + N, N, Protection::isolated(5)).unwrap();
        assert_eq!(aliases.commit_pinned_rx(next, &[], SOURCE), None);
        assert_eq!(aliases.extra(), 5);
        assert!(!executable(&mem, ROOT, VA + N));
        assert_eq!(release(&mut mem, &mut aliases, ROOT), TABLES);
    }
}
