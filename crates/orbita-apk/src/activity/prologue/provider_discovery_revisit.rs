//! A class created by a nested dependency still appears in the outer
//! discovered set. Re-enter the signed initializer on that class token.
//! It must take the cache hit, close its own trace, and return the same
//! object without invoking a second constructor or modifying the cache.
use super::*;
use alloc::collections::BTreeMap;
use bundle::{VISITING, token};
use trace::CHILD_LABEL;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Begun,
    Named,
    Open,
    Checked,
    Map,
    Found,
    Reopened,
    Loaded,
    Closing,
    Returned,
}

pub(super) struct Revisit {
    index: usize,
    step: Step,
    label: String,
    expected: Value,
    result: Option<Value>,
    closed: Option<usize>,
}

impl Revisit {
    fn advance(&mut self, from: Step, to: Step) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }

    fn returned(&self) -> bool {
        self.step == Step::Returned && self.closed.is_some() && self.result == Some(self.expected)
    }
}

impl Probe {
    pub(in super::super) fn hits(&self) -> usize {
        self.revisits.len()
    }
    pub(super) fn revisiting(&self) -> bool {
        self.revisits
            .last()
            .is_some_and(|r| r.step != Step::Returned)
    }

    pub(in super::super) fn revisit(
        &mut self,
        index: usize,
        cache: &BTreeMap<usize, Value>,
    ) -> Result<()> {
        let (root, value) = self.root.ok_or(Bad)?;
        if !self.parents.is_empty()
            || self.raised.is_some()
            || self.returns.is_some()
            || self.caught.is_none()
            || self.revisiting()
            || root == index
            || self.revisits.iter().any(|r| r.index == index)
            || self.receiver.publication.confirm(cache, root)? != value
        {
            return Err(Bad);
        }
        let completed = self
            .completed
            .iter()
            .find(|v| v.index == index)
            .ok_or(Bad)?;
        if completed.receiver.publication.confirm(cache, index)? != completed.value {
            return Err(Bad);
        }
        self.reflected.reenter(self.cached, self.tag)?;
        self.revisits.push(Revisit {
            index,
            step: Step::Begun,
            label: String::new(),
            expected: completed.value,
            result: None,
            closed: None,
        });
        Ok(())
    }

    pub(in super::super) fn walked(
        &self,
        index: usize,
        cache: &BTreeMap<usize, Value>,
    ) -> Result<()> {
        let (root, first) = self.root.ok_or(Bad)?;
        if self.revisiting() || self.receiver.publication.confirm(cache, root)? != first {
            return Err(Bad);
        }
        if index == root {
            if !self.revisits.is_empty() {
                return Err(Bad);
            }
        } else {
            let hit = self.revisits.last().ok_or(Bad)?;
            if hit.index != index || !hit.returned() || cache.get(&index) != Some(&hit.expected) {
                return Err(Bad);
            }
        }
        Ok(())
    }

    pub(in super::super) fn exhausted(
        &self,
        found: &BTreeSet<usize>,
        cache: &BTreeMap<usize, Value>,
    ) -> Result<()> {
        let (root, first) = self.root.ok_or(Bad)?;
        if !found.contains(&root)
            || !self.parents.is_empty()
            || self.revisiting()
            || cache.len() != found.len()
            || self.revisits.len() + 1 != found.len()
            || self.receiver.publication.confirm(cache, root)? != first
            || self.revisits.iter().any(|hit| {
                !hit.returned()
                    || !found.contains(&hit.index)
                    || cache.get(&hit.index) != Some(&hit.expected)
            })
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn revisit_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let bundle = trace.bundle.as_ref().ok_or(Bad)?;
        let sites = &bundle.initialize.as_ref().ok_or(Bad)?.launch;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let hit = r.probe.revisits.last_mut().ok_or(Bad)?;
        let visiting = r.bundle.visiting.as_ref().ok_or(Bad)?;
        let cache = r.helper.resolved.as_ref().ok_or(Bad)?;
        let class = token(hit.index)?;
        if !visiting.is_empty()
            || cache.get(&hit.index) != Some(&hit.expected)
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(sites.simple) && frame.get(args[0])? == class => {
                let name = &bundle.classes.get(hit.index).ok_or(Bad)?.name;
                let label = name.rsplit('.').next().ok_or(Bad)?;
                if label.is_empty() || label.contains('$') {
                    return Err(Bad);
                }
                hit.advance(Step::Begun, Step::Named)?;
                hit.label = label.into();
                frame.result = Some(CHILD_LABEL);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(trace.lookup.begin) && frame.get(args[0])? == CHILD_LABEL => {
                hit.advance(Step::Named, Step::Open)?;
                r.trace.request_child(&hit.label)?;
                self.provider_frame(state, start, link.slot + 6, &[CHILD_LABEL])?;
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(sites.contains)
                && frame.get(args[0])? == VISITING
                && frame.get(args[1])? == class =>
            {
                hit.advance(Step::Open, Step::Checked)?;
                frame.result = Some(Value::Int(i32::from(visiting.contains(&hit.index))));
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == link.collections[1].2 && frame.get(receiver)? == HELPER => {
                match hit.step {
                    Step::Checked => hit.step = Step::Map,
                    Step::Found => hit.step = Step::Reopened,
                    _ => return Err(Bad),
                }
                frame.put(dst, r.helper.read(field)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if frame.get(args[0])? == MAP && frame.get(args[1])? == class => {
                let value = if id == usize::from(sites.has) {
                    hit.advance(Step::Map, Step::Found)?;
                    Value::Int(i32::from(cache.contains_key(&hit.index)))
                } else if id == usize::from(sites.get) {
                    hit.advance(Step::Reopened, Step::Loaded)?;
                    let value = *cache.get(&hit.index).ok_or(Bad)?;
                    hit.result = Some(value);
                    value
                } else {
                    return Err(Bad);
                };
                frame.result = Some(value);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 0,
                ..
            } if id == usize::from(trace.lookup.end) => {
                hit.advance(Step::Loaded, Step::Closing)?;
                let slot = trace
                    .begin
                    .closing
                    .as_ref()
                    .and_then(|c| c.slot)
                    .ok_or(Bad)?;
                r.trace.request_end(1, &hit.label)?;
                self.provider_frame(state, start, link.slot + slot, &[])?;
            }
            Op::Return(Some(src))
                if hit.result == Some(frame.get(src)?) && hit.result == Some(hit.expected) =>
            {
                hit.closed = Some(r.trace.closed_at(1, &hit.label)?);
                hit.advance(Step::Closing, Step::Returned)?;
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
    fn provider_initialization_cache_hit_keeps_identity_and_requires_its_own_trace() {
        let object = Value::Object(17);
        let mut hit = Revisit {
            index: 1,
            step: Step::Reopened,
            label: "Owner".into(),
            expected: object,
            result: None,
            closed: None,
        };
        assert!(hit.advance(Step::Loaded, Step::Closing).is_err());
        hit.advance(Step::Reopened, Step::Loaded).unwrap();
        hit.result = Some(object);
        hit.advance(Step::Loaded, Step::Closing).unwrap();
        hit.advance(Step::Closing, Step::Returned).unwrap();
        assert!(!hit.returned());
        hit.closed = Some(1);
        assert!(hit.returned());
        hit.result = Some(Value::Object(18));
        assert!(!hit.returned());
        assert!(hit.advance(Step::Begun, Step::Named).is_err());
    }
}
