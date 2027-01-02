//! Member and static loads preserve DEX widths. Only the accessor returned
//! by the verified map initializer can issue these four atomic operations.
use super::*;
impl Access<'_> {
    pub(super) fn static_read(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        id: u16,
    ) -> Result<()> {
        let Op::Startup(StartupOp::ReadStatic { dst, field, opcode }) = run.step(event, active)?
        else {
            return Err(Bad);
        };
        if field != id {
            return Err(Bad);
        }
        match (opcode, self.state.static_value(field)?) {
            (0x60, Cell::Initial(StaticValue::Int(n))) => active.frame.put(dst, Value::Int(n)),
            (0x61, Cell::Initial(StaticValue::Long(n))) => active.frame.put_long(dst, n)?,
            (0x62, Cell::Reference(Value::AtomicAccessor)) => {
                active.frame.put(dst, Value::AtomicAccessor)
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
    pub(super) fn member(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        id: u16,
        index: usize,
    ) -> Result<(u8, u64)> {
        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }) = run.step(event, active)?
        else {
            return Err(Bad);
        };
        if active.frame.get(receiver)? != self.record.receiver || field != id {
            return Err(Bad);
        }
        Ok((dst, self.record.payload.word(index)?))
    }
    pub(super) fn empty_table(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
    ) -> Result<()> {
        let get = self
            .body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.search())
            .ok_or(Bad)?;
        let (reg, reference) = self.member(run, event, active, get.table, get.index)?;
        if reference != 0 {
            return Err(Bad);
        }
        active.frame.put(reg, NULL);
        Ok(())
    }
    pub(super) fn size_control(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
    ) -> Result<i32> {
        let link = self
            .body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.map.init.as_ref())
            .ok_or(Bad)?;
        let control = link.layout.targets.first().ok_or(Bad)?;
        let (dst, raw) = self.member(run, event, active, control.id, control.index)?;
        let value = u32::try_from(raw).map_err(|_| Bad)? as i32;
        active.frame.put(dst, Value::Int(value));
        Ok(value)
    }
    pub(super) fn range(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        id: u16,
        target: Value,
    ) -> Result<(u8, i64)> {
        let Op::Startup(StartupOp::Range { first, method }) = run.step(event, active)? else {
            return Err(Bad);
        };
        // Two words for the receiver and target, two for the displacement
        // and at most four more for expected and replacement values.
        if method != id
            || first.checked_add(7).is_none()
            || active.frame.get(first)? != Value::AtomicAccessor
            || active.frame.get(first + 1)? != target
        {
            return Err(Bad);
        }
        Ok((first + 4, active.frame.long(first + 2)?))
    }
}

impl Formatting {
    pub(super) fn store_member(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        id: u16,
        receiver: Value,
    ) -> Result<Value> {
        let Op::Field {
            store: true,
            actor,
            register,
            field,
        } = self.step(event, active)?
        else {
            return Err(Bad);
        };
        if id != field || active.frame.get(actor)? != receiver {
            return Err(Bad);
        }
        active.frame.get(register)
    }

    pub(super) fn call_wide(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        method: usize,
        values: [Value; 4],
        wide: u8,
    ) -> Result<[Value; 4]> {
        let Op::Invoke {
            target: Call::Local(id),
            argc: 4,
            args,
        } = self.step(event, active)?
        else {
            return Err(Bad);
        };
        let mut actual = [NULL; 4];
        active.frame.arguments(&mut actual, &args, wide)?;
        if method != id || values != actual {
            return Err(Bad);
        }
        Ok(actual)
    }
}
