//! Month rules live in their own static fields. Publish only after both
//! signed methods have returned. Later reads share the original object.
use super::*;

#[derive(Clone, Copy)]
pub(in super::super) struct Month {
    entered: [usize; 2],
    pub(super) receiver: Value,
    pub(super) kind: u16,
    field: u16,
    object: usize,
    first: usize,
    inherited: bool,
}
impl Month {
    pub(in super::super) fn inherited(self) -> Self {
        Self {
            inherited: true,
            ..self
        }
    }
    pub(super) fn keys(&self, slot: usize) -> Option<[usize; 2]> {
        (!self.inherited && self.first == slot).then_some(self.entered)
    }
    pub(super) fn validate(&self, body: &Inherited, field: u16, slot: usize) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let index = link.months.iter().position(|m| *m == field).ok_or(Bad)?;
        let class = &link.month_rules.as_ref().ok_or(Bad)?[index];
        if self.entered != class.keys(link.file)
            || self.receiver != Value::DateMonth(index as u8)
            || (!self.inherited && self.first > slot)
            || self.field != field
            || self.kind != class.kind
            || self.object != class.object
            || class.member != field
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, out: &mut dyn core::fmt::Write) -> Result<()> {
        writeln!(out,"APK prologue pattern_month returned={}/{} class={} constructor={} base={} field={} first_slot={}",
            self.entered[0]>>16,self.entered[0]&65535,self.kind,self.entered[1]&65535,self.object,self.field,self.first).map_err(|_|Bad)
    }
}

impl Formatting {
    pub(super) fn read_month(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &Parsed,
        field: u16,
    ) -> Result<Month> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let index = link.months.iter().position(|m| *m == field).ok_or(Bad)?;
        let class = &link.month_rules.as_ref().ok_or(Bad)?[index];
        let first = parsed.selected.len();
        if let Some(existing) = parsed
            .prior_months
            .get(&field)
            .or_else(|| parsed.selected.iter().find_map(|s| s.month(field)))
        {
            existing.validate(body, field, first)?;
            return Ok(*existing);
        }
        let entered = class.keys(link.file);
        let mut initialize = event.enter_linked(body, app, entered[0], &[])?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut initialize)?
        else {
            return Err(Bad);
        };
        self.entered.push(entered[0]);
        if kind != class.kind {
            return Err(Bad);
        }
        let receiver = Value::DateMonth(index as u8);
        initialize.frame.put(dst, receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = self.step(event, &mut initialize)?
        else {
            return Err(Bad);
        };
        if id != usize::from(class.constructor.id) || initialize.frame.get(args[0])? != receiver {
            return Err(Bad);
        }
        let mut ctor = event.enter_linked(body, app, entered[1], &[receiver])?;
        let Op::Invoke {
            target: Call::Local(object),
            args,
            argc: 1,
        } = self.step(event, &mut ctor)?
        else {
            return Err(Bad);
        };
        self.entered.push(entered[1]);
        if object != class.object
            || ctor.frame.get(args[0])? != receiver
            || !matches!(self.step(event, &mut ctor)?, Op::Return(None))
        {
            return Err(Bad);
        }
        let Op::Startup(StartupOp::Store {
            src,
            field: member,
            opcode: 0x69,
        }) = self.step(event, &mut initialize)?
        else {
            return Err(Bad);
        };
        let stored = initialize.frame.get(src)?;
        if member != field
            || field != class.member
            || stored != receiver
            || !matches!(self.step(event, &mut initialize)?, Op::Return(None))
        {
            return Err(Bad);
        }
        let value = Month {
            entered,
            receiver: stored,
            kind,
            field,
            object,
            first,
            inherited: false,
        };
        value.validate(body, field, first)?;
        Ok(value)
    }
}
