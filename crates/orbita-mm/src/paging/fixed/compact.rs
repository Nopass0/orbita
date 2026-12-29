//! A complete fixed lease with only one split, supervisor-only table.
//! Reserved firmware pages outside this table keep their original identity
//! mappings and are inaccessible through the overlay.
use super::*;

/// A contiguous page-table plan tied to an active fixed lease.
pub struct SingleTable<'a> {
    offset: usize,
    gaps: &'a [u64],
}

impl Lease {
    /// Select one aligned 2 MiB interval. Ownership of the full lease stays
    /// with the scheduler until the overlay is detached and all frames freed.
    pub fn single_table(&self, base: u64) -> Option<SingleTable<'_>> {
        SingleTable::new(base, &self.0)
    }
}

impl<'a> SingleTable<'a> {
    fn new(base: u64, gaps: &'a [u64]) -> Option<Self> {
        if !(BASE..END).contains(&base)
            || !base.is_multiple_of(SIZE)
            || gaps
                .iter()
                .any(|&at| !(BASE..END).contains(&at) || !at.is_multiple_of(PAGE_SIZE as u64))
            || gaps.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return None;
        }
        let lo = gaps.partition_point(|&at| at < base);
        let hi = gaps.partition_point(|&at| at < base + SIZE);
        Some(Self {
            offset: ((base - BASE) / SIZE) as usize,
            gaps: &gaps[lo..hi],
        })
    }

    /// One page table plus a distinct frame per firmware hole in the interval.
    pub fn frame_count(&self) -> usize {
        1 + self.gaps.len()
    }

    /// Commit a single split in a stopped private root. The caller supplies
    /// exclusively owned fresh frames and keeps the full fixed lease live.
    pub fn attach(self, mem: &mut dyn FrameMemory, root: u64, frames: &[u64]) -> Option<Overlay> {
        if frames.len() != self.frame_count()
            || frames
                .iter()
                .enumerate()
                .any(|(i, frame)| frames[..i].contains(frame))
        {
            return None;
        }
        Overlay::build_tables::<1>(mem, root, frames, self.gaps, self.offset)
    }

    #[cfg(test)]
    pub(in crate::paging) fn test_plan(base: u64, gaps: &'a [u64]) -> Option<Self> {
        Self::new(base, gaps)
    }
}

impl Overlay {
    /// Single-table overlays may not participate in branch or image exchange.
    pub fn single(&self) -> bool {
        self.slots.len() == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_gaps_are_exact_and_the_entire_lease_still_has_to_be_well_formed() {
        let page = PAGE_SIZE as u64;
        let base = BASE + SIZE;
        for at in [0, BASE - page, BASE + page, END, u64::MAX] {
            assert!(SingleTable::new(at, &[]).is_none());
        }
        for gaps in [
            [BASE, BASE],
            [base, BASE],
            [BASE, END],
            [BASE, base + SIZE + 1],
            [BASE - page, BASE],
        ] {
            assert!(SingleTable::new(base, &gaps).is_none());
        }
        let gaps = [
            BASE,
            base - page,
            base,
            base + SIZE - page,
            base + SIZE,
            END - page,
        ];
        let plan = SingleTable::new(base, &gaps).unwrap();
        assert_eq!(plan.frame_count(), 3);
        assert_eq!(plan.gaps, &gaps[2..4]);
    }
}
