//! Execute the registry's own popParentState. The stored value and
//! collection identity must match the parent pushed before dispatch.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Progress {
    #[default]
    Idle,
    Begun,
    List,
    Size,
    Index,
    Removed,
    Complete,
}

#[derive(Default)]
pub(super) struct Removal {
    step: Progress,
    pub removed: Option<Value>,
}

impl Removal {
    fn advance(&mut self, from: Progress, to: Progress) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn begin(
        &mut self,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if !(1..=12).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Progress::Idle, Progress::Begun)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }
    pub(super) fn complete(&self) -> Result<Value> {
        if self.step != Progress::Complete {
            return Err(Bad);
        }
        self.removed.ok_or(Bad)
    }
}

impl Event<'_> {
    pub(super) fn resume_pop_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let o = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .and_then(|a| a.observer.as_ref())
            .ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let cleanup = site.cleanup.as_ref().ok_or(Bad)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let (registry, _) = d.observer.verified(
            heap,
            o.fields,
            r.probe.receiver.captured(current)?,
            o.registry,
        )?;
        let reg = &mut d.observer.registration;
        if slot != cleanup.slot
            || d.phase != Phase::Registering
            || reg.stage != Stage::Popping
            || !reg.dispatch.returned()
            || r.probe.guard_owner.is_some()
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let initial = reg.initial.ok_or(Bad)?;
        let list = heap.value(registry, b.parents)?;
        let p = &mut reg.removal;
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == b.parents
                && frame.get(receiver)? == registry
                && heap.only_parent(list)? == initial =>
            {
                p.advance(Progress::Begun, Progress::List)?;
                frame.put(dst, list);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(cleanup.size) && frame.get(args[0])? == list => {
                p.advance(Progress::List, Progress::Size)?;
                frame.result = Some(heap.parent_count(list)?);
            }
            Op::Result(dst) => {
                p.advance(Progress::Size, Progress::Index)?;
                let count = frame.result.take().ok_or(Bad)?;
                frame.put(dst, count);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(cleanup.remove) && frame.get(args[0])? == list => {
                p.advance(Progress::Index, Progress::Removed)?;
                p.removed = Some(heap.pop_parent(list, frame.get(args[1])?, initial)?);
            }
            Op::Return(None) if p.removed == Some(initial) && heap.list_is_empty(list)? => {
                p.advance(Progress::Removed, Progress::Complete)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}
