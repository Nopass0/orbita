//! Counts only completed, authenticated reads from one immutable system
//! archive. The temporary per-page marks contain no bytes from the volume.
//! A report is single-use. Failure to count never changes a read result.
use super::{PAGE, VOLUME_BYTES};
use alloc::vec::Vec;
use core::{cell::Cell, fmt, ops::Range};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Role { Linker, Header, Whole, Mapping, Partial, Data }

impl Role {
    pub(super) fn for_read(module: bool, size: usize, range: &Range<usize>, mapped: bool) -> Self {
        if !module {
            Self::Data
        } else if mapped {
            Self::Mapping
        } else if range.start == 0 && range.len() == 64 + 28 * 24 {
            // The linker's maximum v4 header request. Observe the shape,
            // never assume an arbitrary descriptor belongs to the linker.
            Self::Header
        } else if range.start == 0 && range.len() == size {
            Self::Whole
        } else {
            Self::Partial
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Counts {
    requests: u32,
    bytes: u32,
    pages: u32,
    repeated: u32,
    from_header: u32,
    wait_ns: u64,
}

#[derive(Default)]
pub(crate) struct Report {
    rows: [Counts; 6],
    sectors: u64,
    promoted: u32,
    promoted_bytes: u32,
}

impl fmt::Display for Report {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "sectors={} promoted={},{}", self.sectors, self.promoted, self.promoted_bytes)?;
        for (role, row) in ["linker", "header", "whole", "mapping", "partial", "data"]
            .into_iter().zip(self.rows.iter())
        {
            write!(out, " {role}={},{},{},{},{},{}", row.requests, row.bytes, row.pages,
                   row.repeated, row.from_header, row.wait_ns)?;
        }
        Ok(())
    }
}

struct Active {
    seen: Vec<u8>,
    report: Report,
    wait_ns: u64,
}

impl Active {
    fn charge(&mut self, role: Role, range: Range<usize>, (wait, sectors): (u64, u64)) -> Option<()> {
        if range.is_empty() || range.end > VOLUME_BYTES || sectors < self.report.sectors {
            return None;
        }
        let pages = self.seen.get_mut(range.start / PAGE..range.end.div_ceil(PAGE))?;
        let row = &mut self.report.rows[role as usize];
        row.requests = row.requests.checked_add(1)?;
        row.bytes = row.bytes.checked_add(u32::try_from(range.len()).ok()?)?;
        row.pages = row.pages.checked_add(u32::try_from(pages.len()).ok()?)?;
        row.wait_ns = row.wait_ns.checked_add(wait.checked_sub(self.wait_ns)?)?;
        self.wait_ns = wait;
        self.report.sectors = sectors;
        // 0 = unseen, 1 = first consumed solely by header-shaped reads,
        // 2 = seen by another role. Count each transition 1 -> 2 only once.
        for mark in pages {
            if *mark != 0 {
                row.repeated = row.repeated.checked_add(1)?;
            }
            if role != Role::Header {
                if *mark == 1 {
                    row.from_header = row.from_header.checked_add(1)?;
                }
                *mark = 2;
            } else if *mark == 0 {
                *mark = 1;
            }
        }
        Some(())
    }
}

#[derive(Default)]
pub(super) struct Probe(Cell<Option<Active>>);

impl Probe {
    pub(super) fn new(bytes: usize) -> Self {
        let pages = VOLUME_BYTES.div_ceil(PAGE);
        let mut seen = Vec::new();
        if bytes != VOLUME_BYTES || seen.try_reserve_exact(pages).is_err() {
            return Self::default();
        }
        seen.resize(pages, 0);
        Self(Cell::new(Some(Active { seen, report: Report::default(), wait_ns: 0 })))
    }

    fn update(&self, change: impl FnOnce(&mut Active) -> Option<()>) {
        if let Some(mut active) = self.0.take()
            && change(&mut active).is_some()
        {
            self.0.set(Some(active));
        }
    }

    pub(super) fn read(&self, role: Role, range: Range<usize>, usage: impl FnOnce() -> Option<(u64, u64)>) {
        if !range.is_empty() {
            self.update(|active| active.charge(role, range, usage()?));
        }
    }

    pub(super) fn promote(&self, bytes: usize) {
        self.update(|active| {
            let r = &mut active.report;
            r.promoted = r.promoted.checked_add(1)?;
            r.promoted_bytes = r.promoted_bytes.checked_add(u32::try_from(bytes).ok()?)?;
            Some(())
        });
    }

    pub(super) fn finish(&self) -> Option<Report> {
        let active = self.0.take()?;
        (active.report.rows[Role::Linker as usize].requests == 1).then_some(active.report)
    }
}

#[cfg(test)]
mod tests;
