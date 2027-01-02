//! Construct either a UTF-16 character rule or a string rule. The
//! original call site supplies the argument and the register to fill.
use super::*;

pub(super) struct Literal {
    pub(super) key: usize,
    pub(super) receiver: Value,
    base: usize,
    member: u16,
    stored: Value,
}
impl Literal {
    pub(super) fn read(&self, field: u16) -> Result<Value> {
        if field != self.member {
            return Err(Bad);
        }
        Ok(self.stored)
    }
    pub(super) fn validate(&self, body: &Inherited, slot: usize, text: &[u16]) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let literal = &link.text_rules.as_ref().ok_or(Bad)?[usize::from(text.len() != 1)];
        let expected = match text {
            [unit] => Value::Int(i32::from(*unit)),
            _ => Value::DateLiteral(slot),
        };
        if self.key != literal.key(link.file)
            || self.base != literal.object
            || self.member != literal.field
            || self.stored != expected
            || self.receiver != Value::DateRule(slot)
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, out: &mut dyn core::fmt::Write) -> Result<()> {
        write!(
            out,
            "APK prologue pattern_literal returned={}/{} base={} field={}",
            self.key >> 16,
            self.key & 65535,
            self.base,
            self.member
        )
        .map_err(|_| Bad)?;
        match self.stored {
            Value::Int(unit) => writeln!(out, " char={unit}"),
            Value::DateLiteral(index) => writeln!(out, " string={index}"),
            _ => return Err(Bad),
        }
        .map_err(|_| Bad)
    }
}

impl Formatting {
    pub(super) fn construct_literal(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        caller: &mut linked::Active<'_>,
        slot: usize,
        text: &[u16],
    ) -> Result<Literal> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let literal = &link.text_rules.as_ref().ok_or(Bad)?[usize::from(text.len() != 1)];
        if literal.character {
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } = self.step(event, caller)?
            else {
                return Err(Bad);
            };
            if id != link.char_at || caller.frame.get(args[0])? != Value::DateLiteral(slot) {
                return Err(Bad);
            }
            let unit = character(text, caller.frame.get(args[1])?)?;
            self.deliver(event, caller, unit)?;
        }
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        if id != usize::from(literal.constructor.id) {
            return Err(Bad);
        }
        let values = object::arguments::<2>(&caller.frame, args)?;
        let [receiver, argument] = values;
        if receiver != Value::DateRule(slot) {
            return Err(Bad);
        }
        let key = literal.key(link.file);
        let mut active = event.enter_linked(body, app, key, &values)?;
        let Op::Invoke {
            target: Call::Local(base),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        self.entered.push(key);
        if base != literal.object || active.frame.get(args[0])? != receiver {
            return Err(Bad);
        }
        let Op::Field {
            store: true,
            actor,
            register,
            field: member,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let stored = active.frame.get(register)?;
        if active.frame.get(actor)? != receiver
            || stored != argument
            || member != literal.field
            || !matches!(self.step(event, &mut active)?, Op::Return(None))
        {
            return Err(Bad);
        }
        let result = Literal {
            key,
            receiver,
            base,
            member,
            stored,
        };
        result.validate(body, slot, text)?;
        Ok(result)
    }
}
