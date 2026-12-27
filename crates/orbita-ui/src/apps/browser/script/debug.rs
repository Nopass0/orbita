//! Debugging is opt-in and local to one inspected document. Ordinary
//! sessions release script text after evaluating it as before.
use super::{Engine, Session};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use orbita_js::{Debugger, Point};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::apps::browser) enum CallStep {
    Into,
    Out,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::apps::browser) struct Program {
    pub url: String,
    pub text: Arc<str>,
    pub module: bool,
    pub external: bool,
}

pub(in crate::apps::browser) struct Recording {
    page: String,
    pub programs: Vec<Program>,
    pub controls: Arc<Debugger>,
    // Preserve marks only on an explicit reload of the same document and
    // only at the same ordinal with identical code, URL and script type.
    carry: Vec<(Point, Program)>,
}

impl Recording {
    pub(in crate::apps::browser) fn reload(
        page: &str,
        old: Option<&Self>,
        pause: bool,
    ) -> Box<Self> {
        let controls = Arc::new(Debugger::default());
        if pause {
            controls.pause_next();
        }
        let mut carry = Vec::new();
        if let Some(old) = old.filter(|old| old.page == page) {
            for point in old.controls.points() {
                if let Some(script) = old.programs.get(usize::from(point.source) - 1) {
                    carry.push((point, script.clone()));
                }
            }
        }
        Box::new(Self {
            page: String::from(page),
            controls,
            programs: Vec::new(),
            carry,
        })
    }

    pub(super) fn add(&mut self, url: &str, text: &str, module: bool, external: bool) -> u16 {
        let source = (self.programs.len() + 1) as u16;
        let program = Program {
            url: String::from(url),
            text: Arc::from(text),
            module,
            external,
        };
        self.carry.retain(|(point, old)| {
            if point.source != source {
                return true;
            }
            if old == &program {
                self.controls.set(*point, true);
            }
            false
        });
        self.programs.push(program);
        source
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        // A worker could still be finishing its current bounded slice.
        self.controls.detach();
    }
}

impl Session {
    pub(in crate::apps::browser) fn inspector_engine(&self) -> &'static str {
        if self.native { "V8" } else { "QuickJS" }
    }

    pub fn trace(&self) -> Option<&orbita_js::Trace> {
        self.paused.as_ref()?.0.trace()
    }

    pub fn paused_at(&self) -> Option<Point> {
        self.paused.as_ref().map(|(_, point, _)| *point)
    }
    pub(in crate::apps::browser) fn can_step_call(&self, action: CallStep) -> bool {
        self.recording.is_some()
            && self.paused.as_ref().is_some_and(|(realm, _, _)| realm.can_step_call(action))
    }

    pub(in crate::apps::browser) fn step_call(&mut self, action: CallStep) -> bool {
        if self.recording.is_some()
            && let Some((realm, _, _)) = self.paused.as_mut()
            && realm.step_call(action)
        {
            self.resume_debugger(false);
            return true;
        }
        false
    }

    pub fn resume_debugger(&mut self, step: bool) {
        if step && let Some(rec) = &self.recording {
            rec.controls.pause_next();
        }
        if let Some((realm, _, stopped)) = self.paused.take() {
            // The browser's independent IPC budget includes all service
            // calls but must not charge the user for inspecting a trace.
            self.waiting_since = after_pause(self.waiting_since, stopped, self.now);
            self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
        }
    }
    pub fn end_debugger(&mut self) {
        self.recording = None;
        self.resume_debugger(false);
    }
    pub(super) fn stop_at(&mut self, realm: Box<Engine>, point: Point) {
        self.paused = Some((realm, point, self.now));
        if self.recording.is_none() || self.hidden {
            self.resume_debugger(false);
        }
    }
    pub(super) fn check_debugger(&mut self, url: &str) {
        if self
            .recording
            .as_ref()
            .is_some_and(|rec| self.hidden || rec.page != url)
        {
            self.end_debugger();
        }
    }
}

fn after_pause(start: Option<u64>, stopped: u64, now: u64) -> Option<u64> {
    start.map(|s| s.saturating_add(now.saturating_sub(stopped)))
}

#[test]
fn inspection_excludes_only_parked_time_without_renewing_the_ipc_budget() {
    let second = after_pause(Some(100), 200, 300_200);
    assert_eq!(second, Some(300_100));
    let third = after_pause(second, 301_000, 900_000);
    assert_eq!(900_000 - third.unwrap(), 900);
    assert_eq!(after_pause(third, 900_100, 900_000), third);
    assert_eq!(after_pause(None, 0, 900_000), None);
}
