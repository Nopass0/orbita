//! Push the initial state before resolving the first upward event.
//! The selector reuses the signed switch class's second published array.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    Preparing,
    Parent,
    Stored,
    Returned,
    Selecting,
    Map,
    Index,
    Case,
    Selected,
    Done,
}

#[derive(Default)]
pub(super) struct Push {
    step: Step,
    parent: Option<Value>,
    key: Option<i32>,
    selected: Option<(u16, Value)>,
}
impl Push {
    fn advance(&mut self, from: Step, to: Step) -> Result<()> {
        if self.step != from {
            return Err(Bad);
        }
        self.step = to;
        Ok(())
    }
    pub(super) fn start(
        &mut self,
        allowance: usize,
        capacity: &mut usize,
        fuel: &mut usize,
    ) -> Result<()> {
        if !(1..=48).contains(&allowance) || *capacity > STEPS || *fuel > *capacity {
            return Err(Bad);
        }
        self.advance(Step::Idle, Step::Preparing)?;
        let grant = allowance.min(STEPS - *capacity);
        *capacity += grant;
        *fuel += grant;
        Ok(())
    }
    pub(super) fn select(&mut self) -> Result<()> {
        self.advance(Step::Returned, Step::Selecting)
    }
    pub(super) fn event(&self) -> Result<Value> {
        if self.step != Step::Done {
            return Err(Bad);
        }
        self.selected.map(|(_, v)| v).ok_or(Bad)
    }
}

impl Event<'_> {
    pub(super) fn resume_push_service(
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
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let resume = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let o = resume.observer.as_ref().ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let x = site.push.as_ref().ok_or(Bad)?;
        let selector = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.selection.as_ref())
            .ok_or(Bad)?;
        let map = r.probe.read_map(1)?;
        let d = &mut r.probe.deferred.delay;
        let heap = &mut r.probe.heap;
        let registry = d.observer.registry()?;
        let reg = &mut d.observer.registration;
        let step = slot.checked_sub(x.slot).ok_or(Bad)?;
        if d.phase != Phase::Registering
            || !matches!(
                (reg.stage, step),
                (Stage::Pushing, 0) | (Stage::Selecting, 1)
            )
            || r.waiting.is_some()
        {
            return Err(Bad);
        }
        let initial = reg.initial.ok_or(Bad)?;
        let parents = heap.value(registry, b.parents)?;
        let p = &mut reg.push;
        match (step, op) {
            (
                0,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == b.parents && frame.get(receiver)? == registry => {
                p.advance(Step::Preparing, Step::Parent)?;
                frame.put(dst, parents);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == x.add as usize
                && frame.get(args[0])? == parents
                && frame.get(args[1])? == initial =>
            {
                p.advance(Step::Parent, Step::Stored)?;
                heap.push_parent(parents, initial, selector.values.get(1).ok_or(Bad)?.ty)?;
                p.parent = Some(initial);
            }
            (0, Op::Return(None)) if p.parent == Some(heap.only_parent(parents)?) => {
                p.advance(Step::Stored, Step::Returned)?;
                return Ok(true);
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == x.rise.selector
                && frame.ip == 1
                && heap.only_parent(parents)? == initial =>
            {
                p.advance(Step::Selecting, Step::Map)?;
                frame.put(dst, map);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == x.rise.ordinal as usize && frame.get(args[0])? == initial => {
                p.advance(Step::Map, Step::Index)?;
                frame.result = Some(r.probe.selection.ordinal(1, initial)?);
            }
            (1, Op::Result(dst)) if p.step == Step::Index => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (1, Op::GetInt(dst, array, index)) if frame.get(array)? == map => {
                p.advance(Step::Index, Step::Case)?;
                let Value::Int(i) = frame.get(index)? else {
                    return Err(Bad);
                };
                let key = *r.probe.selection.arrays[1]
                    .entries
                    .get(usize::try_from(i).map_err(|_| Bad)?)
                    .ok_or(Bad)?;
                p.key = Some(key);
                frame.put(dst, Value::Int(key));
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) => {
                p.advance(Step::Case, Step::Selected)?;
                let key = usize::try_from(p.key.ok_or(Bad)?).map_err(|_| Bad)?;
                if x.rise.cases.get(key.checked_sub(1).ok_or(Bad)?) != Some(&Some(field)) {
                    return Err(Bad);
                }
                let info = selector.values.first().ok_or(Bad)?;
                let (value, _, _) = r.probe.primary.constant(info.init, field, info.ty)?;
                p.selected = Some((field, value));
                frame.put(dst, value);
            }
            (1, Op::Return(Some(src))) if p.selected.ok_or(Bad)?.1 == frame.get(src)? => {
                p.advance(Step::Selected, Step::Done)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_observer_push(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let resume = init
            .bridges
            .as_ref()
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .and_then(|b| b.resume.as_ref())
            .ok_or(Bad)?;
        let o = resume.observer.as_ref().ok_or(Bad)?;
        let site = o.registration.as_ref().ok_or(Bad)?;
        let b = site.target.as_ref().ok_or(Bad)?;
        let x = site.push.as_ref().ok_or(Bad)?;
        let selector = init
            .eager
            .iter()
            .find(|v| v.index == resume.child)
            .and_then(|v| v.activation.as_ref())
            .and_then(|v| v.guard.as_ref())
            .and_then(|v| v.selection.as_ref())
            .ok_or(Bad)?;
        let observer = &self.probe.deferred.delay.observer;
        let p = &observer.registration;
        let heap = &self.probe.heap;
        let parents = heap.value(observer.registry()?, b.parents)?;
        let (field, event) = p.push.selected.ok_or(Bad)?;
        let key = p.push.key.ok_or(Bad)?;
        let info = selector.values.first().ok_or(Bad)?;
        let case = usize::try_from(key)
            .map_err(|_| Bad)?
            .checked_sub(1)
            .ok_or(Bad)?;
        if self.waiting != Some(site.pending())
            || p.stage
                != if site
                    .cleanup
                    .as_ref()
                    .and_then(|c| c.scan.as_ref())
                    .is_some()
                {
                    Stage::Returned
                } else if site.cleanup.is_some() {
                    Stage::Synchronizing
                } else if p.dispatch.returned() {
                    Stage::Dispatched
                } else {
                    Stage::Dispatching
                }
            || p.push.parent != p.initial
            || if site.cleanup.is_some() {
                !heap.list_is_empty(parents)? || p.removal.complete()? != p.initial.ok_or(Bad)?
            } else {
                heap.only_parent(parents)? != p.initial.ok_or(Bad)?
            }
            || x.rise.cases.get(case) != Some(&Some(field))
            || self.probe.primary.constant(info.init, field, info.ty)?.0 != event
            || p.push.event()? != event
        {
            return Err(Bad);
        }
        let calls = self.calls.get(x.slot..x.slot + 2).ok_or(Bad)?;
        let steps = self.steps.get(x.slot..x.slot + 2).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider observer_push={}/{} calls={} steps={} add={} up_ref={}/{} target=1/{} calls={} steps={} selector={} ordinal={} key={} event={}",
            link.file,b.push,calls[0],steps[0],x.add,link.file,x.up,x.rise.method,calls[1],steps[1],x.rise.selector,x.rise.ordinal,key,field).map_err(|_|Bad)?;
        if site.dispatch.is_some() {
            return self.report_observer_dispatch(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            x.dispatch,
            site.owner.escape_default(),
            x.invoke.escape_default(),
            x.descriptor.escape_default()
        )
        .map_err(|_| Bad)
    }
}
