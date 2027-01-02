//! Initialize the printer's display cache in its own class before
//! allocating the printer. Its map reuses the linked constructor and the
//! initialized map class while retaining an independent instance payload.
use super::*;

use alloc::rc::Rc;

struct Shared {
    state: Started,
    record: Requested,
}

pub(super) struct Printer {
    class: Rc<Shared>,
    initialized: bool,
    base: (usize, Value),
    fields: [(u16, Value); 3],
    pending: (usize, Value),
}

impl Printer {
    pub(super) fn member(&self, field: u16) -> Result<Value> {
        self.fields
            .iter()
            .find_map(|&(id, v)| (id == field).then_some(v))
            .ok_or(Bad)
    }
    pub(super) fn parse_request(&self) -> (usize, Value) {
        self.pending
    }

    pub(super) fn same_class(&self, first: &Self) -> bool {
        !self.initialized && first.initialized && Rc::ptr_eq(&self.class, &first.class)
    }
    pub(super) fn repeated(&self) -> usize {
        if !self.initialized {
            return 0;
        }
        self.class
            .record
            .build
            .as_ref()
            .map_or(0, constructor::Construction::completed)
    }
    pub(super) fn completed(&self) -> usize {
        self.repeated() + usize::from(self.initialized && self.class.state.returned.is_some())
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        chain: &Chain,
        params: [Value; 2],
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let entry = &printing.state;
        let map = chain.map.as_ref().ok_or(Bad)?;
        let other = chain.requested.as_ref().ok_or(Bad)?;
        let cache = chain.instance.as_ref().ok_or(Bad)?;
        let second = cache.map(cache.receiver, plan.cache.as_ref().ok_or(Bad)?.field)?;
        let [pattern, locale] = params;
        if map.returned != Some(plan.map.definition.2)
            || self.class.state.method != entry.definition
            || self.class.state.request != entry.definition.1
            || self.class.state.returned != Some(entry.definition.2)
            || self.class.state.fields.len() != entry.defaults.len()
            || self.class.record.capacity != entry.capacity().ok_or(Bad)?
            || self.class.record.receiver != Value::ConcurrentMap(2)
            || [other.receiver, second].contains(&self.class.record.receiver)
            || self.class.record.payload.count()? != other.payload.count()?
            || self.class.record.constructor != other.constructor
            || self.base != (printing.object, Value::DatePrinter)
            || self.pending != (printing.parse, Value::DatePrinter)
            || self.fields
                != [
                    (printing.fields[0], pattern),
                    (printing.fields[1], Value::DefaultTimeZone),
                    (printing.fields[2], locale),
                ]
        {
            return Err(Bad);
        }
        for (&id, &value) in &entry.defaults {
            let expected = if id == entry.field {
                Cell::Reference(self.class.record.receiver)
            } else {
                Cell::Initial(value)
            };
            if self.class.state.fields.get(&id) != Some(&expected) {
                return Err(Bad);
            }
        }
        self.class
            .record
            .build
            .as_ref()
            .ok_or(Bad)?
            .validate(body, map, &self.class.record)
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let printing = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.printing())
            .ok_or(Bad)?;
        let entry = &printing.state;
        let file = entry.definition.0;
        let control = self.class.record.build.as_ref().ok_or(Bad)?.control()?;
        writeln!(
            out,
            "APK prologue printer_cache returned={}/{} field={} map={}/{} capacity={} control={}",
            file,
            self.class.state.returned.ok_or(Bad)?,
            entry.field,
            self.class.record.constructor.0,
            self.class.record.constructor.2,
            self.class.record.capacity,
            control
        )
        .map_err(|_| Bad)?;
        writeln!(out,"APK prologue printer allocated={}/{} constructor={} base={} fields={},{},{} init={} {}={}/{}",
            file,self.class.state.request,printing.constructor.id,self.base.0,self.fields[0].0,self.fields[1].0,self.fields[2].0,printing.init.id,if printing.pattern.is_some(){"invoking"}else{"waiting"},file,self.pending.0).map_err(|_|Bad)
    }
}

impl Formatting {
    fn printer_state(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        kind: u16,
    ) -> Result<(Started, Requested)> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let entry = &printing.state;
        let map = chain.map.as_ref().ok_or(Bad)?;
        let prior = chain.requested.as_ref().ok_or(Bad)?;
        if kind != entry.definition.1
            || map.returned != Some(plan.map.definition.2)
            || chain.started.iter().any(|s| s.method == entry.definition)
        {
            return Err(Bad);
        }
        let mut state = Started {
            method: entry.definition,
            request: kind,
            fields: entry
                .defaults
                .iter()
                .map(|(&id, &value)| (id, Cell::Initial(value)))
                .collect(),
            returned: None,
        };
        let mut active = event.enter_linked(body, app, entry.key(), &[])?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        self.entered.push(entry.key());
        if kind != entry.allocation || kind != plan.entries[1].allocation {
            return Err(Bad);
        }
        let receiver = Value::ConcurrentMap(2);
        let payload = map_init::Payload::new(prior.payload.count()?)?;
        active.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let Value::Int(capacity) = active.frame.get(args[1])? else {
            return Err(Bad);
        };
        if id != usize::from(entry.constructor)
            || active.frame.get(args[0])? != receiver
            || Some(capacity) != entry.capacity()
        {
            return Err(Bad);
        }
        let mut record = Requested {
            payload,
            receiver,
            capacity,
            constructor: prior.constructor,
            build: None,
        };
        let build = event.construct_map(body, app, map, &record)?;
        self.calls += build.calls;
        self.steps += build.steps;
        record.build = Some(build);
        let Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }) = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let value = active.frame.get(src)?;
        if field != entry.field
            || value != receiver
            || state.fields.insert(field, Cell::Reference(value))
                != Some(Cell::Initial(StaticValue::Null))
        {
            return Err(Bad);
        }
        if !matches!(self.step(event, &mut active)?, Op::Return(None)) {
            return Err(Bad);
        }
        state.returned = Some(entry.definition.2);
        Ok((state, record))
    }

    pub(super) fn new_printer<'a>(
        &mut self,
        event: &mut Event<'_>,
        body: &'a Inherited,
        app: usize,
        chain: &Chain,
        caller: &mut linked::Active<'_>,
        request: (u8, u16),
    ) -> Result<(Printer, linked::Active<'a>, linked::Active<'a>)> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let [_, ctor, init] = printing.keys();
        let (dst, kind) = request;
        let class = if let Some(previous) = &chain.call {
            let old = previous.printer.as_ref().ok_or(Bad)?;
            if kind != old.class.state.request
                || !old.initialized
                || old.class.state.returned.is_none()
            {
                return Err(Bad);
            }
            Rc::clone(&old.class)
        } else {
            let (state, record) = self.printer_state(event, body, app, chain, kind)?;
            Rc::new(Shared { state, record })
        };
        let receiver = Value::DatePrinter;
        caller.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 4,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        let args = object::arguments::<4>(&caller.frame, regs)?;
        if id != usize::from(printing.constructor.id)
            || args
                != [
                    receiver,
                    self.params[0],
                    Value::DefaultTimeZone,
                    self.params[1],
                ]
        {
            return Err(Bad);
        }
        let mut active = event.enter_linked(body, app, ctor, &args)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        self.entered.push(ctor);
        let base = (id, active.frame.get(regs[0])?);
        if base != (printing.object, receiver) {
            return Err(Bad);
        }
        let mut fields = [(0, Value::Int(0)); 3];
        for (index, slot) in fields.iter_mut().enumerate() {
            let Op::Field {
                actor,
                register,
                field,
                store: true,
            } = self.step(event, &mut active)?
            else {
                return Err(Bad);
            };
            let value = active.frame.get(register)?;
            if field != printing.fields[index]
                || active.frame.get(actor)? != receiver
                || value != args[index + 1]
            {
                return Err(Bad);
            }
            *slot = (field, value);
        }
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if id != usize::from(printing.init.id) || active.frame.get(regs[0])? != receiver {
            return Err(Bad);
        }
        let mut setup = event.enter_linked(body, app, init, &[receiver])?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut setup)?
        else {
            return Err(Bad);
        };
        self.entered.push(init);
        let pending = (id, setup.frame.get(regs[0])?);
        let printer = Printer {
            class,
            initialized: chain.call.is_none(),
            base,
            fields,
            pending,
        };
        printer.validate(body, chain, self.params)?;
        Ok((printer, active, setup))
    }
}
