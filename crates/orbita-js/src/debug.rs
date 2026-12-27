//! Optional statement breakpoints. The host chooses which source buffers
//! to instrument. No control object or callback is exposed to page scripts.
//! Used by QuickJS probes and the private V8 document channel.

use super::{Caller, Host, MESSAGE_BYTES, Realm};
use alloc::{boxed::Box, sync::Arc};
mod trace;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub use trace::{CallSite, Local, Trace};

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
    pub trace: Option<Box<Trace>>,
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
    /// Snapshot of the top function and its synchronous callers.
    pub fn trace(&self) -> Option<&Trace> {
        self.store.data().debug.trace.as_deref()
    }

    /// Returns a position only while a debugger stoppage awaits resume.
    pub fn paused_at(&self) -> Option<Point> {
        self.store.data().debug.paused
    }
}

fn position(id: i32, line: i32) -> Point {
    Point {
        source: u16::try_from(id).unwrap_or_default(),
        line: (line as u32) & 0x7fff_ffff,
    }
}

// The fast path runs at every marked statement. The reactor only reads
// argument slots or walks the call stack after a positive decision.
pub(super) fn should_pause(c: Caller<Host>, id: i32, line: i32) -> i32 {
    let point = position(id, line);
    i32::from(
        point.valid()
            && c.data()
                .debug
                .attached
                .as_ref()
                .is_some_and(|d| d.hit(point, line < 0)),
    )
}

pub(super) fn point(
    mut c: Caller<Host>,
    id: i32,
    line: i32,
    ptr: i32,
    count: i32,
) -> Result<(), wasmi::Error> {
    let point = position(id, line);
    // A fuel yield between the probe and this call may detach the owner.
    if !point.valid() || !c.data().debug.active() {
        return Ok(());
    }
    let trace = c
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .and_then(|memory| Trace::read(memory.data(&c), ptr, count));
    let debug = &mut c.data_mut().debug;
    debug.trace = trace.map(Box::new);
    debug.paused = Some(point);
    Err(wasmi::Error::new("paused at a JavaScript statement"))
}
