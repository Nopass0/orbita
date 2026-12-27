//! Map complete, immutable program pages into vacant leaves. A single
//! destination table bounds the publication to one chain of new links.
use super::super::{LEVELS, NO_EXEC, Protection, TABLE, path};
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
        if source_root == target_root || !matches!(rights, 1 | 5) {
            return None;
        }
        let flags = Protection::isolated(u64::from(rights)).flags()?;
        let mut dest = Runs::new(target, len)?;
        let (_, slots) = dest.next()?;
        if dest.next().is_some() {
            return None;
        }
        let (mut chain, depth) = path(mem, target_root, target)?;
        if tables.len() != LEVELS.len() - depth {
            return None;
        }
        for (i, &table) in tables.iter().enumerate() {
            if table == 0
                || table & !ADDR_MASK != 0
                || table == source_root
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
        for (at, span) in Runs::new(source, len)? {
            let from = committed_table(mem, source_root, at)?;
            for &entry in &mem.frame(from)?[span] {
                let frame = entry & ADDR_MASK;
                if !runs::valid(entry)
                    || (entry ^ flags) & (USER | WRITABLE | NO_EXEC) != 0
                    || tables.contains(&frame)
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
        self.reserve_banks(&plan)?;

        // No fallible work remains. Populate the leaf table and link
        // missing ancestors from the bottom up, publishing the root last.
        self.publish(mem, &plan, extra, Some(flags));
        for level in (depth..LEVELS.len()).rev() {
            let parent = mem.frame_mut(chain[level]).expect("validated parent");
            parent[index(target, LEVELS[level])] = chain[level + 1] | TABLE;
        }
        Some(())
    }
}
