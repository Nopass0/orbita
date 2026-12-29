//! Map complete, immutable program pages into vacant leaves. A single
//! destination table bounds the publication to one chain of new links.
use super::super::{LEVELS, NO_EXEC, Protection, TABLE, checked_path, duplicate, private};
use super::{
    ADDR_MASK, Aliases, FrameMemory, Runs, USER, Vec, WRITABLE, committed_table, index, runs,
};

impl Aliases {
    /// Install read-only or executable pages in a different stopped root
    /// of this family. The loader must verify immutable file provenance
    /// and detach either mapping with [Self::private_copy] before writing.
    ///
    /// The destination must fit in one leaf table. Supply only the fresh
    /// zeroed, exclusively owned tables counted by [super::super::required]
    /// minus the number of pages. On failure the caller retains all tables
    /// and neither mappings nor references change. On success account for
    /// all logical leaves and tables, then invalidate the active destination
    /// before it can run.
    pub fn map_program(
        &mut self,
        mem: &mut dyn FrameMemory,
        (source_root, source): (u64, u64),
        (target_root, target): (u64, u64),
        len: u64,
        rights: u32,
        tables: &[u64],
    ) -> Option<()> {
        if !matches!(rights, 1 | 5) {
            return None;
        }
        let flags = Protection::isolated(u64::from(rights)).flags()?;
        self.map_stopped(
            mem,
            (source_root, source),
            (target_root, target),
            len,
            flags,
            tables,
            |_| true,
            None,
        )
    }

    // Only the two kernel-owned mapping paths may supply these flags.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn map_stopped(
        &mut self,
        mem: &mut dyn FrameMemory,
        (source_root, source): (u64, u64),
        (target_root, target): (u64, u64),
        len: u64,
        flags: u64,
        tables: &[u64],
        mut live: impl FnMut(u64) -> bool,
        pool: Option<&duplicate::Pool>,
    ) -> Option<()> {
        if source_root == target_root {
            return None;
        }
        let deferred = private::borrowed(flags);
        if deferred && (source != target || !live(source_root) || !live(target_root)) {
            return None;
        }
        let mut dest = Runs::new(target, len)?;
        let (_, slots) = dest.next()?;
        if dest.next().is_some() {
            return None;
        }
        let (mut chain, depth) = checked_path(mem, target_root, target, &mut live)?;
        if tables.len() != LEVELS.len() - depth {
            return None;
        }
        for (i, &table) in tables.iter().enumerate() {
            if table == 0
                || table & !ADDR_MASK != 0
                || table == source_root
                || !live(table)
                || chain[..=depth].contains(&table)
                || tables[..i].contains(&table)
                || self.count(table) != 0
                || mem.frame(table)?.iter().any(|&entry| entry != 0)
            {
                return None;
            }
        }
        chain[depth + 1..].copy_from_slice(tables);
        let pt = chain[LEVELS.len()];
        if tables.is_empty() && mem.frame(pt)?[slots.clone()].iter().any(|&e| e != 0) {
            return None;
        }

        // A relocated image can cross a source table boundary even when
        // the destination is aligned. Validate both parts before reserving
        // any counters. Hardware accessed/dirty bits are not inherited.
        let extra = self.extra.checked_add(slots.len())?;
        let mut plan = Vec::new();
        plan.try_reserve_exact(slots.len()).ok()?;
        let mut original = 0;
        for (at, span) in Runs::new(source, len)? {
            let from = if deferred {
                let (frames, levels) = checked_path(mem, source_root, at, &mut live)?;
                if levels != LEVELS.len()
                    || frames.iter().any(|p| tables.contains(p))
                    || frames[levels] == pt
                {
                    return None;
                }
                original = frames[levels];
                original
            } else {
                committed_table(mem, source_root, at)?
            };
            let leaves = &mem.frame(from)?[span];
            if let Some(pool) = pool {
                duplicate::owned_leaves(pool, leaves)?;
            }
            for &entry in leaves {
                let frame = entry & ADDR_MASK;
                if (pool.is_none() && (!runs::valid(entry) || !live(frame)))
                    || tables.contains(&frame)
                    || if deferred {
                        !private::fork_source(entry, self.count(frame))
                    } else {
                        private::borrowed(entry)
                            || (entry ^ flags) & (USER | WRITABLE | NO_EXEC) != 0
                    }
                {
                    return None;
                }
                mem.frame(frame)?;
                plan.push((pt, slots.start + plan.len(), frame));
            }
        }
        for &table in &chain[depth..] {
            mem.frame_mut(table)?;
        }
        if deferred {
            mem.frame_mut(original)?;
        }
        self.reserve_banks(&plan)?;

        // No fallible work remains. Populate the leaf table and link
        // missing ancestors from the bottom up, publishing the root last.
        if deferred {
            let leaves = mem.frame_mut(original).expect("validated parent leaves");
            for (_, slot, frame) in plan.iter().copied() {
                leaves[slot] = frame | flags;
            }
        }
        self.publish(mem, &plan, extra, Some(flags));
        for level in (depth..LEVELS.len()).rev() {
            let parent = mem.frame_mut(chain[level]).expect("validated parent");
            parent[index(target, LEVELS[level])] = chain[level + 1] | TABLE;
        }
        Some(())
    }
}
