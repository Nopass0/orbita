//! Instance handles have meaning only within this Activity. Native slots
//! contain opaque register aliases. The caller cannot choose a field offset.
use super::*;
use crate::dex::{INSTANCE_FIELDS, INSTANCE_INTS, INSTANCES, InstanceResult};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    Allocated,
    Initializing,
    Ready,
}

#[derive(Clone)]
pub(super) struct Instance {
    class: u8,
    phase: Phase,
    fields: [Option<i64>; INSTANCE_FIELDS],
    array: Option<Vec<i32>>,
    array_field: Option<u8>,
}

#[derive(Clone, Copy)]
pub(super) struct Invocation {
    nested: bool,
    slot: u8,
    result: InstanceResult,
}

impl Invocation {
    pub(super) fn delegate(&mut self, caller: &Self) -> Result<()> {
        if self.slot != caller.slot || self.result.constructor() != caller.result.constructor() {
            return Err(Bad);
        }
        self.nested = true;
        Ok(())
    }
}

impl State {
    pub(super) fn allocate_instance(&mut self, class: u8) -> Result<Value> {
        if self.instances.len() >= INSTANCES {
            return Err(Error::Budget);
        }
        let slot = self.instances.len() as u8;
        self.instances.push(Instance {
            class,
            phase: Phase::Allocated,
            fields: [None; INSTANCE_FIELDS],
            array: None,
            array_field: None,
        });
        Ok(Value::Instance(slot))
    }

    fn instance(&mut self, slot: u8) -> Result<&mut Instance> {
        self.instances.get_mut(usize::from(slot)).ok_or(Bad)
    }

    fn array_owner(&mut self, frame: &Frame, write: bool) -> Result<(u8, &mut Instance)> {
        let method = frame.member.ok_or(Bad)?;
        let owner = self.instance(method.slot)?;
        let allowed = if write {
            method.result == InstanceResult::Init
                && owner.phase == Phase::Initializing
                && owner.array_field.is_none()
        } else {
            !method.result.constructor()
                && owner.phase == Phase::Ready
                && owner.array_field.is_some()
        };
        if !allowed {
            return Err(Bad);
        }
        Ok((method.slot, owner))
    }

    pub(super) fn new_ints(&mut self, frame: &Frame, count: i32, src: &[Value]) -> Result<Value> {
        let (slot, owner) = self.array_owner(frame, true)?;
        let n = usize::try_from(count).map_err(|_| Bad)?;
        if owner.array.is_some() || (!src.is_empty() && n != src.len()) {
            return Err(Bad);
        }
        if n > INSTANCE_INTS {
            return Err(Error::Budget);
        }
        let mut cells = vec![0; n];
        for (dst, value) in cells.iter_mut().zip(src) {
            *dst = value.int()?;
        }
        owner.array = Some(cells);
        Ok(Value::Ints(slot))
    }

    pub(super) fn put_int(
        &mut self,
        frame: &Frame,
        array: Value,
        index: i32,
        value: i32,
    ) -> Result<()> {
        let (slot, owner) = self.array_owner(frame, true)?;
        if array != Value::Ints(slot) {
            return Err(Bad);
        }
        *owner
            .array
            .as_mut()
            .ok_or(Bad)?
            .get_mut(usize::try_from(index).map_err(|_| Bad)?)
            .ok_or(Bad)? = value;
        Ok(())
    }

    pub(super) fn ints(&mut self, frame: &Frame, id: u8) -> Result<&[i32]> {
        let (slot, owner) = self.array_owner(frame, false)?;
        if id != slot {
            return Err(Bad);
        }
        owner.array.as_deref().ok_or(Bad)
    }

    pub(super) fn instance_frame(
        &mut self,
        p: &Program,
        class: u8,
        method: u16,
        result: InstanceResult,
        args: &[Value],
    ) -> Result<Frame> {
        let [Value::Instance(slot), rest @ ..] = args else {
            return Err(Bad);
        };
        let object = self.instance(*slot)?;
        let valid = if result == InstanceResult::RecordInit {
            object.phase == Phase::Allocated
                && rest.len() == 6
                && rest.chunks_exact(2).all(|pair| wide::value(pair).is_ok())
                && p.methods
                    .get(usize::from(method))
                    .and_then(Option::as_ref)
                    .is_some_and(|m| m.pairs == 0b0101010)
        } else {
            rest.iter().all(|v| matches!(v, Value::Int(_)))
                && match result {
                    InstanceResult::Init => object.phase == Phase::Allocated,
                    InstanceResult::Marker => {
                        object.phase == Phase::Allocated && rest.last() == Some(&Value::Int(0))
                    }
                    _ => object.phase == Phase::Ready && rest.len() <= 1,
                }
        };
        if !valid || object.class != class {
            return Err(Bad);
        }
        let mut frame = Frame::new(p, usize::from(method), args)?;
        frame.member = Some(Invocation {
            nested: false,
            slot: *slot,
            result,
        });
        Ok(frame)
    }

    pub(super) fn record_frame(
        &mut self,
        p: &Program,
        frame: &Frame,
        first: u8,
        class: u8,
        method: u16,
    ) -> Result<Frame> {
        if !self.initializing_provider(p, frame.method) || usize::from(first) + 7 > frame.regs.len()
        {
            return Err(Bad);
        }
        let mut args = [Value::Int(0); 7];
        args[0] = frame.get(first)?;
        for offset in [1u8, 3, 5] {
            let n = frame.long(first + offset)?;
            let i = usize::from(offset);
            args[i..i + 2].copy_from_slice(&wide::words(n));
        }
        self.instance_frame(p, class, method, InstanceResult::RecordInit, &args)
    }

    pub(super) fn provider_field(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        index: usize,
        register: u8,
        store: bool,
    ) -> Result<()> {
        let provider = p.provider.as_ref().ok_or(Bad)?;
        if store {
            if !self.initializing_provider(p, frame.method)
                || self.fields.get(index) != Some(&Value::Int(0))
            {
                return Err(Bad);
            }
        } else if self.provider != Some(factory::ProviderPhase::Attached)
            || frame.method != provider.create
            || provider.clinit.is_none()
        {
            return Err(Bad);
        }
        let value = if store {
            frame.get(register)?
        } else {
            *self.fields.get(index).ok_or(Bad)?
        };
        match (p.fields.get(index), value) {
            (Some(Field::ProviderRecord(class)), Value::Instance(slot)) => {
                let object = self.instance(slot)?;
                if object.class != *class || object.phase != Phase::Ready {
                    return Err(Bad);
                }
            }
            (
                Some(Field::ProviderFlag),
                Value::Group(
                    kind @ crate::dex::GroupKind::Scalar(crate::dex::ScalarKind::Flag),
                    slot,
                ),
            ) => {
                self.groups.ready(kind, slot)?;
            }
            _ => return Err(Bad),
        }
        if store {
            self.fields[index] = value;
        } else {
            frame.put(register, value);
        }
        Ok(())
    }

    pub(super) fn instance_parent(&mut self, frame: &Frame, args: &[Value]) -> Result<()> {
        let Some(Invocation {
            slot,
            result: InstanceResult::Init | InstanceResult::RecordInit,
            ..
        }) = frame.member
        else {
            return Err(Bad);
        };
        let object = self.instance(slot)?;
        if frame.ip != 1 || args != [Value::Instance(slot)] || object.phase != Phase::Allocated {
            return Err(Bad);
        }
        object.phase = Phase::Initializing;
        Ok(())
    }

    pub(super) fn finish_instance(
        &mut self,
        method: Invocation,
        value: Option<Value>,
    ) -> Result<()> {
        let object = self.instance(method.slot)?;
        match (method.result, value) {
            (InstanceResult::RecordInit, None)
                if !method.nested
                    && object.phase == Phase::Initializing
                    && object.fields[..3].iter().all(Option::is_some)
                    && object.fields[3].is_none()
                    && object.array.is_none() =>
            {
                object.phase = Phase::Ready;
            }
            (InstanceResult::Init | InstanceResult::Marker, None)
                if object.phase == Phase::Initializing
                    && object.array.is_some() == object.array_field.is_some() =>
            {
                // The terminal constructor initializes fields. Only the
                // outermost return makes the instance observable.
                if !method.nested {
                    object.phase = Phase::Ready;
                }
            }
            (InstanceResult::Mutation, None)
            | (InstanceResult::Int, Some(Value::Int(_)))
            | (InstanceResult::Boolean, Some(Value::Int(0 | 1)))
                if object.phase == Phase::Ready => {}
            _ => return Err(Bad),
        }
        Ok(())
    }

    pub(super) fn instance_field(
        &mut self,
        frame: &mut Frame,
        kind: Field,
        index: usize,
        (actor, register): (u8, u8),
        store: bool,
    ) -> Result<()> {
        match kind {
            Field::MemberInt(class, offset)
            | Field::MutableInt(class, offset)
            | Field::MemberLong(class, offset) => {
                let long = matches!(kind, Field::MemberLong(..));
                let method = frame.member.ok_or(Bad)?;
                if frame.get(actor)? != Value::Instance(method.slot) {
                    return Err(Bad);
                }
                let instance = self.instance(method.slot)?;
                if instance.class != class {
                    return Err(Bad);
                }
                let cell = instance.fields.get_mut(usize::from(offset)).ok_or(Bad)?;
                if store {
                    if matches!(kind, Field::MutableInt(..))
                        && method.result == InstanceResult::Mutation
                    {
                        if instance.phase != Phase::Ready || cell.is_none() {
                            return Err(Bad);
                        }
                        *cell = Some(i64::from(frame.get(register)?.int()?));
                        return Ok(());
                    }
                    let expected = if long {
                        InstanceResult::RecordInit
                    } else {
                        InstanceResult::Init
                    };
                    if method.result != expected
                        || instance.phase != Phase::Initializing
                        || cell.is_some()
                    {
                        return Err(Bad);
                    }
                    *cell = Some(if long {
                        frame.long(register)?
                    } else {
                        i64::from(frame.get(register)?.int()?)
                    });
                } else {
                    if instance.phase != Phase::Ready {
                        return Err(Bad);
                    }
                    let n = cell.ok_or(Bad)?;
                    if long {
                        frame.put_long(register, n)?;
                    } else {
                        frame.put(register, Value::Int(i32::try_from(n).map_err(|_| Bad)?));
                    }
                }
            }
            Field::MemberInts(class, offset) => {
                let (id, owner) = self.array_owner(frame, store)?;
                if usize::from(offset) >= INSTANCE_FIELDS
                    || owner.class != class
                    || owner.array.is_none()
                    || frame.get(actor)? != Value::Instance(id)
                {
                    return Err(Bad);
                }
                if store {
                    if frame.get(register)? != Value::Ints(id) {
                        return Err(Bad);
                    }
                    owner.array_field = Some(offset);
                } else {
                    if owner.array_field != Some(offset) {
                        return Err(Bad);
                    }
                    frame.put(register, Value::Ints(id));
                }
            }
            Field::Instance(class) | Field::CreatedInstance(class) => {
                if frame.member.is_some() || frame.get(actor)? != Value::This {
                    return Err(Bad);
                }
                let field = *self.fields.get(index).ok_or(Bad)?;
                let value = if store { frame.get(register)? } else { field };
                let Value::Instance(slot) = value else {
                    return Err(Bad);
                };
                let object = self.instance(slot)?;
                if object.class != class || object.phase != Phase::Ready {
                    return Err(Bad);
                }
                if store {
                    let owner = match kind {
                        Field::CreatedInstance(_) => self.screen.create,
                        _ => self.screen.init,
                    };
                    if frame.method != owner || field != Value::Int(0) {
                        return Err(Bad);
                    }
                    self.fields[index] = value;
                } else {
                    frame.put(register, value);
                }
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Activity {
        crate::Package::inspect(include_bytes!("../../tests/intervals/Intervals.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn tally_private_mutators_retain_values_and_argb_across_relaunch() {
        let package = || {
            crate::Package::inspect(include_bytes!("../../tests/tally/Tally.apk").to_vec()).unwrap()
        };
        let pkg = package();
        pkg.installable().unwrap();
        let mut app = pkg.launch().unwrap();
        assert_eq!(app.content_background(), Some(0xff243d16));
        assert_eq!(app.column_gravity(), Some((0.5, 0.5)));
        assert_eq!(app.views()[0].color, Some(u32::MAX));
        assert_eq!(app.views().len(), 4);
        assert_eq!(app.views()[0].text, "0");
        for (button, expected) in [(2, "0"), (1, "1"), (1, "2"), (2, "1")] {
            app.click(button).unwrap();
            assert_eq!(app.views()[0].text, expected);
            assert_eq!(app.state.instances.len(), 1);
            assert!(app.needs_save());
        }
        let mut reopened = package()
            .launch_with(app.state.preferences.clone())
            .unwrap();
        assert_eq!(reopened.views()[0].text, "1");
        reopened.click(3).unwrap();
        assert_eq!(reopened.views()[0].text, "0");
        assert_eq!(app.views()[0].text, "1");
    }

    #[test]
    fn instance_slots_are_independent_and_bounded_across_events() {
        let mut app = launch();
        for _ in 0..30 {
            for expected in ["15", "65", "50"] {
                app.click(2).unwrap();
                assert_eq!(app.views()[1].text, expected);
                assert_eq!(app.state.instances.len(), 2);
            }
        }
        let fields = &app.state.fields;
        assert_eq!(
            fields.iter().filter(|v| **v == Value::Instance(0)).count(),
            1
        );
        assert_eq!(
            fields.iter().filter(|v| **v == Value::Instance(1)).count(),
            1
        );
        let mut copy = app.state.clone();
        let original = app.state.instances[0].fields;
        copy.instances[0].fields[0] = Some(-99);
        assert_eq!(app.state.instances[0].fields, original);
        for _ in 2..INSTANCES {
            copy.allocate_instance(0).unwrap();
        }
        assert_eq!(copy.allocate_instance(0), Err(Error::Budget));
        assert_eq!(app.state.instances.len(), 2);
    }

    #[test]
    fn integer_array_lifetime_is_bound_to_one_terminal_constructor_and_one_field() {
        use InstanceResult::*;
        let mut app =
            crate::Package::inspect(include_bytes!("../../tests/pnginfo/PngInfo.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap();
        let state = &mut app.state;
        assert_eq!(state.instances[0].array.as_deref(), Some(&[2, 6][..]));
        assert_eq!(state.instances[1].array.as_deref(), Some(&[4, 6][..]));
        let p = &app.program;
        let (class, method) = p.methods[p.screens[&p.entry].init]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .find_map(|op| {
                if let Op::Invoke {
                    target: Call::Instance(class, id, Init),
                    argc: 3,
                    ..
                } = op
                {
                    Some((*class, *id))
                } else {
                    None
                }
            })
            .unwrap();
        let fresh = state.allocate_instance(class).unwrap();
        let mut frame = state
            .instance_frame(
                p,
                class,
                method,
                Init,
                &[fresh, Value::Int(1), Value::Int(2)],
            )
            .unwrap();
        assert!(state.new_ints(&frame, 1, &[]).is_err());
        frame.ip = 1;
        state.instance_parent(&frame, &[fresh]).unwrap();
        assert_eq!(state.new_ints(&frame, -1, &[]), Err(Bad));
        assert_eq!(
            state.new_ints(&frame, INSTANCE_INTS as i32 + 1, &[]),
            Err(Error::Budget)
        );
        assert_eq!(state.new_ints(&frame, 1, &[Value::This]), Err(Bad));
        let token = state.new_ints(&frame, INSTANCE_INTS as i32, &[]).unwrap();
        let member = frame.member.unwrap();
        assert_eq!(token, Value::Ints(member.slot));
        assert!(state.new_ints(&frame, 1, &[]).is_err());
        assert!(state.finish_instance(member, None).is_err());
        for (key, index) in [
            (token, -1),
            (token, INSTANCE_INTS as i32),
            (Value::Ints(0), 0),
        ] {
            assert_eq!(state.put_int(&frame, key, index, 9), Err(Bad));
        }
        let last = (INSTANCE_INTS - 1) as i32;
        state.put_int(&frame, token, last, 9).unwrap();
        frame.put(1, token);
        let field = Field::MemberInts(class, 0);
        state
            .instance_field(&mut frame, field, 0, (0, 1), true)
            .unwrap();
        assert_eq!(state.put_int(&frame, token, last, 10), Err(Bad));
        assert!(
            state
                .instance_field(&mut frame, field, 0, (0, 1), true)
                .is_err()
        );
        state.finish_instance(member, None).unwrap();
        frame.member = Some(Invocation {
            result: Int,
            ..member
        });
        assert!(state.ints(&frame, 0).is_err());
        assert!(
            state
                .instance_field(&mut frame, Field::MemberInts(class, 1), 0, (0, 1), false)
                .is_err()
        );
        let data = state.ints(&frame, member.slot).unwrap();
        assert_eq!(data[0], 0);
        assert_eq!(data[last as usize], 9);
    }

    #[test]
    fn delegated_constructor_keeps_the_same_slot_private_until_the_outer_return() {
        use InstanceResult::*;
        let mut app =
            crate::Package::inspect(include_bytes!("../../tests/blocks/Blocks.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap();
        let p = &app.program;
        let state = &mut app.state;
        let (class, method) = p.methods[p.screens[&p.entry].init]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .find_map(|op| {
                if let Op::Invoke {
                    target: Call::Instance(class, id, Marker),
                    ..
                } = op
                {
                    Some((*class, *id))
                } else {
                    None
                }
            })
            .unwrap();
        let fresh = state.allocate_instance(class).unwrap();
        for bad in [
            Value::Int(1),
            Value::Int(-1),
            Value::This,
            Value::Instance(0),
        ] {
            assert!(
                state
                    .instance_frame(p, class, method, Marker, &[fresh, bad])
                    .is_err()
            );
        }
        let outer = state
            .instance_frame(p, class, method, Marker, &[fresh, Value::Int(0)])
            .unwrap()
            .member
            .unwrap();
        let mut nested = Invocation {
            result: Init,
            ..outer
        };
        assert!(nested.delegate(&Invocation { slot: 0, ..outer }).is_err());
        assert!(
            nested
                .delegate(&Invocation {
                    result: Int,
                    ..outer
                })
                .is_err()
        );
        nested.delegate(&outer).unwrap();
        assert!(state.finish_instance(nested, None).is_err());
        state.instance(outer.slot).unwrap().phase = Phase::Initializing;
        state.finish_instance(nested, None).unwrap();
        assert!(state.instance(outer.slot).unwrap().phase == Phase::Initializing);
        state.finish_instance(outer, None).unwrap();
        assert!(state.instance(outer.slot).unwrap().phase == Phase::Ready);
        assert!(state.finish_instance(outer, None).is_err());
    }

    #[test]
    fn pending_wrong_class_and_repeated_instance_operations_are_denied() {
        let mut app = launch();
        let p = &app.program;
        let state = &mut app.state;
        let screen = p.screens[&p.entry];
        let calls = p.methods[screen.init]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .find_map(|op| {
                if let Op::Invoke {
                    target: Call::Instance(class, id, InstanceResult::Init),
                    ..
                } = op
                {
                    Some((*class, *id))
                } else {
                    None
                }
            })
            .unwrap();
        let (class, id) = calls;
        let fresh = state.allocate_instance(class).unwrap();
        let valid = [fresh, Value::Int(1), Value::Int(2)];
        for (ty, args) in [
            (class + 1, valid),
            (class, [Value::Instance(0), Value::Int(0), Value::Int(0)]),
            (class, [Value::This, Value::Int(0), Value::Int(0)]),
            (class, [fresh, Value::Int(0), Value::This]),
        ] {
            assert!(
                state
                    .instance_frame(p, ty, id, InstanceResult::Init, &args)
                    .is_err()
            );
        }
        let mut frame = state
            .instance_frame(p, class, id, InstanceResult::Init, &valid)
            .unwrap();
        let active = frame.member.unwrap();
        assert!(state.finish_instance(active, None).is_err());
        assert!(state.instance_parent(&frame, &[fresh]).is_err());
        frame.ip = 1;
        assert!(
            state
                .instance_parent(&frame, &[Value::Instance(0)])
                .is_err()
        );
        state.instance_parent(&frame, &[fresh]).unwrap();
        assert!(state.instance_parent(&frame, &[fresh]).is_err());
        let first = p.methods[usize::from(id)].as_ref().unwrap().registers - 3;
        let slot = Field::MemberInt(class, 0);
        let args = (first, first + 1);
        assert!(
            state
                .instance_field(&mut frame, slot, 0, args, false)
                .is_err()
        );
        state
            .instance_field(&mut frame, slot, 0, args, true)
            .unwrap();
        assert!(
            state
                .instance_field(&mut frame, slot, 0, args, true)
                .is_err()
        );
        assert!(state.finish_instance(active, Some(Value::Int(1))).is_err());
        assert!(
            state
                .finish_instance(
                    Invocation {
                        slot: 0,
                        nested: false,
                        result: InstanceResult::Boolean
                    },
                    Some(Value::Int(2))
                )
                .is_err()
        );
    }
}
