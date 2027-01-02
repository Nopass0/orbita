//! Continue the miss through the actual virtual bridge and constructor
//! delegation. Resume the suspended frames only after the parser, its
//! matcher and the printer have all returned on these exact receivers.
use super::*;

pub(super) struct Creating {
    kind: u16,
    args: [Value; 5],
    base: (usize, Value),
    pending: u16,
    pub(super) returned: Option<(u16, Value, Value)>,
}

impl Creating {
    pub(super) fn validate(&self, body: &Inherited, params: [Value; 2], slot: u8) -> Result<()> {
        let creation = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.creation())
            .ok_or(Bad)?;
        if self.kind != creation.format
            || self.args
                != [
                    Value::DateFormat(slot),
                    params[0],
                    Value::DefaultTimeZone,
                    params[1],
                    Value::Int(0),
                ]
            || self.base != (creation.parent, self.args[0])
            || self.pending != creation.printer.kind
            || self.returned.is_some_and(|item| {
                item != (
                    creation.parser.field,
                    Value::DateParser,
                    Value::DateFormat(slot),
                )
            })
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let c = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.creation())
            .ok_or(Bad)?;
        writeln!(out,"APK prologue format_object bridge={}/{} factory={} allocated={} constructors={},{} date=null base={} requested={}/{} clinit={}",
            c.file,c.bridge.id,c.factory.id,self.kind,c.first.id,c.second.id,self.base.0,c.file,self.pending,c.printer.initializer).map_err(|_|Bad)?;
        writeln!(out,"APK prologue format_fields dex={} printer={} field={} ctor={} parser={} field={} ctor={} clinit={}",
            c.file,c.printer.kind,c.printer.field,c.printer.constructor,c.parser.kind,c.parser.field,c.parser.constructor,c.parser.initializer).map_err(|_|Bad)
    }
}

pub(super) fn arguments<const N: usize>(frame: &Frame, regs: [u8; 5]) -> Result<[Value; N]> {
    if N > regs.len() {
        return Err(Bad);
    }
    let mut values = [Value::Int(0); N];
    for (slot, r) in values.iter_mut().zip(regs) {
        *slot = frame.get(r)?;
    }
    Ok(values)
}

impl Formatting {
    pub(super) fn create_object(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        chain: &Chain,
    ) -> Result<Creating> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let c = plan.creation().ok_or(Bad)?;
        let [bridge, factory, first, second] = c.keys();
        let args = self.lookup.as_ref().ok_or(Bad)?.creation()?;
        let mut bridge_call = event.enter_linked(body, app, bridge, &args)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 4,
        } = self.step(event, &mut bridge_call)?
        else {
            return Err(Bad);
        };
        self.entered.push(bridge);
        let forwarded = arguments::<4>(&bridge_call.frame, regs)?;
        if id != usize::from(c.factory.id) || forwarded != args {
            return Err(Bad);
        }
        let mut make = event.enter_linked(body, app, factory, &forwarded)?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut make)? else {
            return Err(Bad);
        };
        self.entered.push(factory);
        let class = chain.started.first().ok_or(Bad)?;
        if kind != c.format
            || class.method != plan.entries[0].definition
            || class.returned != Some(class.method.2)
        {
            return Err(Bad);
        }
        let receiver = Value::DateFormat(self.slot);
        make.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 4,
        } = self.step(event, &mut make)?
        else {
            return Err(Bad);
        };
        let start = arguments::<4>(&make.frame, regs)?;
        if id != usize::from(c.first.id) || start[0] != receiver || start[1..] != forwarded[1..] {
            return Err(Bad);
        }

        let mut init = event.enter_linked(body, app, first, &start)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 5,
        } = self.step(event, &mut init)?
        else {
            return Err(Bad);
        };
        self.entered.push(first);
        let args = arguments::<5>(&init.frame, regs)?;
        if id != usize::from(c.second.id) || args[..4] != start || args[4] != Value::Int(0) {
            return Err(Bad);
        }
        let mut extended = event.enter_linked(body, app, second, &args)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc: 1,
        } = self.step(event, &mut extended)?
        else {
            return Err(Bad);
        };
        self.entered.push(second);
        // java.text.Format has no per-instance initialization beyond
        // the identity already allocated for this exact receiver.
        let base = (id, extended.frame.get(regs[0])?);
        if base != (c.parent, receiver) {
            return Err(Bad);
        }
        let Op::Startup(StartupOp::Allocate { kind: pending, dst }) =
            self.step(event, &mut extended)?
        else {
            return Err(Bad);
        };
        let mut object = Creating {
            kind,
            args,
            base,
            pending,
            returned: None,
        };
        object.validate(body, self.params, self.slot)?;
        if plan.printing().is_some() {
            let (printer, mut ctor, mut setup) =
                self.new_printer(event, body, app, chain, &mut extended, (dst, pending))?;
            self.printer = Some(printer);
            if let Some(pattern) = plan.pattern() {
                let parsed = self.read_pattern(
                    event,
                    body,
                    app,
                    chain.call.as_ref().and_then(|c| c.parsed.as_ref()),
                )?;
                if parsed.returned().is_some() && pattern.estimates.is_some() {
                    self.initialized = Some(self.finish_printer(
                        event,
                        body,
                        app,
                        &parsed,
                        &mut setup,
                        &mut ctor,
                        &mut extended,
                    )?);
                }
                if let Some(initialized) = &self.initialized
                    && plan.parsing().is_some()
                {
                    self.parsing = Some(self.begin_parser(
                        event,
                        body,
                        app,
                        chain.call.as_ref().and_then(|c| c.parsing.as_ref()),
                        initialized.parser(),
                        &mut extended,
                    )?);
                }
                self.parsed = Some(parsed);
            }
        }
        if self.parsing.as_ref().is_some_and(parser::Parsing::returned) {
            let Op::Field {
                store: true,
                actor,
                register,
                field,
            } = self.step(event, &mut extended)?
            else {
                return Err(Bad);
            };
            let parser = extended.frame.get(register)?;
            if extended.frame.get(actor)? != receiver
                || parser != Value::DateParser
                || field != c.parser.field
                || !matches!(self.step(event, &mut extended)?, Op::Return(None))
                || !matches!(self.step(event, &mut init)?, Op::Return(None))
            {
                return Err(Bad);
            }
            let Op::Return(Some(reg)) = self.step(event, &mut make)? else {
                return Err(Bad);
            };
            let result = make.frame.get(reg)?;
            if result != receiver {
                return Err(Bad);
            }
            self.deliver(event, &mut bridge_call, result)?;
            let Op::Return(Some(reg)) = self.step(event, &mut bridge_call)? else {
                return Err(Bad);
            };
            object.returned = Some((field, parser, bridge_call.frame.get(reg)?));
            object.validate(body, self.params, self.slot)?;
        }
        Ok(object)
    }
}
