//! Optional statement breakpoints. The host chooses which source buffers
//! to instrument. No control object or callback is exposed to page scripts.
//! Calls into this module originate in QuickJS bytecode dispatch.

use super::{Caller, Host, MESSAGE_BYTES, Realm};
use alloc::sync::Arc;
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
    fn valid(self) -> bool {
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

    fn hit(&self, point: Point, keyword: bool) -> bool {
        !self.detached.load(Ordering::Acquire)
            && (self.next.swap(false, Ordering::AcqRel)
                || keyword
                || self
                    .points
                    .iter()
                    .any(|p| p.load(Ordering::Acquire) == point.pack()))
    }
}

#[derive(Default)]
pub(super) struct Probes {
    attached: Option<Arc<Debugger>>,
    pub paused: Option<Point>,
}

impl Probes {
    pub(super) fn active(&self) -> bool {
        self.attached
            .as_ref()
            .is_some_and(|d| !d.detached.load(Ordering::Acquire))
    }
}

impl Realm {
    /// Attach the page's controls before compiling its first script.
    pub fn with_debugger(mut self, controls: Option<Arc<Debugger>>) -> Self {
        self.store.data_mut().debug.attached = controls;
        self
    }
    /// Returns a position only while a debugger stoppage awaits resume.
    pub fn paused_at(&self) -> Option<Point> {
        self.store.data().debug.paused
    }
}

pub(super) fn point(mut c: Caller<Host>, id: i32, line: i32) -> Result<(), wasmi::Error> {
    let point = Point {
        source: u16::try_from(id).unwrap_or_default(),
        line: (line as u32) & 0x7fff_ffff,
    };
    if point.valid()
        && let Some(debugger) = &c.data().debug.attached
        && debugger.hit(point, line < 0)
    {
        c.data_mut().debug.paused = Some(point);
        return Err(wasmi::Error::new("paused at a JavaScript statement"));
    }
    Ok(())
}
