//! One BSP turn. Keep raw ticks until all measured turns have ended.
//! There are no application values, user addresses or absolute timestamps
//! in Totals. Pending endpoints are discarded at each scheduler stop.
#[derive(Default, Debug, Eq, PartialEq)]
pub struct Totals {
    pub(super) turns: u64,
    pub(super) entries: u64,
    pub(super) clocks: u64,
    pub(super) identities: u64,
    pub(super) direct: u64,
    pub(super) clock_ticks: u64,
    pub(super) id_ticks: u64,
    pub(super) entry_ticks: u64,
    pub(super) trap_ticks: u64,
}

impl Totals {
    pub fn plus(self, next: Self) -> Option<Self> {
        Some(Self {
            turns: self.turns.checked_add(next.turns)?,
            entries: self.entries.checked_add(next.entries)?,
            clocks: self.clocks.checked_add(next.clocks)?,
            identities: self.identities.checked_add(next.identities)?,
            direct: self.direct.checked_add(next.direct)?,
            clock_ticks: self.clock_ticks.checked_add(next.clock_ticks)?,
            id_ticks: self.id_ticks.checked_add(next.id_ticks)?,
            entry_ticks: self.entry_ticks.checked_add(next.entry_ticks)?,
            trap_ticks: self.trap_ticks.checked_add(next.trap_ticks)?,
        })
    }
}

#[derive(Default)]
struct Pending {
    first: u64,
    last: u64,
    count: u16,
    ticks: u64,
}

pub(super) struct Collector {
    pub(super) root: u64,
    valid: bool,
    pending: Pending,
    totals: Totals,
}

impl Collector {
    pub(super) fn new(root: u64) -> Self {
        Self {
            root,
            valid: root != 0,
            pending: Pending::default(),
            totals: Totals {
                turns: 1,
                ..Default::default()
            },
        }
    }

    pub(super) fn reply(&mut self, owner: u64, number: u64, direct: bool, trap: u64, end: u64) {
        self.valid =
            self.valid && self.root == owner && self.accept(number, direct, trap, end).is_some();
    }

    fn accept(&mut self, number: u64, direct: bool, trap: u64, end: u64) -> Option<()> {
        let pending = &mut self.pending;
        if trap < pending.last {
            return None;
        }
        if pending.count == 0 {
            pending.first = trap;
        }
        let elapsed = end.checked_sub(trap)?;
        pending.last = end;
        pending.count = pending.count.checked_add(1)?;
        pending.ticks = pending.ticks.checked_add(elapsed)?;
        let t = &mut self.totals;
        let (count, ticks) = match number {
            96 | 201 | 228 | 229 => (&mut t.clocks, &mut t.clock_ticks),
            39 | 102 | 104 | 107 | 108 | 186 => (&mut t.identities, &mut t.id_ticks),
            _ => return None,
        };
        *count = count.checked_add(1)?;
        *ticks = ticks.checked_add(elapsed)?;
        t.direct = t.direct.checked_add(u64::from(direct))?;
        Some(())
    }

    pub(super) fn stopped(&mut self, owner: u64, endpoints: [u64; 3], count: u16, local: u64) {
        self.valid =
            self.valid && self.root == owner && self.entry(endpoints, count, local).is_some();
    }

    fn entry(&mut self, [start, stop, end]: [u64; 3], count: u16, local: u64) -> Option<()> {
        // A kill or page fault can have no final syscall/timer sample.
        // Match CpuTime::from_ticks for that case. Inconsistent supplied
        // times invalidate diagnostics only and never alter accounting.
        let stop = if stop == 0 { end } else { stop };
        let p = core::mem::take(&mut self.pending);
        if count != p.count
            || local != p.ticks
            || !(start..=end).contains(&stop)
            || count > 0 && (p.first < start || p.last > stop)
        {
            return None;
        }
        let t = &mut self.totals;
        t.entries = t.entries.checked_add(1)?;
        t.entry_ticks = t.entry_ticks.checked_add(end - start)?;
        t.trap_ticks = t.trap_ticks.checked_add(end - stop)?;
        Some(())
    }

    pub(super) fn finish(self) -> Option<Totals> {
        (self.valid && self.pending.count == 0).then_some(self.totals)
    }
}

#[cfg(test)]
mod tests;
