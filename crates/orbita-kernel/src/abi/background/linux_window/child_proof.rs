//! Only the owner of a presented USB window may publish these receipts.
//! No extra guest calls, file reads, ids of nested processes or user data.
use core::fmt;

const MAX_EXITS: u32 = 32;
const MAX_SUMMARIES: u8 = 16;
const INTERVAL_MS: u64 = 250;

#[derive(Default)]
pub(super) struct Probe {
    owner: Option<u32>,
    reported: u32,
    fault_reported: bool,
    summaries: u8,
    previous: Option<(u32, u32)>,
    next: u64,
}

impl Probe {
    /// SIGSEGV in wait status alone is insufficient. Require the CPU
    /// observation from the same owner before publishing a numeric history.
    pub(super) fn fault(
        &mut self,
        presented: Option<u32>,
        active: Option<u32>,
        detail: Option<impl fmt::Display>,
        mut log: impl FnMut(fmt::Arguments<'_>),
    ) {
        let Some(pid) = self.owner else { return };
        if self.fault_reported || self.reported == 0 || Some(pid) != presented || active != presented {
            return;
        }
        if let Some(detail) = detail {
            self.fault_reported = true;
            log(format_args!("usb-child-fault: pid={pid}{detail}"));
        }
    }

    /// Called only after a successful turn. Keep the exits made before
    /// presentation and flush each just once while the parent is alive.
    pub(super) fn record<T: fmt::Display>(
        &mut self,
        presented: Option<u32>,
        active: Option<u32>,
        now: u64,
        (children, threads, rows): (u32, u32, impl ExactSizeIterator<Item = T>),
        mut log: impl FnMut(fmt::Arguments<'_>),
    ) {
        let Some(pid) = presented else { return };
        let visible = children.min(MAX_EXITS);
        if pid == 0 || active != Some(pid) || self.owner.is_some_and(|owner| owner != pid)
            || rows.len() != visible as usize || visible < self.reported
        {
            return;
        }
        self.owner = Some(pid);
        if self.reported < visible {
            for row in rows.skip(self.reported as usize) {
                self.reported += 1;
                log(format_args!("usb-child-exit: pid={pid} seq={} {row}", self.reported));
            }
        }
        // Reserve one receipt for the first truncation, even if an early
        // burst of thread exits has spent the ordinary reporting budget.
        let overflow = children > MAX_EXITS;
        let first_overflow = overflow && !self.previous.is_some_and(|(n, _)| n > MAX_EXITS);
        let limit = MAX_SUMMARIES - u8::from(!overflow);
        if self.summaries >= limit || self.previous == Some((children, threads))
            || (!first_overflow && now < self.next)
        {
            return;
        }
        self.previous = Some((children, threads));
        self.summaries += 1;
        self.next = now.saturating_add(INTERVAL_MS);
        log(format_args!(
            "usb-child-summary: pid={pid} children={children} threads={threads} overflow={}",
            u8::from(overflow),
        ));
    }
}

#[cfg(test)]
mod tests;
