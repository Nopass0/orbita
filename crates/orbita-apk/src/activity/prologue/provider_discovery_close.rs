//! End a checked trace section by running both wrappers from the APK.
//! Keep its interval for diagnostics after the active stack is popped.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
    #[default]
    Idle,
    Requested,
    Read,
    Entered,
    Popped,
    Returned,
}
pub(super) struct Interval {
    section: Section,
    depth: usize,
    ended: usize,
}

impl Lookup {
    pub(in super::super) fn request_end(&mut self, depth: usize, name: &str) -> Result<()> {
        if self.closing != Closing::Idle
            || self.reading
            || self.pending.is_some()
            || self.section.is_none()
            || !self.enabled(APP_TAG)
            || depth == 0
            || self.children.len() != depth
            || self.children.last().map(|s| s.name.as_str()) != Some(name)
        {
            return Err(Bad);
        }
        self.closing = Closing::Requested;
        Ok(())
    }
    pub(super) fn request_finish(&mut self, name: &str) -> Result<()> {
        if self.closing != Closing::Idle
            || self.reading
            || self.pending.is_some()
            || !self.children.is_empty()
            || self.closed.is_empty()
            || self.section.as_ref().map(|s| s.name.as_str()) != Some(name)
            || self.startup_end.is_some()
            || !self.enabled(APP_TAG)
        {
            return Err(Bad);
        }
        self.closing = Closing::Requested;
        Ok(())
    }
    fn close(&mut self, step: usize) -> Result<()> {
        if self.children.is_empty() {
            if self.closing != Closing::Entered
                || self.startup_end.is_some()
                || self.section.as_ref().is_none_or(|s| s.started >= step)
                || self.closed.last().is_none_or(|s| s.ended >= step)
            {
                return Err(Bad);
            }
            self.startup_end = Some(step);
            self.closing = Closing::Popped;
            return Ok(());
        }
        if self.closing != Closing::Entered
            || self.closed.len() >= MAX_ACTIVE
            || self.children.last().is_none_or(|s| s.started >= step)
        {
            return Err(Bad);
        }
        let depth = self.children.len();
        self.closed.push(Interval {
            section: self.children.pop().ok_or(Bad)?,
            depth,
            ended: step,
        });
        self.closing = Closing::Popped;
        Ok(())
    }
    pub(in super::super) fn closed_at(&self, depth: usize, name: &str) -> Result<usize> {
        let mut matching = self
            .closed
            .iter()
            .filter(|s| s.depth == depth && s.section.name == name);
        let ended = matching.next().ok_or(Bad)?.ended;
        if self.closing != Closing::Idle
            || self.children.len() >= depth
            || matching.next().is_some()
        {
            return Err(Bad);
        }
        Ok(ended)
    }
    pub(in super::super) fn recorded(&self, depth: usize) -> Option<(&str, usize)> {
        self.child(depth).or_else(|| {
            self.closed
                .iter()
                .find(|s| s.depth == depth + 1)
                .map(|s| (s.section.name.as_str(), s.section.started))
        })
    }
}

impl Event<'_> {
    pub(in super::super) fn close_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let wrappers = trace.begin.closing.as_ref().ok_or(Bad)?;
        let at = wrappers.slot.ok_or(Bad)?;
        let lookup = &mut state.discovery.as_mut().ok_or(Bad)?.trace;
        match (slot.checked_sub(at), op) {
            (
                Some(0),
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x60,
                }),
            ) if lookup.closing == Closing::Requested && field == trace.begin.sdk => {
                let value = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                if lookup.level.map(Value::Int) != Some(value) {
                    return Err(Bad);
                }
                lookup.closing = Closing::Read;
                frame.put(dst, value);
            }
            (
                Some(0),
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if lookup.closing == Closing::Read
                && id == usize::from(wrappers.api)
                && lookup.enabled(APP_TAG) =>
            {
                lookup.closing = Closing::Entered;
                self.provider_frame(state, start, link.slot + at + 1, &[])?;
            }
            (
                Some(1),
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(wrappers.service) => {
                lookup.close(self.capacity.checked_sub(self.fuel).ok_or(Bad)?)?;
            }
            (Some(1), Op::Return(None)) if lookup.closing == Closing::Popped => {
                lookup.closing = Closing::Returned;
                return Ok(true);
            }
            (Some(0), Op::Return(None)) if lookup.closing == Closing::Returned => {
                lookup.closing = Closing::Idle;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_outer_trace_waits_for_the_last_child_and_wrapper() {
        let mut trace = Lookup::default();
        trace.tag = Some((1, "Trace".into()));
        trace.level = Some(19);
        trace.label = true;
        trace.begin(LABEL, "Startup", 7).unwrap();
        assert!(trace.request_finish("Startup").is_err());
        trace.request_child("First").unwrap();
        trace.begin(CHILD_LABEL, "", 11).unwrap();
        assert!(trace.request_finish("Startup").is_err());
        trace.request_end(1, "First").unwrap();
        trace.closing = Closing::Entered;
        trace.close(15).unwrap();
        assert!(trace.request_finish("Startup").is_err());
        trace.closing = Closing::Idle;
        assert!(trace.request_finish("Other").is_err());
        trace.request_finish("Startup").unwrap();
        assert!(trace.close(16).is_err());
        trace.closing = Closing::Entered;
        assert!(trace.close(15).is_err());
        trace.close(16).unwrap();
        assert!(trace.ended().is_err());
        trace.closing = Closing::Idle;
        assert!(trace.request_finish("Startup").is_err());
        assert!(trace.request_child("Other").is_err());
        trace.returned = true;
        assert_eq!(trace.ended(), Ok(16));
    }
    #[test]
    fn provider_initialization_trace_end_must_close_the_matching_innermost_section_once() {
        let mut trace = Lookup::default();
        trace.tag = Some((1, "Trace".into()));
        trace.level = Some(19);
        trace.label = true;
        trace.begin(LABEL, "Startup", 7).unwrap();
        trace.request_child("First").unwrap();
        trace.begin(CHILD_LABEL, "", 11).unwrap();
        trace.request_child("Second").unwrap();
        trace.begin(CHILD_LABEL, "", 21).unwrap();
        assert!(trace.request_end(1, "First").is_err());
        assert!(trace.request_end(2, "First").is_err());
        trace.request_end(2, "Second").unwrap();
        assert!(trace.request_end(2, "Second").is_err());
        assert!(trace.close(26).is_err());
        trace.closing = Closing::Entered;
        assert!(trace.close(21).is_err());
        trace.close(26).unwrap();
        assert!(trace.close(27).is_err());
        assert!(trace.closed_at(2, "Second").is_err());
        trace.closing = Closing::Idle;
        assert!(trace.child(1).is_none());
        assert_eq!(trace.recorded(1), Some(("Second", 21)));
        assert_eq!(trace.closed_at(2, "Second"), Ok(26));
        assert_eq!(trace.child(0), Some(("First", 11)));
        assert!(trace.request_end(1, "Second").is_err());
        assert!(trace.closed_at(1, "First").is_err());
    }
}
