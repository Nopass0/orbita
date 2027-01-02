//! The platform field denotes the event's typed atomic accessor. This is a
//! closed platform class descriptor, with no pointers or delegated host
//! reflection. Its visibility flag belongs to this Field instance only.
use super::*;

struct PlatformField {
    value: Value,
    visible: bool,
}
impl PlatformField {
    fn declared(owner: Value, expected: ClassId, name: &str) -> Result<Self> {
        if owner != Value::Class(expected) || name != "theUnsafe" {
            return Err(Bad);
        }
        Ok(Self {
            value: Value::AtomicAccessor,
            visible: false,
        })
    }
    fn accessibility(&mut self, receiver: Value, enabled: Value) -> Result<()> {
        if receiver != Value::AtomicField {
            return Err(Bad);
        }
        self.visible = match enabled {
            Value::Int(0) => false,
            Value::Int(1) => true,
            _ => return Err(Bad),
        };
        Ok(())
    }
    fn read(&self, receiver: Value, target: Value) -> Result<Value> {
        if !self.visible || receiver != Value::AtomicField || target != Value::Int(0) {
            return Err(Bad);
        }
        Ok(self.value)
    }
}

#[derive(Default)]
pub(super) struct Access {
    pub(super) calls: usize,
    steps: usize,
    returned: Vec<usize>,
    declared: Option<PlatformField>,
    member: Option<(u16, Value)>,
}
impl Access {
    pub(super) fn completed(&self) -> usize {
        self.returned.len()
    }
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    pub(super) fn validate(&self, body: &Inherited) -> Result<Value> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let plan = map
            .init
            .as_ref()
            .and_then(|m| m.accessor.as_ref())
            .ok_or(Bad)?;
        let [init, search, getter] = plan.keys();
        let (field, value) = self.member.ok_or(Bad)?;
        if self.calls == 0
            || self.steps < self.calls
            || self.returned.as_slice() != [search, init, getter]
            || field != plan.field
            || value != Value::AtomicAccessor
            || self
                .declared
                .as_ref()
                .is_none_or(|d| !d.visible || d.value != value)
        {
            return Err(Bad);
        }
        Ok(value)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        self.validate(body)?;
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|a| a.map.init.as_ref())
            .ok_or(Bad)?;
        let [search, init, getter] = self.returned.as_slice() else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue atomic returned={}/{} initializer={}/{} getter={}/{} member={} destination={} calls={} steps={}",
            search>>16,search&65535,init>>16,init&65535,getter>>16,getter&65535,self.member.ok_or(Bad)?.0,link.local_access,self.calls,self.steps).map_err(|_|Bad)
    }
}
impl Event<'_> {
    fn lookup_atomic(&mut self, body: &Inherited, app: usize, run: &mut Access) -> Result<Value> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|a| a.map.init.as_ref())
            .ok_or(Bad)?;
        let plan = link.accessor.as_ref().ok_or(Bad)?;
        let id = plan.keys()[1];
        let mut active = self.enter_linked(body, app, id, &[])?;
        loop {
            let op = run.step(self, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Class(dst, ty) if ty == plan.class() => frame.put(dst, Value::Class(ty)),
                Op::Label(dst, key) if key == plan.name => frame.put(dst, Value::String(key)),
                Op::Invoke {
                    target: Call::Local(target),
                    args,
                    argc: 2,
                } if target == plan.declared && run.declared.is_none() => {
                    let Value::String(name) = frame.get(args[1])? else {
                        return Err(Bad);
                    };
                    run.declared = Some(PlatformField::declared(
                        frame.get(args[0])?,
                        plan.class(),
                        link.labels.get(&name).ok_or(Bad)?,
                    )?);
                    frame.result = Some(Value::AtomicField);
                }
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value)
                }
                Op::Return(Some(reg))
                    if run.declared.is_some() && frame.get(reg)? == Value::AtomicField =>
                {
                    run.returned.push(id);
                    return frame.get(reg);
                }
                _ => return Err(Bad),
            }
        }
    }
    pub(super) fn start_access(&mut self, body: &Inherited, app: usize) -> Result<Access> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|a| a.map.init.as_ref())
            .ok_or(Bad)?;
        let plan = link.accessor.as_ref().ok_or(Bad)?;
        let [init, _, getter] = plan.keys();
        let mut run = Access::default();
        let mut active = self.enter_linked(body, app, init, &[])?;
        loop {
            let op = run.step(self, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Invoke {
                    target: Call::Local(target),
                    argc: 0,
                    ..
                } if target == usize::from(plan.search.id) && run.returned.is_empty() => {
                    frame.result = Some(self.lookup_atomic(body, app, &mut run)?);
                }
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value)
                }
                Op::Invoke {
                    target: Call::Local(target),
                    args,
                    argc: 2,
                } if target == plan.accessible => run
                    .declared
                    .as_mut()
                    .ok_or(Bad)?
                    .accessibility(frame.get(args[0])?, frame.get(args[1])?)?,
                Op::Invoke {
                    target: Call::Local(target),
                    args,
                    argc: 2,
                } if target == plan.read => {
                    frame.result = Some(
                        run.declared
                            .as_ref()
                            .ok_or(Bad)?
                            .read(frame.get(args[0])?, frame.get(args[1])?)?,
                    )
                }
                Op::Startup(StartupOp::Cast { object, interface })
                    if interface == plan.cast && frame.get(object)? == Value::AtomicAccessor => {}
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }) if field == plan.field
                    && frame.get(src)? == Value::AtomicAccessor
                    && run.member.is_none() =>
                {
                    run.member = Some((field, frame.get(src)?))
                }
                Op::Return(None) if run.member.is_some() => {
                    run.returned.push(init);
                    break;
                }
                _ => return Err(Bad),
            }
        }
        let mut getter_frame = self.enter_linked(body, app, getter, &[])?;
        let Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x62,
        }) = run.step(self, &mut getter_frame)?
        else {
            return Err(Bad);
        };
        let (stored, value) = run.member.ok_or(Bad)?;
        if field != stored {
            return Err(Bad);
        }
        getter_frame.frame.put(dst, value);
        let Op::Return(Some(reg)) = run.step(self, &mut getter_frame)? else {
            return Err(Bad);
        };
        if getter_frame.frame.get(reg)? != value {
            return Err(Bad);
        }
        run.returned.push(getter);
        run.validate(body)?;
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_platform_field_has_no_general_read_or_visibility_side_effect() {
        let class = ClassId::Defined(29);
        let open = || PlatformField::declared(Value::Class(class), class, "theUnsafe").unwrap();
        let mut field = open();
        let null = Value::Int(0);
        let handle = Value::AtomicField;
        assert!(PlatformField::declared(Value::Application, class, "theUnsafe").is_err());
        assert!(PlatformField::declared(Value::Class(class), class, "value").is_err());
        assert!(field.read(handle, null).is_err());
        assert!(
            field
                .accessibility(Value::Application, Value::Int(1))
                .is_err()
        );
        assert!(field.accessibility(handle, Value::Int(2)).is_err());
        field.accessibility(handle, Value::Int(1)).unwrap();
        assert!(field.read(handle, Value::BaseContext).is_err());
        assert!(field.read(Value::AtomicAccessor, null).is_err());
        assert_eq!(field.read(handle, null).unwrap(), Value::AtomicAccessor);
        assert!(open().read(handle, null).is_err());
        field.accessibility(handle, Value::Int(0)).unwrap();
        assert!(field.read(handle, null).is_err());
    }
}
