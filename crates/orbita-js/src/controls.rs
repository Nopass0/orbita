//! Optional statement breakpoints. The host chooses which source buffers
//! to instrument. No control object or callback is exposed to page scripts.
//! Used by QuickJS probes and the private V8 document channel.

use super::MESSAGE_BYTES;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// A one-based script ordinal and a one-based original source line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub source: u16,
    pub line: u32,
}

impl Point {
    fn pack(self) -> u64 {
        (u64::from(self.source) << 32) | u64::from(self.line)
    }
    pub(crate) fn valid(self) -> bool {
        self.source != 0 && self.line != 0 && self.line <= (MESSAGE_BYTES as u32 + 1)
    }
}

/// Up to 16 breakpoints per inspected document. The UI owns writes and
/// the executing worker reads them at statement boundaries, without locks.
#[derive(Default)]
pub struct Debugger {
    points: [AtomicU64; 16],
    next: AtomicBool,
    detached: AtomicBool,
}

impl Debugger {
    /// The next instrumented statement will suspend the current call.
    pub fn pause_next(&self) {
        self.next.store(true, Ordering::Release);
    }
    /// Whether this document still has an attached debugger.
    pub fn attached(&self) -> bool {
        !self.detached.load(Ordering::Acquire)
    }

    /// Take a pending pause once when a worker is about to execute or step.
    pub fn take_pause(&self) -> bool {
        self.attached() && self.next.swap(false, Ordering::AcqRel)
    }

    /// Drop a pending pause and permanently disable probes in this document.
    pub fn detach(&self) {
        self.detached.store(true, Ordering::Release);
    }
    /// Get active breakpoints without copying the script program.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.points.iter().filter_map(|cell| {
            let bits = cell.load(Ordering::Acquire);
            (bits != 0).then_some(Point {
                source: (bits >> 32) as u16,
                line: bits as u32,
            })
        })
    }
    /// Add or remove a breakpoint. Returns false for invalid positions or
    /// when a new entry would exceed the per-document bound.
    pub fn set(&self, point: Point, enabled: bool) -> bool {
        if !point.valid() || self.detached.load(Ordering::Acquire) {
            return false;
        }
        let value = point.pack();
        let mut free = None;
        for cell in &self.points {
            match cell.load(Ordering::Acquire) {
                n if n == value => {
                    if !enabled {
                        cell.store(0, Ordering::Release);
                    }
                    return true;
                }
                0 if free.is_none() => free = Some(cell),
                _ => {}
            }
        }
        if !enabled {
            return true;
        }
        let Some(cell) = free else { return false };
        cell.store(value, Ordering::Release);
        true
    }

    #[cfg(feature = "reactor")]
    pub(crate) fn hit(&self, point: Point, keyword: bool) -> bool {
        !self.detached.load(Ordering::Acquire)
            && (self.next.swap(false, Ordering::AcqRel)
                || keyword
                || self
                    .points
                    .iter()
                    .any(|p| p.load(Ordering::Acquire) == point.pack()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_can_take_a_pending_step_once_and_never_after_detach() {
        let controls = Debugger::default();
        assert!(controls.attached());
        assert!(!controls.take_pause());
        controls.pause_next();
        assert!(controls.take_pause());
        assert!(!controls.take_pause());
        controls.pause_next();
        controls.detach();
        assert!(!controls.attached());
        assert!(!controls.take_pause());
        assert!(!controls.set(Point { source: 1, line: 1 }, true));
    }
}
