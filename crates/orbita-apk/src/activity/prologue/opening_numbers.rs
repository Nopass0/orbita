//! Carry the selected NumberRule through the signed constructor and
//! selector. The calendar field is written to the declared final member.
use super::*;

pub(super) struct Number {
    selector: usize,
    ctor: usize,
    pub(super) kind: u16,
    base: usize,
    field: (u16, i32),
    size: Option<(u16, i32)>,
    pub(super) receiver: Value,
}
impl Number {
    pub(super) fn keys(&self) -> [usize; 2] {
        [self.selector, self.ctor]
    }
    pub(super) fn validate(&self, body: &Inherited, field: i32, width: i32) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let numbers = link.numbers.as_ref().ok_or(Bad)?;
        let class = &numbers.classes[match width {
            1 => 2,
            2 => 1,
            3.. => 0,
            _ => return Err(Bad),
        }];
        if self.selector != numbers.key(link.file)
            || self.ctor != class.key(link.file)
            || self.base != class.object
            || self.kind != class.kind
            || self.field != (class.field, field)
            || self.size != class.size.map(|id| (id, width))
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, out: &mut dyn core::fmt::Write) -> Result<()> {
        writeln!(out,"APK prologue pattern_number returned={}/{} class={} constructor={} base={} field={} value={} size={:?}",
            self.selector>>16,self.selector&65535,self.kind,self.ctor&65535,self.base,self.field.0,self.field.1,self.size).map_err(|_|Bad)
    }
}

fn assignment(active: &linked::Active<'_>, op: Op, receiver: Value) -> Result<(u16, i32)> {
    let Op::Field {
        store: true,
        actor,
        register,
        field,
    } = op
    else {
        return Err(Bad);
    };
    if active.frame.get(actor)? != receiver {
        return Err(Bad);
    }
    Ok((field, active.frame.get(register)?.int()?))
}

impl Formatting {
    pub(super) fn construct_number(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        args: [Value; 3],
        receiver: Value,
    ) -> Result<Number> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let numbers = link.numbers.as_ref().ok_or(Bad)?;
        let selector = numbers.key(link.file);
        let mut active = event.enter_linked(body, app, selector, &args)?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        self.entered.push(selector);
        let class = numbers
            .classes
            .iter()
            .find(|item| item.kind == kind)
            .ok_or(Bad)?;
        active.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args: regs,
            argc,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let count = 2 + usize::from(class.size.is_some());
        let values = [receiver, args[1], args[2]];
        if id != usize::from(class.constructor.id) || usize::from(argc) != count {
            return Err(Bad);
        }
        for (v, reg) in values[..count].iter().zip(regs) {
            let value = active.frame.get(reg)?;
            if *v != value {
                return Err(Bad);
            }
        }
        let ctor = class.key(link.file);
        let mut init = event.enter_linked(body, app, ctor, &values[..count])?;
        let Op::Invoke {
            target: Call::Local(base),
            args: base_args,
            argc: 1,
        } = self.step(event, &mut init)?
        else {
            return Err(Bad);
        };
        self.entered.push(ctor);
        if base != class.object || init.frame.get(base_args[0])? != receiver {
            return Err(Bad);
        }
        let op = self.step(event, &mut init)?;
        let field = assignment(&init, op, receiver)?;
        let size = if class.size.is_some() {
            let op = self.step(event, &mut init)?;
            Some(assignment(&init, op, receiver)?)
        } else {
            None
        };
        if !matches!(self.step(event, &mut init)?, Op::Return(None)) {
            return Err(Bad);
        }
        let Op::Return(Some(reg)) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if active.frame.get(reg)? != receiver {
            return Err(Bad);
        }
        let result = Number {
            selector,
            ctor,
            kind,
            base,
            field,
            size,
            receiver,
        };
        result.validate(body, args[1].int()?, args[2].int()?)?;
        Ok(result)
    }
}
