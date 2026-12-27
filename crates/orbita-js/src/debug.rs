//! QuickJS statement callbacks for the optional reactor.
use super::{Caller, Host, Realm};
use crate::{Debugger, Point, Trace};
use alloc::{boxed::Box, sync::Arc};
#[path = "debug/trace.rs"]
mod trace;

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
            .is_some_and(|d| d.attached())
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
