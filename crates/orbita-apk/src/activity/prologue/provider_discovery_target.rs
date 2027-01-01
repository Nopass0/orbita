//! The primary DEX's packed-switch loads a table from the secondary DEX.
//! Each enum's values() executes in its own defining file, against the
//! fields published by that enum's already completed static initializer.
use super::*;

pub(super) const MAPS: [Value; 2] = [
    Value::Object(usize::MAX - 710),
    Value::Object(usize::MAX - 711),
];
pub(super) const LISTENER_CLONE: Value = Value::Object(usize::MAX - 714);
const CLONES: [Value; 2] = [
    Value::Object(usize::MAX - 712),
    Value::Object(usize::MAX - 713),
];

#[derive(Default)]
pub(super) struct Selection {
    pub arrays: [switch::Array; 2],
    pub ready: bool,
    pub event: Option<Value>,
    key: Option<i32>,
    selected: Option<(u16, Value)>,
    returned: Option<Value>,
    suspended: Option<(Value, i32, (u16, Value))>,
    listener_values: Option<Vec<Value>>,
}

impl Selection {
    pub(super) fn clone_id(&self, object: Value) -> Result<usize> {
        CLONES
            .iter()
            .position(|&v| v == object)
            .filter(|&i| !self.arrays[i].values.is_empty())
            .ok_or(Bad)
    }
    pub(super) fn map_id(&self, object: Value) -> Result<usize> {
        MAPS.iter().position(|&v| v == object).ok_or(Bad)
    }
    pub(super) fn ordinal(&self, i: usize, object: Value) -> Result<Value> {
        let n = self
            .arrays
            .get(i)
            .ok_or(Bad)?
            .values
            .iter()
            .position(|&v| v == object)
            .ok_or(Bad)?;
        Ok(Value::Int(n as i32))
    }
    // Enum.compareTo compares ordinals only within the declaring enum.
    // Use the actual signed State.values() result retained by the switch.
    pub(super) fn compare_states(&self, left: Value, right: Value) -> Result<i32> {
        if !self.ready {
            return Err(Bad);
        }
        let Value::Int(l) = self.ordinal(1, left)? else {
            return Err(Bad);
        };
        let Value::Int(r) = self.ordinal(1, right)? else {
            return Err(Bad);
        };
        l.checked_sub(r).ok_or(Bad)
    }
    fn take(&mut self, expected: Value) -> Result<Value> {
        self.returned.take().filter(|&v| v == expected).ok_or(Bad)
    }
    pub(super) fn selected(&self) -> Result<Value> {
        if !self.ready || self.key.is_none() {
            return Err(Bad);
        }
        self.selected.map(|(_, object)| object).ok_or(Bad)
    }
    // A second getTargetState reuses the already published tables.
    // Keep the original event receipt distinct from the fresh return.
    pub(super) fn begin_dispatch(&mut self, event: Value) -> Result<()> {
        if self.suspended.is_some() || self.returned.is_some() || !self.ready {
            return Err(Bad);
        }
        self.ordinal(0, event)?;
        self.suspended = Some((
            self.event.ok_or(Bad)?,
            self.key.ok_or(Bad)?,
            self.selected.ok_or(Bad)?,
        ));
        self.event = Some(event);
        self.key = None;
        self.selected = None;
        Ok(())
    }
    pub(super) fn finish_dispatch(&mut self, event: Value) -> Result<Value> {
        if self.event != Some(event) || self.suspended.is_none() {
            return Err(Bad);
        }
        let returned = self.result()?;
        let (original, key, selected) = self.suspended.take().ok_or(Bad)?;
        self.event = Some(original);
        self.key = Some(key);
        self.selected = Some(selected);
        Ok(returned)
    }
    // The adapter's own switch initializer calls the signed values()
    // again. Its array must have a new identity and the same constants.
    pub(super) fn begin_listener_values(&mut self) -> Result<()> {
        if !self.ready
            || self.suspended.is_some()
            || self.returned.is_some()
            || self.listener_values.is_some()
            || !self.arrays[0].complete()
        {
            return Err(Bad);
        }
        self.listener_values = Some(Vec::new());
        Ok(())
    }
    pub(super) fn finish_listener_values(&mut self) -> Result<Vec<Value>> {
        self.take(LISTENER_CLONE)?;
        let values = self.listener_values.take().ok_or(Bad)?;
        if values.is_empty() || values != self.arrays[0].values {
            return Err(Bad);
        }
        Ok(values)
    }
    pub(super) fn result(&mut self) -> Result<Value> {
        self.take(self.selected()?)
    }
}

impl Event<'_> {
    pub(super) fn target_service(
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
        let current = r
            .probe
            .guard_owner
            .unwrap_or(r.probe.current(r.bundle.selected.ok_or(Bad)?));
        let b = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .and_then(|g| g.selection.as_ref())
            .ok_or(Bad)?;
        let step = slot.checked_sub(b.slot).ok_or(Bad)?;
        let target = &mut r.probe.selection;
        let repeated = step == 2
            && target.ready
            && target.listener_values.is_some()
            && r.probe.guard_owner.is_some();
        if !matches!(step, 0) && target.ready && !repeated {
            return Err(Bad);
        }
        match (step, op) {
            (_, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if frame.ip == 1 && field == b.selector && !target.ready => {
                self.provider_frame(state, start, link.slot + b.slot + 1, &[])?;
                let probe = &state.discovery.as_ref().ok_or(Bad)?.probe;
                if !probe.selection.ready {
                    return Err(Bad);
                }
                frame.put(dst, probe.read_map(0)?);
            }
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if frame.ip == 1
                && field == b.selector
                && target.ready
                && target.suspended.is_some()
                && r.probe.guard_owner.is_some() =>
            {
                frame.put(dst, r.probe.read_map(0)?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if target.ready
                && id == b.ordinal as usize
                && Some(frame.get(args[0])?) == target.event =>
            {
                frame.result = Some(target.ordinal(0, frame.get(args[0])?)?);
            }
            (0, Op::GetInt(dst, array, index)) if target.ready && frame.get(array)? == MAPS[0] => {
                let Value::Int(n) = frame.get(index)? else {
                    return Err(Bad);
                };
                let key = *target.arrays[0]
                    .entries
                    .get(usize::try_from(n).map_err(|_| Bad)?)
                    .ok_or(Bad)?;
                if target.key.replace(key).is_some() {
                    return Err(Bad);
                }
                frame.put(dst, Value::Int(key));
            }
            (
                0,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if target.ready && target.selected.is_none() => {
                let key = target.key.ok_or(Bad)?;
                if key <= 0 || b.cases.get(key as usize - 1) != Some(&field) {
                    return Err(Bad);
                }
                let read = b.results.iter().find(|a| a.reference == field).ok_or(Bad)?;
                let info = b.values.get(1).ok_or(Bad)?;
                let (object, _, _) = r.probe.heap.constant(info.init, read.field, info.ty)?;
                target.selected = Some((field, object));
                frame.put(dst, object);
            }
            (0, Op::Return(Some(src)))
                if frame.get(src)? == target.selected()? && target.returned.is_none() =>
            {
                target.returned = Some(frame.get(src)?);
                return Ok(true);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) => {
                let i = b
                    .tables
                    .iter()
                    .position(|a| a.call as usize == id)
                    .ok_or(Bad)?;
                if !target.arrays[i].values.is_empty() {
                    return Err(Bad);
                }
                self.provider_frame(state, start, link.slot + b.slot + 2 + i, &[])?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .selection
                        .take(CLONES[i])?,
                );
            }
            (
                1,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) => {
                let i = b.tables.iter().position(|a| a.field == field).ok_or(Bad)?;
                r.probe.publish_map(i, frame.get(src)?)?;
            }
            (
                1,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) => {
                let value = if let Some(i) = b.tables.iter().position(|a| a.field == field) {
                    r.probe.read_map(i)?
                } else {
                    let (i, read) = b
                        .tables
                        .iter()
                        .enumerate()
                        .find_map(|(i, table)| {
                            table
                                .reads
                                .iter()
                                .find(|read| read.reference == field)
                                .map(|read| (i, read))
                        })
                        .ok_or(Bad)?;
                    let info = b.values.get(i).ok_or(Bad)?;
                    let heap = if i == 0 {
                        &r.probe.primary
                    } else {
                        &r.probe.heap
                    };
                    heap.constant(info.init, read.field, info.ty)?.0
                };
                frame.put(dst, value);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) => {
                let i = b
                    .tables
                    .iter()
                    .position(|a| a.ordinal as usize == id)
                    .ok_or(Bad)?;
                frame.result = Some(target.ordinal(i, frame.get(args[0])?)?);
            }
            (1, _) => return r.probe.switch_op(op, frame),
            (2 | 3, _) => {
                let i = step - 2;
                let clone_id = if repeated { LISTENER_CLONE } else { CLONES[i] };
                let destination = if repeated {
                    target.listener_values.as_mut().ok_or(Bad)?
                } else {
                    &mut target.arrays[i].values
                };
                let info = b.values.get(i).ok_or(Bad)?;
                let heap = if i == 0 {
                    &r.probe.primary
                } else {
                    &r.probe.heap
                };
                match op {
                    Op::Startup(StartupOp::ReadStatic {
                        dst,
                        field,
                        opcode: 0x62,
                    }) if field == info.field => {
                        frame.put(dst, heap.read(info.init, field)?);
                    }
                    Op::Invoke {
                        target: Call::Local(id),
                        argc: 1,
                        args,
                    } if id == info.clone as usize
                        && frame.get(args[0])? == heap.read(info.init, info.field)?
                        && destination.is_empty() =>
                    {
                        *destination = heap.clone_constants(frame.get(args[0])?, info.ty)?;
                        frame.result = Some(clone_id);
                    }
                    Op::Startup(StartupOp::Cast { object, interface })
                        if interface == info.array
                            && !destination.is_empty()
                            && frame.get(object)? == clone_id => {}
                    Op::Return(Some(src))
                        if frame.get(src)? == clone_id
                            && !destination.is_empty()
                            && target.returned.is_none() =>
                    {
                        target.returned = Some(frame.get(src)?);
                        return Ok(true);
                    }
                    _ => return Err(Error::Framework),
                }
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_target(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let action = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|init| init.eager.iter().find(|b| b.index == current))
            .and_then(|b| b.activation.as_ref())
            .ok_or(Bad)?;
        let guard = action.guard.as_ref().ok_or(Bad)?;
        let b = guard.selection.as_ref().ok_or(Bad)?;
        let state = &self.probe.selection;
        let (field, value) = state.selected.ok_or(Bad)?;
        let selected = b.results.iter().find(|a| a.reference == field).ok_or(Bad)?;
        if state.selected()? != value
            || state.returned.is_some()
            || !state.arrays.iter().all(switch::Array::complete)
        {
            return Err(Bad);
        }
        let range = b.slot..b.slot + 4;
        let calls = self.calls.get(range.clone()).ok_or(Bad)?;
        let steps = self.steps.get(range).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        let event = b.values.first().ok_or(Bad)?;
        let status = b.values.get(1).ok_or(Bad)?;
        writeln!(out,"APK prologue provider switch={}/{} calls={} steps={} events={} values=1/{} calls={} steps={} states={} values={}/{} calls={} steps={}",
            link.file,b.clinit,calls[1],steps[1],state.arrays[0].entries.len(),event.entry,calls[2],steps[2],
            state.arrays[1].entries.len(),link.file,status.entry,calls[3],steps[3]).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider target_ref={}/{} method=1/{} calls={} steps={} key={} field={} state={}",
            link.file,guard.getter,b.getter,calls[0],steps[0],state.key.ok_or(Bad)?,selected.field,selected.name.escape_default()).map_err(|_|Bad)?;
        if guard.transition.is_some() {
            return self.report_transition(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            guard.update,
            action.target.escape_default(),
            guard.update_name.escape_default(),
            guard.update_signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;
    #[test]
    fn provider_initialization_reused_selector_keeps_first_event_and_requires_another_return() {
        let old_event = Value::Object(71);
        let new_event = Value::Object(72);
        let old_state = Value::Object(81);
        let new_state = Value::Object(82);
        let mut s = Selection {
            ready: true,
            event: Some(old_event),
            key: Some(1),
            selected: Some((11, old_state)),
            ..Default::default()
        };
        s.arrays[0].values = alloc::vec![old_event, new_event];
        assert!(s.begin_dispatch(old_state).is_err());
        s.begin_dispatch(new_event).unwrap();
        assert!(s.begin_dispatch(new_event).is_err());
        assert!(s.finish_dispatch(new_event).is_err());
        s.key = Some(2);
        s.selected = Some((12, new_state));
        assert!(s.finish_dispatch(new_event).is_err());
        s.returned = Some(new_state);
        assert!(s.finish_dispatch(old_event).is_err());
        assert_eq!(s.finish_dispatch(new_event), Ok(new_state));
        assert_eq!(s.selected(), Ok(old_state));
        assert_eq!((s.event, s.key), (Some(old_event), Some(1)));
        assert!(s.finish_dispatch(new_event).is_err());
    }

    #[test]
    fn provider_initialization_state_comparison_uses_the_state_enum_and_ordinal_difference() {
        let mut s = Selection::default();
        let a = Value::Object(301);
        let b = Value::Object(300);
        let c = Value::Object(302);
        let event = Value::Object(303);
        s.arrays[1].values = alloc::vec![c, a, b];
        s.arrays[0].values = alloc::vec![event];
        assert!(s.compare_states(a, b).is_err());
        s.ready = true;
        assert_eq!(s.compare_states(c, b), Ok(-2));
        assert_eq!(s.compare_states(a, c), Ok(1));
        assert_eq!(s.compare_states(b, b), Ok(0));
        assert!(s.compare_states(event, c).is_err());
        assert!(s.compare_states(a, Value::Int(0)).is_err());
    }
}
