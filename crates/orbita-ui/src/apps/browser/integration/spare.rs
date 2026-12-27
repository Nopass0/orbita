//! The fake worker deliberately waits until the test drives it. No
//! sleeping, real threads or reliance on relative scheduling speed.
use super::super::worker::{Execution, Work};
use super::Broker;
use crate::system::{NullSystem, ThumbnailTicket};
use alloc::{boxed::Box, sync::Arc};
use core::{
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
};

#[derive(Default)]
pub(super) struct Lane {
    enabled: bool,
    queued: Option<Box<dyn FnOnce() + Send>>,
}

struct Reply(Arc<AtomicBool>);
impl ThumbnailTicket<()> for Reply {
    fn poll(&mut self) -> Poll<Option<()>> {
        if self.0.load(Ordering::Acquire) {
            Poll::Ready(Some(()))
        } else {
            Poll::Pending
        }
    }
}

impl Lane {
    pub(super) fn submit(
        &mut self,
        task: Box<dyn FnOnce() + Send>,
    ) -> Option<Box<dyn ThumbnailTicket<()>>> {
        if !self.enabled || self.queued.is_some() {
            return None;
        }
        let signal = Arc::new(AtomicBool::new(false));
        let done = signal.clone();
        self.queued = Some(Box::new(move || {
            task();
            done.store(true, Ordering::Release);
        }));
        Some(Box::new(Reply(signal)))
    }
    fn advance(&mut self) {
        self.queued.take().unwrap()();
    }
}

#[test]
fn eager_handoff_and_completion_have_one_owner() {
    let mut sys = Broker::default();
    sys.spare.enabled = true;
    let mut work = Work::script(|mode| mode);
    work.prefetch(&mut sys);
    assert!(sys.spare.queued.is_some());
    assert!(work.poll(&mut sys).is_pending());
    assert!(work.poll(&mut sys).is_pending());
    sys.spare.advance();
    assert!(matches!(
        work.poll(&mut sys),
        Poll::Ready(Ok(Execution::Spare))
    ));
    assert!(sys.spare.queued.is_none());
    assert_eq!(sys.workers, 0);
}

#[test]
fn busy_spare_retries_without_stealing_or_running_cancelled_code() {
    let mut sys = Broker::default();
    sys.spare.enabled = true;
    sys.busy = 1;
    let mut obsolete = Work::script(|_| panic!("navigated away"));
    obsolete.prefetch(&mut sys);
    drop(obsolete);
    let mut work = Work::script(|mode| mode);
    assert!(work.poll(&mut sys).is_pending());
    assert_eq!(sys.busy, 0);
    assert!(matches!(
        work.poll(&mut sys),
        Poll::Ready(Ok(Execution::Shared))
    ));
    sys.spare.advance();
    assert_eq!(sys.workers, 1);
}

#[test]
fn prefetch_never_runs_on_the_ui_and_only_scripts_use_the_spare() {
    let mut sys = NullSystem;
    let mut work = Work::script(|mode| mode);
    work.prefetch(&mut sys);
    assert!(matches!(
        work.poll(&mut sys),
        Poll::Ready(Ok(Execution::Ui))
    ));
    let mut sys = Broker::default();
    sys.spare.enabled = true;
    let mut ordinary = Work::new(|worker| worker);
    assert!(matches!(ordinary.poll(&mut sys), Poll::Ready(Ok(true))));
    assert!(sys.spare.queued.is_none());
    assert_eq!(sys.workers, 1);
}

#[test]
fn a_cached_import_never_inserts_an_idle_tick_on_the_spare() {
    use super::{JS_SLOT, Ui, frame, start};
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<link rel=modulepreload href="/scripts/value.mjs">
        <script type=module>import {value} from "/scripts/value.mjs";
        document.title=value+"ready"</script>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    sys.spare.enabled = true;
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    let mut dispatched = 0;
    let mut prefetched = false;
    for _ in 0..96 {
        let ran = sys.spare.queued.is_some();
        if ran {
            sys.spare.advance();
            dispatched += 1;
        }
        tab.session.now += 20;
        tab.poll(&mut sys);
        if !tab.session.starting() {
            break;
        }
        if ran && !sys.requests.is_empty() && sys.routes.is_empty() {
            // A V8 round trip owns the next turn until its reply arrives.
            // A resolved module must still queue its continuation at once.
            let queued = sys.spare.queued.is_some();
            assert!(queued ^ tab.session.awaiting_v8(), "stalled after a cache hit");
            prefetched |= queued;
        }
    }
    assert!(prefetched);
    assert!(dispatched >= 2);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "module:ready");
    assert_eq!(sys.requests.len(), 1);
}
