//! Instantiate the formatter cache only once superclass initialization
//! succeeded. Its final member holds a distinct map from the static cache.
use super::*;

pub(super) struct Instance {
    pub(super) receiver: Value,
    object: Option<(Value, usize)>,
    member: Option<(u16, Value)>,
    record: Option<Requested>,
    calls: usize,
    steps: usize,
    returned: Vec<usize>,
}
impl Instance {
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    fn build(&self) -> Option<&constructor::Construction> {
        self.record.as_ref().and_then(|r| r.build.as_ref())
    }
    pub(super) fn map(&self, receiver: Value, field: u16) -> Result<Value> {
        let record = self.record.as_ref().ok_or(Bad)?;
        if receiver != self.receiver
            || self.member != Some((field, record.receiver))
            || record.build.is_none()
        {
            return Err(Bad);
        }
        Ok(record.receiver)
    }
    pub(super) fn word(&self, receiver: Value, index: usize) -> Result<u64> {
        self.request(receiver)?.payload.word(index)
    }
    pub(super) fn request(&self, receiver: Value) -> Result<&Requested> {
        let record = self.record.as_ref().ok_or(Bad)?;
        if receiver != record.receiver || record.build.is_none() {
            return Err(Bad);
        }
        Ok(record)
    }
    pub(super) fn total_calls(&self) -> usize {
        self.calls + self.build().map_or(0, |s| s.calls)
    }
    pub(super) fn completed(&self) -> usize {
        self.returned.len() + self.build().map_or(0, constructor::Construction::completed)
    }
    pub(super) fn validate(&self, body: &Inherited, chain: &Chain) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let cache = plan.cache.as_ref().ok_or(Bad)?;
        let [child, parent] = cache.keys();
        let record = self.record.as_ref().ok_or(Bad)?;
        let outer = chain.requested.as_ref().ok_or(Bad)?;
        if self.receiver != Value::FormatCache
            || self.object != Some((self.receiver, cache.object))
            || self.member != Some((cache.field, record.receiver))
            || record.receiver == outer.receiver
            || record.receiver != Value::ConcurrentMap(1)
            || record.capacity != cache.capacity
            || record.constructor != outer.constructor
            || record.payload.count()? != outer.payload.count()?
            || self.steps < self.calls
            || self.calls == 0
            || self.returned.as_slice() != [parent, child]
        {
            return Err(Bad);
        }
        let build = self.build().ok_or(Bad)?;
        let state = chain.map.as_ref().ok_or(Bad)?;
        if let Some(call) = chain.call.as_ref().filter(|c| c.inserted()) {
            build.validate_constructor(body, state, record)?;
            call.validate_pair(chain.file.as_deref())?;
            return call.validate_insert(body, record, build.control()?);
        }
        build.validate(body, state, record)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let cache = plan.cache.as_ref().ok_or(Bad)?;
        let record = self.record.as_ref().ok_or(Bad)?;
        let build = self.build().ok_or(Bad)?;
        let [parent, child] = self.returned.as_slice() else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue cache_object allocated={}/{} parent={}/{} returned={}/{} base={} member={} map={}/{} capacity={} control={} calls={} steps={}",
            cache.file,plan.entries[0].allocation,parent>>16,parent&65535,child>>16,child&65535,self.object.ok_or(Bad)?.1,
            self.member.ok_or(Bad)?.0,record.constructor.0,record.constructor.2,record.capacity,build.control()?,self.total_calls(),self.steps+build.steps).map_err(|_|Bad)
    }
}
impl Event<'_> {
    fn cache_parent(
        &mut self,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        instance: &mut Instance,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let cache = plan.cache.as_ref().ok_or(Bad)?;
        let record = chain.requested.as_ref().ok_or(Bad)?;
        let state = chain.map.as_ref().ok_or(Bad)?;
        let parent = cache.keys()[1];
        let mut active = self.enter_linked(body, app, parent, &[instance.receiver])?;
        loop {
            let op = instance.step(self, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == cache.object
                    && frame.get(args[0])? == instance.receiver
                    && instance.object.is_none() =>
                {
                    instance.object = Some((frame.get(args[0])?, id));
                }
                Op::Startup(StartupOp::Allocate { dst, kind })
                    if kind == plan.entries[1].allocation
                        && state.returned == Some(plan.map.definition.2)
                        && instance.object.is_some()
                        && instance.record.is_none() =>
                {
                    let payload = map_init::Payload::new(record.payload.count()?)?;
                    let receiver = Value::ConcurrentMap(1);
                    frame.put(dst, receiver);
                    let Op::Invoke {
                        target: Call::Local(id),
                        args,
                        argc: 2,
                    } = instance.step(self, &mut active)?
                    else {
                        return Err(Bad);
                    };
                    let Value::Int(capacity) = active.frame.get(args[1])? else {
                        return Err(Bad);
                    };
                    if id != usize::from(plan.entries[1].constructor)
                        || active.frame.get(args[0])? != receiver
                        || capacity != cache.capacity
                    {
                        return Err(Bad);
                    }
                    let mut second = Requested {
                        payload,
                        receiver,
                        capacity,
                        constructor: record.constructor,
                        build: None,
                    };
                    second.build = Some(self.construct_map(body, app, state, &second)?);
                    instance.record = Some(second);
                }
                Op::Field {
                    actor,
                    register,
                    field,
                    store: true,
                } if field == cache.field
                    && frame.get(actor)? == instance.receiver
                    && instance.member.is_none()
                    && instance.build().is_some()
                    && frame.get(register)? == instance.record.as_ref().ok_or(Bad)?.receiver =>
                {
                    instance.member = Some((field, frame.get(register)?));
                }
                Op::Return(None) if instance.member.is_some() => {
                    instance.returned.push(parent);
                    return Ok(());
                }
                _ => return Err(Bad),
            }
        }
    }
    pub(super) fn create_cache(
        &mut self,
        body: &Inherited,
        app: usize,
        chain: &mut Chain,
        outer: &mut linked::Active<'_>,
        dst: u8,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let cache = plan.cache.as_ref().ok_or(Bad)?;
        let [child, parent] = cache.keys();
        let entry = &plan.entries[0];
        if chain.started.get(1).and_then(|s| s.returned) != Some(plan.entries[1].definition.2)
            || chain.constructor().is_none()
            || chain.instance.is_some()
        {
            return Err(Bad);
        }
        let receiver = Value::FormatCache;
        outer.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = chain.step(self, outer)?
        else {
            return Err(Bad);
        };
        if id != usize::from(cache.child.id) || outer.frame.get(args[0])? != receiver {
            return Err(Bad);
        }
        let mut instance = Instance {
            receiver,
            object: None,
            member: None,
            record: None,
            calls: 0,
            steps: 0,
            returned: Vec::new(),
        };
        let mut active = self.enter_linked(body, app, child, &[receiver])?;
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = instance.step(self, &mut active)?
        else {
            return Err(Bad);
        };
        if id != usize::from(cache.parent.id) || active.frame.get(args[0])? != receiver {
            return Err(Bad);
        }
        self.cache_parent(body, app, chain, &mut instance)?;
        if instance.returned.as_slice() != [parent]
            || !matches!(instance.step(self, &mut active)?, Op::Return(None))
        {
            return Err(Bad);
        }
        instance.returned.push(child);
        instance.validate(body, chain)?;
        let Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }) = chain.step(self, outer)?
        else {
            return Err(Bad);
        };
        let slot = chain
            .started
            .get_mut(0)
            .and_then(|m| m.fields.get_mut(&field))
            .ok_or(Bad)?;
        if field != entry.field
            || *slot != Cell::Initial(StaticValue::Null)
            || outer.frame.get(src)? != receiver
        {
            return Err(Bad);
        }
        *slot = Cell::Reference(receiver);
        if !matches!(chain.step(self, outer)?, Op::Return(None)) {
            return Err(Bad);
        }
        chain.started[0].returned = Some(entry.definition.2);
        chain.instance = Some(instance);
        Ok(())
    }
}
