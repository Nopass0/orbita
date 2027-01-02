//! Execute the signed capacity constructor against the unshared record.
//! The table sizing helper is scalar native code, including both clamps.
use super::*;

struct AbstractMap {
    identity: Value,
    method: usize,
    // AbstractMap lazily publishes keySet and values on their first access.
    views: [Option<Value>; 2],
}

struct Sizing {
    input: i32,
    result: i32,
    returned: usize,
}
#[derive(Default)]
pub(super) struct Construction {
    pub(super) calls: usize,
    pub(super) steps: usize,
    parent: Option<AbstractMap>,
    sizing: Option<Sizing>,
    stored: Option<(u16, i64, i32)>,
    returned: Option<usize>,
}
impl Construction {
    pub(super) fn control(&self) -> Result<i32> {
        Ok(self.stored.ok_or(Bad)?.2)
    }
    pub(super) fn completed(&self) -> usize {
        usize::from(self.sizing.is_some()) + usize::from(self.returned.is_some())
    }
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        state: &map_init::State,
        request: &Requested,
    ) -> Result<()> {
        self.validate_constructor(body, state, request)?;
        let (_, offset, value) = self.stored.ok_or(Bad)?;
        if !request.payload.only_int(offset, value)? {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn validate_constructor(
        &self,
        body: &Inherited,
        state: &map_init::State,
        request: &Requested,
    ) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|a| a.map.init.as_ref())
            .ok_or(Bad)?;
        let plan = link.build.as_ref().ok_or(Bad)?;
        let parent = self.parent.as_ref().ok_or(Bad)?;
        let (field, offset, value) = self.stored.ok_or(Bad)?;
        if parent.identity != request.receiver
            || parent.method != plan.base
            || parent.views != [None, None]
            || self.calls == 0
            || self.steps < self.calls
            || self.returned != Some(plan.keys()[0])
            || field != plan.field
            || state.offset_for(body, field)? != offset
        {
            return Err(Bad);
        }
        if request.capacity >= 1 << 29 {
            if self.sizing.is_some() || value != 1 << 30 {
                return Err(Bad);
            }
        } else {
            let sized = self.sizing.as_ref().ok_or(Bad)?;
            if request.capacity < 0
                || sized.returned != plan.keys()[1]
                || sized.result != value
                || sized.input <= 0
                || value < sized.input
                || !(value as u32).is_power_of_two()
                || value / 2 >= sized.input
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, request: &Requested, out: &mut dyn core::fmt::Write) -> Result<()> {
        let parent = self.parent.as_ref().ok_or(Bad)?;
        let (field, offset, value) = self.stored.ok_or(Bad)?;
        let (file, ty, method) = request.constructor;
        writeln!(out,"APK prologue map_object allocated={}/{} slots={} capacity={} returned={}/{} base={} field={} offset={} value={} calls={} steps={}",
            file,ty,request.payload.count()?,request.capacity,file,method,parent.method,field,offset,value,self.calls,self.steps).map_err(|_|Bad)?;
        if let Some(sizing) = &self.sizing {
            writeln!(
                out,
                "APK prologue table_size returned={}/{} input={} result={}",
                sizing.returned >> 16,
                sizing.returned & 65535,
                sizing.input,
                sizing.result
            )
            .map_err(|_| Bad)?
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn construct_map(
        &mut self,
        body: &Inherited,
        app: usize,
        state: &map_init::State,
        request: &Requested,
    ) -> Result<Construction> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let link = map.init.as_ref().ok_or(Bad)?;
        let plan = link.build.as_ref().ok_or(Bad)?;
        let [ctor, size] = plan.keys();
        if state.returned != Some(map.definition.2)
            || request.constructor.2 != plan.constructor.id
            || !matches!(request.receiver, Value::ConcurrentMap(_))
            || !request.payload.empty()?
        {
            return Err(Bad);
        }
        let mut active = self.enter_linked(
            body,
            app,
            ctor,
            &[request.receiver, Value::Int(request.capacity)],
        )?;
        let mut run = Construction::default();
        loop {
            let op = run.step(self, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == plan.base
                    && frame.get(args[0])? == request.receiver
                    && run.parent.is_none() =>
                {
                    run.parent = Some(AbstractMap {
                        identity: frame.get(args[0])?,
                        method: id,
                        views: [None, None],
                    });
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == usize::from(plan.size.id)
                    && run.parent.is_some()
                    && run.sizing.is_none() =>
                {
                    let Value::Int(input) = frame.get(args[0])? else {
                        return Err(Bad);
                    };
                    let mut helper = self.enter_linked(body, app, size, &[Value::Int(input)])?;
                    let Op::Return(Some(src)) = run.step(self, &mut helper)? else {
                        return Err(Bad);
                    };
                    let Value::Int(result) = helper.frame.get(src)? else {
                        return Err(Bad);
                    };
                    run.sizing = Some(Sizing {
                        input,
                        result,
                        returned: size,
                    });
                    frame.result = Some(Value::Int(result));
                }
                Op::Result(dst) if run.sizing.is_some() => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value)
                }
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                } if frame.get(actor)? == request.receiver
                    && field == plan.field
                    && run.parent.is_some()
                    && run.stored.is_none() =>
                {
                    let offset = state.offset_for(body, field)?;
                    let Value::Int(value) = frame.get(register)? else {
                        return Err(Bad);
                    };
                    request.payload.initialize_int(offset, value)?;
                    run.stored = Some((field, offset, value));
                }
                Op::Return(None) if run.stored.is_some() => {
                    run.returned = Some(ctor);
                    break;
                }
                _ => return Err(Bad),
            }
        }
        run.validate(body, state, request)?;
        Ok(run)
    }
}
