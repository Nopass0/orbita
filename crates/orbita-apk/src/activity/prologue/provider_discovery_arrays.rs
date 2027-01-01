//! Initialize the array-backed set using the original Java class and
//! constructors. A backing store has a type even when its length is zero.
use super::*;

impl Event<'_> {
    pub(in super::super::super) fn array_service(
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
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let f = b.factory.as_ref().ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let a = i.arrays.as_ref().ok_or(Bad)?;
        let thread = self.executor.thread_id().ok_or(Error::Framework)?;
        let d = &mut r.probe.deferred;
        let s = &mut d.construction;
        let h = &mut d.heap;
        let actor = s.actor.ok_or(Bad)?;
        if Some(thread) != r.probe.affinity.owner
            || !d.gate.invoking(thread, actor, f.constructor)
            || s.initialized.is_some()
        {
            return Err(Bad);
        }
        let step = slot.checked_sub(a.slot).ok_or(Bad)?;
        let (id, object) = match step {
            0 => (i.clinit, None),
            1 => (a.init, Some(s.set.ok_or(Bad)?)),
            2 => (a.sized, Some(s.set.ok_or(Bad)?)),
            _ => return Err(Bad),
        };
        if h.current(id)? != object {
            return Err(Bad);
        }
        match (step, op) {
            (0, Op::NewIntArray(dst, src)) => {
                frame.put(dst, h.empty_array(a.types[0], frame.get(src)?)?)
            }
            (0, Op::NewArray(dst, src)) => {
                frame.put(dst, h.empty_array(a.types[1], frame.get(src)?)?)
            }
            (
                0,
                Op::Startup(StartupOp::Store {
                    field,
                    opcode: 0x69,
                    src,
                }),
            ) => {
                let index = a.arrays.iter().position(|&f| f == field).ok_or(Bad)?;
                let value = frame.get(src)?;
                h.backing(value, a.types[index])?;
                h.publish(field, value)?;
            }
            (0, Op::Return(None)) => {
                h.finish(i.clinit)?;
                for (index, &field) in a.arrays.iter().enumerate() {
                    h.backing(h.read(i.clinit, field)?, a.types[index])?;
                }
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(target),
                    argc: 2,
                    args,
                },
            ) if target == usize::from(a.sized)
                && Some(frame.get(args[0])?) == object
                && frame.get(args[1])? == Value::Int(0) =>
            {
                h.enter(a.sized, object)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + a.slot + 2,
                    &[frame.get(args[0])?, frame.get(args[1])?],
                )?;
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(target),
                    argc: 1,
                    args,
                },
            ) if target == usize::from(link.object_init) && Some(frame.get(args[0])?) == object => {
                h.platform(i.collection, "Ljava/lang/Object;", &[frame.get(args[0])?])?;
            }
            (
                2,
                Op::Startup(StartupOp::ReadStatic {
                    field,
                    dst,
                    opcode: 0x62,
                }),
            ) if a.arrays.contains(&field) => {
                frame.put(dst, h.read(i.clinit, field)?);
            }
            (
                2,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if Some(frame.get(actor)?) == object => {
                let value = frame.get(register)?;
                if field == a.size {
                    if value != Value::Int(0) {
                        return Err(Bad);
                    }
                } else {
                    let n = a.members.iter().position(|&f| f == field).ok_or(Bad)?;
                    if value != h.read(i.clinit, a.arrays[n])? {
                        return Err(Bad);
                    }
                }
                h.put(object.ok_or(Bad)?, field, value)?;
            }
            (1 | 2, Op::Return(None)) => {
                let set = object.ok_or(Bad)?;
                h.empty_set(set, i.clinit, a.arrays, a.members, a.types, a.size)?;
                h.finish(id)?;
                if step == 1 {
                    s.initialized = Some(set);
                }
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_arrays(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let i = b.instance.as_ref().ok_or(Bad)?;
        let a = i.arrays.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        let h = &d.heap;
        let s = &d.construction;
        let set = h.value(s.actor.ok_or(Bad)?, i.callbacks)?;
        let level = s.level.ok_or(Bad)?;
        if Some(set) != s.initialized || Some(level) != d.level || s.helper.is_none() || level < 19
        {
            return Err(Bad);
        }
        let size = h.empty_set(set, i.clinit, a.arrays, a.members, a.types, a.size)?;
        let calls = self.calls.get(a.slot..a.slot + 3).ok_or(Bad)?;
        let steps = self.steps.get(a.slot..a.slot + 3).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider collection={}/{} clinit={} calls={} steps={} arrays={},{} ctor={} calls={} steps={} sized={} calls={} steps={} size={} callbacks={} sdk={}",
                 link.file,i.collection,i.clinit,calls[0],steps[0],a.arrays[0],a.arrays[1],a.init,calls[1],steps[1],a.sized,calls[2],steps[2],size,i.callbacks,level).map_err(|_|Bad)?;
        if i.internal.is_some() {
            return self.report_helper(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}-><init>{}",
            link.file,
            i.helper_ctor,
            i.helper_name.escape_default(),
            i.helper_signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
