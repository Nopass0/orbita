//! Each allocation retains its concrete type while the signed constructors
//! delegate through NumberStrategy and both Strategy overloads. Publish a
//! reference in the parser's own field only on the constructor's return.
use super::*;

struct Instance {
    receiver: Value,
    kind: u16,
    member: (u16, i32),
    static_field: u16,
    delegated: Option<usize>,
    chain: [usize; 3],
}
impl Instance {
    fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.delegated.into_iter().chain(self.chain)
    }
}
pub(super) struct Table {
    entries: Vec<Instance>,
    returned: usize,
}
impl Table {
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().flat_map(|v| v.keys())
    }
    pub(super) fn member(&self, field: u16) -> Option<Value> {
        self.entries
            .iter()
            .find(|v| v.static_field == field)
            .map(|v| v.receiver)
    }
    pub(super) fn validate(&self, body: &Inherited, fields: &BTreeMap<u16, Cell>) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let ctors = parser.constructors.as_ref().ok_or(Bad)?;
        let keys = ctors.keys(parser.file);
        if self.returned != parser.key() || self.entries.len() != parser.stores.len() {
            return Err(Bad);
        }
        for (index, entry) in self.entries.iter().enumerate() {
            let class = parser
                .classes
                .iter()
                .position(|s| s.kind == entry.kind)
                .ok_or(Bad)?;
            if parser.stores[index] != (entry.static_field, entry.kind)
                || entry.receiver != Value::ParserStrategy(index as u8)
                || entry.member.0 != ctors.field
                || !(0..17).contains(&entry.member.1)
                || entry.delegated != (class != 0).then_some(keys[class])
                || entry.chain != [keys[0], keys[5], keys[6]]
                || fields.get(&entry.static_field) != Some(&Cell::Reference(entry.receiver))
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let ctors = parser.constructors.as_ref().ok_or(Bad)?;
        let [numeric, _, _, _, _, bridge, base] = ctors.bodies();
        writeln!(out,"APK prologue parser_class returned={}/{} strategies={} constructors={} numeric={} bridge={} base={} object={} member={}",
            self.returned>>16,self.returned&65535,self.entries.len(),self.keys().count(),numeric.id,bridge.id,base.id,ctors.object,ctors.field).map_err(|_|Bad)?;
        write!(out, "APK prologue parser_strategies fields=").map_err(|_| Bad)?;
        for (i, v) in self.entries.iter().enumerate() {
            write!(
                out,
                "{}{}:{}",
                if i == 0 { "" } else { "," },
                v.static_field,
                v.member.1
            )
            .map_err(|_| Bad)?;
        }
        writeln!(out).map_err(|_| Bad)
    }
}

impl Formatting {
    pub(super) fn strategy_base(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        receiver: Value,
    ) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let ctors = parser.constructors.as_ref().ok_or(Bad)?;
        let keys = ctors.keys(parser.file);
        let forwarded = [receiver, Value::Int(0)];
        let mut bridge = event.enter_linked(body, app, keys[5], &forwarded)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut bridge)?
        else {
            return Err(Bad);
        };
        self.entered.push(keys[5]);
        if id != keys[6] & 65535 || bridge.frame.get(regs[0])? != receiver {
            return Err(Bad);
        }
        let mut base = event.enter_linked(body, app, keys[6], &[receiver])?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut base)?
        else {
            return Err(Bad);
        };
        self.entered.push(keys[6]);
        if id != ctors.object
            || base.frame.get(regs[0])? != receiver
            || !matches!(self.step(event, &mut base)?, Op::Return(None))
            || !matches!(self.step(event, &mut bridge)?, Op::Return(None))
        {
            return Err(Bad);
        }
        Ok(())
    }

    fn strategy(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        request: (u16, u16),
        args: [Value; 2],
    ) -> Result<Instance> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let ctors = parser.constructors.as_ref().ok_or(Bad)?;
        let keys = ctors.keys(parser.file);
        let (static_field, kind) = request;
        let class = parser
            .classes
            .iter()
            .position(|s| s.kind == kind)
            .ok_or(Bad)?;
        let [receiver, Value::Int(calendar)] = args else {
            return Err(Bad);
        };
        let mut derived = if class == 0 {
            None
        } else {
            let mut sub = event.enter_linked(body, app, keys[class], &args)?;
            let Op::Invoke {
                target: Call::Local(id),
                args: regs,
                argc: 2,
            } = self.step(event, &mut sub)?
            else {
                return Err(Bad);
            };
            self.entered.push(keys[class]);
            if id != usize::from(parser.classes[0].ctor)
                || object::arguments::<2>(&sub.frame, regs)? != args
            {
                return Err(Bad);
            }
            Some(sub)
        };
        let mut numeric = event.enter_linked(body, app, keys[0], &args)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 2,
        } = self.step(event, &mut numeric)?
        else {
            return Err(Bad);
        };
        self.entered.push(keys[0]);
        let forwarded = object::arguments::<2>(&numeric.frame, regs)?;
        if id != keys[5] & 65535 || forwarded != [receiver, Value::Int(0)] {
            return Err(Bad);
        }
        self.strategy_base(event, body, app, receiver)?;
        let Op::Field {
            actor,
            register,
            field,
            store: true,
        } = self.step(event, &mut numeric)?
        else {
            return Err(Bad);
        };
        let Value::Int(value) = numeric.frame.get(register)? else {
            return Err(Bad);
        };
        if field != ctors.field
            || numeric.frame.get(actor)? != receiver
            || value != calendar
            || !matches!(self.step(event, &mut numeric)?, Op::Return(None))
        {
            return Err(Bad);
        }
        if let Some(sub) = derived.as_mut()
            && !matches!(self.step(event, sub)?, Op::Return(None))
        {
            return Err(Bad);
        }
        Ok(Instance {
            receiver,
            kind,
            member: (field, value),
            static_field,
            delegated: derived.map(|_| keys[class]),
            chain: [keys[0], keys[5], keys[6]],
        })
    }

    pub(super) fn build_strategies(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        active: &mut linked::Active<'_>,
        fields: &mut BTreeMap<u16, Cell>,
        mut request: (u8, u16),
    ) -> Result<Table> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let mut entries = Vec::with_capacity(parser.stores.len());
        loop {
            let index = entries.len();
            let (dst, kind) = request;
            let &(field, expected) = parser.stores.get(index).ok_or(Bad)?;
            if kind != expected {
                return Err(Bad);
            }
            let class = parser.classes.iter().find(|s| s.kind == kind).ok_or(Bad)?;
            let receiver = Value::ParserStrategy(u8::try_from(index).map_err(|_| Bad)?);
            active.frame.put(dst, receiver);
            let Op::Invoke {
                target: Call::Local(id),
                args: regs,
                argc: 2,
            } = self.step(event, active)?
            else {
                return Err(Bad);
            };
            let args = object::arguments::<2>(&active.frame, regs)?;
            if id != usize::from(class.ctor) || args[0] != receiver {
                return Err(Bad);
            }
            let instance = self.strategy(event, body, app, (field, kind), args)?;
            self.store_parser_value(event, active, fields, (field, instance.receiver))?;
            entries.push(instance);
            match self.step(event, active)? {
                Op::Startup(StartupOp::Allocate { dst, kind }) => request = (dst, kind),
                Op::Return(None) => break,
                _ => return Err(Bad),
            }
        }
        let state = Table {
            entries,
            returned: parser.key(),
        };
        state.validate(body, fields)?;
        Ok(state)
    }
}
