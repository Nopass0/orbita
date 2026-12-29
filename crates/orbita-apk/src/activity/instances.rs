//! Instance handles have meaning only within this Activity. Native slots
//! contain opaque register aliases. The caller cannot choose a field offset.
use super::*;
use crate::dex::{INSTANCE_FIELDS, INSTANCES, InstanceResult};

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
    fields: [Option<i32>; INSTANCE_FIELDS],
}

#[derive(Clone, Copy)]
pub(super) struct Invocation {
    nested: bool,
    slot: u8,
    result: InstanceResult,
}

impl Invocation {
    pub(super) fn delegate(&mut self, caller: &Self) -> Result<()> {
        if self.slot != caller.slot || !self.result.constructor() || !caller.result.constructor() {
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
        });
        Ok(Value::Instance(slot))
    }

    fn instance(&mut self, slot: u8) -> Result<&mut Instance> {
        self.instances.get_mut(usize::from(slot)).ok_or(Bad)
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
        let valid = rest.iter().all(|v| matches!(v, Value::Int(_)))
            && match result {
                InstanceResult::Init => object.phase == Phase::Allocated,
                InstanceResult::Marker => {
                    object.phase == Phase::Allocated && rest.last() == Some(&Value::Int(0))
                }
                _ => object.phase == Phase::Ready && rest.len() <= 1,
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

    pub(super) fn instance_parent(&mut self, frame: &Frame, args: &[Value]) -> Result<()> {
        let Some(Invocation {
            slot,
            result: InstanceResult::Init,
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
            (InstanceResult::Init | InstanceResult::Marker, None)
                if object.phase == Phase::Initializing =>
            {
                // The terminal constructor initializes fields. Only the
                // outermost return makes the instance observable.
                if !method.nested {
                    object.phase = Phase::Ready;
                }
            }
            (InstanceResult::Int, Some(Value::Int(_)))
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
            Field::MemberInt(class, offset) => {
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
                    if method.result != InstanceResult::Init
                        || instance.phase != Phase::Initializing
                        || cell.is_some()
                    {
                        return Err(Bad);
                    }
                    *cell = Some(frame.get(register)?.int()?);
                } else {
                    if instance.phase != Phase::Ready {
                        return Err(Bad);
                    }
                    frame.put(register, Value::Int(cell.ok_or(Bad)?));
                }
            }
            Field::Instance(class) => {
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
                    if frame.method != self.screen.init || field != Value::Int(0) {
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
