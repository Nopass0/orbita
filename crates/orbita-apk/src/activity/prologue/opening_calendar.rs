//! A Calendar and a Date are separate objects. getInstance and new Date()
//! each sample the OS clock. setTime copies the latter instant. Only the
//! native arithmetic in the linked constructor may supply its field values.
use super::*;
use crate::calendar::Calendar;

pub(super) struct Instance {
    pub(super) key: usize,
    pub(super) fields: [(u16, Value); 5],
    pub(super) calendar: Calendar,
    request: usize,
}

impl Instance {
    pub(super) fn validate(&self, body: &Inherited, params: [Value; 2]) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = parser.instance.as_ref().ok_or(Bad)?;
        let [pattern, locale] = params;
        let year = self.calendar.field(1)?.checked_sub(80).ok_or(Bad)?;
        let values = [
            pattern,
            Value::DefaultTimeZone,
            locale,
            Value::Int(year / 100 * 100),
            Value::Int(year % 100),
        ];
        if self.key != link.key(parser.file)
            || self.request != link.init
            || self.fields != core::array::from_fn(|i| (link.members[i], values[i]))
        {
            return Err(Bad);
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
        let c = parser.instance.as_ref().ok_or(Bad)?;
        writeln!(out,"APK prologue parser_ctor entered={}/{} base={} fields={},{},{} calendar={} equals={} date={} set_time={} year={} century={} start_year={} requested={}/{}",
            parser.file,c.method.id,c.object,c.members[0],c.members[1],c.members[2],c.get_instance,c.equals,c.date_init,
            c.set_time,c.get,c.members[3],c.members[4],parser.file,self.request).map_err(|_|Bad)
    }
}

fn instant(event: &Event<'_>) -> Result<i64> {
    let ns = event.executor.clock_ns(crate::dex::Clock::Unix);
    let Value::Long(ms) = crate::activity::time::sample(ns, true)? else {
        return Err(Bad);
    };
    Ok(ms)
}

impl Formatting {
    pub(super) fn call_exact<const N: usize>(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        method: usize,
        values: [Value; N],
    ) -> Result<()> {
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc,
        } = self.step(event, active)?
        else {
            return Err(Bad);
        };
        if id != method
            || usize::from(argc) != N
            || object::arguments::<N>(&active.frame, args)? != values
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn store_date_field(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        member: u16,
    ) -> Result<(u16, Value)> {
        let Op::Field {
            store: true,
            actor,
            register,
            field,
        } = self.step(event, active)?
        else {
            return Err(Bad);
        };
        if active.frame.get(actor)? != Value::DateParser || field != member {
            return Err(Bad);
        }
        Ok((field, active.frame.get(register)?))
    }

    pub(super) fn construct_parser<'a>(
        &mut self,
        event: &mut Event<'_>,
        body: &'a Inherited,
        app: usize,
        caller: &mut linked::Active<'_>,
        parser: &Parsing,
    ) -> Result<(Instance, linked::Active<'a>)> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let binding = plan.parsing().ok_or(Bad)?;
        let c = binding.instance.as_ref().ok_or(Bad)?;
        let key = c.key(binding.file);
        let receiver = Value::DateParser;
        if parser.strategies.is_none() || parser.instance.is_some() {
            return Err(Bad);
        }
        caller.frame.put(parser.request.0, receiver);
        let (pattern, zone, locale) = (self.params[0], Value::DefaultTimeZone, self.params[1]);
        // The outer overload has no explicit start date. Check it before
        // entering this overload so another call cannot borrow its path.
        let args = [receiver, pattern, zone, locale, Value::Int(0)];
        self.call_exact(event, caller, usize::from(c.method.id), args)?;
        let mut active = event.enter_linked(body, app, key, &args)?;
        self.entered.push(key);
        self.call_exact(event, &mut active, c.object, [receiver])?;
        let mut fields = [(0, Value::Int(0)); 5];
        for i in 0..3 {
            fields[i] = self.store_date_field(event, &mut active, c.members[i])?;
            if fields[i].1 != args[i + 1] {
                return Err(Bad);
            }
        }
        self.call_exact(event, &mut active, c.get_instance, [zone, locale])?;
        let mut calendar = Calendar {
            instant: instant(event)?,
            zone: event.zone,
        };
        self.deliver(event, &mut active, Value::ParserCalendar)?;
        let Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x62,
        }) = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if field != binding.imperial
            || parser.fields.get(&field) != Some(&Cell::Reference(Value::ParserLocale))
            || event.early.as_mut().ok_or(Bad)?.locale_us()? != locale
        {
            return Err(Bad);
        }
        active.frame.put(dst, Value::ParserLocale);
        self.call_exact(event, &mut active, c.equals, [locale, Value::ParserLocale])?;
        let equal = parser.locale == Locale::new("en", "US", "")?;
        self.deliver(event, &mut active, Value::Int(i32::from(equal)))?;
        if equal {
            return Err(Error::Framework);
        }
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if kind != c.date_kind {
            return Err(Bad);
        }
        active.frame.put(dst, Value::ParserDate);
        self.call_exact(event, &mut active, c.date_init, [Value::ParserDate])?;
        let date = instant(event)?;
        self.call_exact(
            event,
            &mut active,
            c.set_time,
            [Value::ParserCalendar, Value::ParserDate],
        )?;
        calendar.instant = date;
        self.call_exact(
            event,
            &mut active,
            c.get,
            [Value::ParserCalendar, Value::Int(1)],
        )?;
        self.deliver(event, &mut active, Value::Int(calendar.field(1)?))?;
        for i in 3..5 {
            fields[i] = self.store_date_field(event, &mut active, c.members[i])?;
        }
        self.call_exact(
            event,
            &mut active,
            c.init,
            [receiver, Value::ParserCalendar],
        )?;
        let state = Instance {
            key,
            fields,
            calendar,
            request: c.init,
        };
        state.validate(body, self.params)?;
        Ok((state, active))
    }
}
