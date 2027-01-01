//! Only native method service points get here. Each invoke, including
//! super(...), enters a separately compiled signed body or a bound import.
use super::*;

impl Event<'_> {
    pub(super) fn object_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let primary = entry
            .activation
            .as_ref()
            .and_then(|a| a.event.as_ref())
            .filter(|b| (b.slot..b.slot + b.ids.len()).contains(&slot));
        let executors = entry
            .activation
            .as_ref()
            .and_then(|a| a.guard.as_ref())
            .map(|g| {
                g.pool
                    .as_ref()
                    .map(|p| &p.graph)
                    .filter(|g| (g.slot..g.slot + g.ids.len()).contains(&slot))
                    .unwrap_or(&g.executor)
            })
            .filter(|b| (b.slot..b.slot + b.ids.len()).contains(&slot));
        let (binding, heap) = match (primary, executors) {
            (Some(e), None) => (e, &mut r.probe.primary),
            (None, Some(e)) => (e, &mut r.probe.executors),
            (None, None) => (entry.objects.as_ref().ok_or(Bad)?, &mut r.probe.heap),
            _ => return Err(Bad),
        };
        let method = *binding
            .ids
            .get(slot.checked_sub(binding.slot).ok_or(Bad)?)
            .ok_or(Bad)?;
        let receiver = heap.current(method)?;
        match op {
            Op::Startup(StartupOp::Allocate { dst, kind }) => {
                if let Some(site) = &binding.pool
                    && kind == site.factory
                {
                    heap.set_stem(kind, site.field, site.label, &site.name)?;
                }
                frame.put(dst, heap.allocate(kind)?);
            }
            Op::Result(dst) if binding.pool.is_some() => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Label(dst, id)
                if receiver.is_none() && binding.labels.iter().any(|&(n, _)| n == id) =>
            {
                frame.put(dst, Value::String(id));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let mut values = [Value::Int(0); 5];
                let params = values.get_mut(..argc as usize).ok_or(Bad)?;
                for (target, src) in params.iter_mut().zip(args) {
                    *target = frame.get(src)?;
                }
                let target = u16::try_from(id).map_err(|_| Bad)?;
                if let Some(offset) = binding.ids.iter().position(|&n| n == target) {
                    heap.enter(target, Some(*params.first().ok_or(Bad)?))?;
                    self.provider_frame(state, start, link.slot + binding.slot + offset, params)?;
                } else if let Some(site) = binding.pool.as_ref().filter(|p| p.method == target) {
                    frame.result = Some(heap.create_pool(site.service, site.factory, params)?);
                } else {
                    let (_, ty, name) = binding
                        .imports
                        .iter()
                        .find(|&&(n, _, _)| n == target)
                        .ok_or(Bad)?;
                    heap.platform(*ty, name, params)?;
                }
            }
            Op::Field {
                store: true,
                register,
                actor,
                field,
            } => {
                heap.put(frame.get(actor)?, field, frame.get(register)?)?;
            }
            Op::Startup(StartupOp::Store {
                field,
                src,
                opcode: 0x69,
            }) => {
                heap.publish(field, frame.get(src)?)?;
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) => {
                if primary.is_some() || executors.is_some() {
                    return Err(Bad);
                }
                let &(_, id) = binding
                    .readers
                    .iter()
                    .find(|&&(f, _)| f == field)
                    .ok_or(Bad)?;
                if !heap.ready(id) {
                    let offset = binding.ids.iter().position(|&n| n == id).ok_or(Bad)?;
                    heap.enter(id, None)?;
                    self.provider_frame(state, start, link.slot + binding.slot + offset, &[])?;
                }
                let heap = &state.discovery.as_ref().ok_or(Bad)?.probe.heap;
                frame.put(dst, heap.read(id, field)?);
            }
            Op::NewArray(dst, length) if receiver.is_none() => {
                frame.put(dst, heap.array(frame.get(length)?)?);
            }
            Op::PutObject(src, array, index) if receiver.is_none() => {
                heap.append(frame.get(array)?, frame.get(index)?, frame.get(src)?)?;
            }
            Op::Return(None) => {
                heap.finish(method)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_objects(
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
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let Some(binding) = entry.objects.as_ref() else {
            return Ok(());
        };
        let root = *binding.ids.first().ok_or(Bad)?;
        let range = binding.slot..binding.slot + binding.ids.len();
        let calls = self.calls.get(range.clone()).ok_or(Bad)?;
        let steps = self.steps.get(range).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        let (objects, fields, constants) = self.probe.heap.verify(
            root,
            binding.owner,
            binding.singleton,
            &binding.labels,
            self.probe.deferred.pending_wrapper(),
        )?;
        writeln!(out,"APK prologue provider singleton={}/{} clinit={} methods={} calls={} steps={} objects={} fields={} defaults={} enum={} field={}",
            link.file,binding.owner,root,binding.ids.len(),calls.iter().sum::<usize>(),steps.iter().sum::<usize>(),objects,fields,binding.constants.len(),constants,binding.singleton).map_err(|_|Bad)
    }
}
