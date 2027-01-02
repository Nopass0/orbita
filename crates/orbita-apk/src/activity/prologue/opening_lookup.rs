//! Follow the signed get() return through the null cast and preserve the
//! caller's original references for the next virtual factory invocation.
use super::*;

pub(super) struct Miss {
    pub(super) spread: i32,
    table: u16,
    loaded: u64,
    result: Value,
    create: usize,
    pub(super) args: [Value; 4],
}

impl Miss {
    pub(super) fn validate(
        &self,
        body: &Inherited,
        owner: Value,
        params: [Value; 2],
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        if self.table != map.table
            || self.loaded != 0
            || self.result != Value::Int(0)
            || self.spread < 0
            || self.create != link.create
            || self.args != [owner, params[0], Value::DefaultTimeZone, params[1]]
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        writeln!(out,"APK prologue map_miss spread={}/{} result={} field={} loaded={} returned={}/{} value=null {}={}/{}",
            map.file,map.spread,self.spread,self.table,self.loaded,map.file,map.method.id,if plan.creation().is_some(){"invoking"}else{"waiting"},link.file,self.create).map_err(|_|Bad)
    }
}

impl Formatting {
    pub(super) fn spread(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        get: &mut linked::Active<'_>,
    ) -> Result<i32> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let key = plan.spread_key().ok_or(Bad)?;
        let input = self.computed.as_ref().ok_or(Bad)?.value;
        let mut helper = event.enter_linked(body, app, key, &[Value::Int(input)])?;
        let Op::Return(Some(reg)) = self.step(event, &mut helper)? else {
            return Err(Bad);
        };
        self.entered.push(key);
        let Value::Int(spread) = helper.frame.get(reg)? else {
            return Err(Bad);
        };
        if spread != ((input ^ ((input as u32 >> 16) as i32)) & i32::MAX) {
            return Err(Bad);
        }
        get.frame.result = Some(Value::Int(spread));
        let Op::Result(dst) = self.step(event, get)? else {
            return Err(Bad);
        };
        let value = get.frame.result.take().ok_or(Bad)?;
        get.frame.put(dst, value);
        Ok(spread)
    }

    pub(super) fn finish_get(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        get: &mut linked::Active<'_>,
        caller: &mut linked::Active<'_>,
    ) -> Result<Miss> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let spread = self.spread(event, body, app, get)?;
        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field: table,
        }) = self.step(event, get)?
        else {
            return Err(Bad);
        };
        if table != map.table || get.frame.get(receiver)? != self.request.ok_or(Bad)?.1 {
            return Err(Bad);
        }
        let instance = chain.instance.as_ref().ok_or(Bad)?;
        let loaded = instance.word(get.frame.get(receiver)?, map.index)?;
        // This path only serves a fresh map. Fail closed for a nonzero
        // reference until the corresponding bucket object is bound.
        let reference = match loaded {
            0 => Value::Int(0),
            _ => return Err(Bad),
        };
        get.frame.put(dst, reference);
        let Op::Return(Some(reg)) = self.step(event, get)? else {
            return Err(Bad);
        };
        let result = get.frame.get(reg)?;
        if result != reference {
            return Err(Bad);
        }
        caller.frame.result = Some(result);
        let Op::Result(dst) = self.step(event, caller)? else {
            return Err(Bad);
        };
        let value = caller.frame.result.take().ok_or(Bad)?;
        caller.frame.put(dst, value);
        let Op::Startup(StartupOp::Cast { object, interface }) = self.step(event, caller)? else {
            return Err(Bad);
        };
        if caller.frame.get(object)? != Value::Int(0) || interface != link.format {
            return Err(Bad);
        }
        let Op::Invoke {
            target: Call::Local(create),
            args,
            argc: 4,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        let frame = &caller.frame;
        let args = [
            frame.get(args[0])?,
            frame.get(args[1])?,
            frame.get(args[2])?,
            frame.get(args[3])?,
        ];
        let returned = Miss {
            spread,
            table,
            loaded,
            result,
            create,
            args,
        };
        returned.validate(body, instance.receiver, self.params)?;
        Ok(returned)
    }
}
