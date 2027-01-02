//! Follow the signed get() return through the null cast and preserve the
//! caller's original references for the next virtual factory invocation.
use super::*;

pub(super) struct Lookup {
    pub(super) spread: i32,
    table: u16,
    loaded: u64,
    result: Value,
    entered: Vec<usize>,
    create: Option<(usize, [Value; 4])>,
}

impl Lookup {
    pub(super) fn hit(&self) -> Option<Value> {
        self.create.is_none().then_some(self.result)
    }
    pub(super) fn creation(&self) -> Result<[Value; 4]> {
        Ok(self.create.ok_or(Bad)?.1)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.entered.iter().copied()
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        owner: Value,
        params: [Value; 2],
        slot: u8,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        if self.table != map.table || self.loaded != u64::from(slot != 0) || self.spread < 0 {
            return Err(Bad);
        }
        if self.loaded != 0 {
            let read = plan.write().ok_or(Bad)?.keys()[2];
            if self.entered.as_slice() != [read]
                && Some(self.entered.as_slice())
                    != plan
                        .equality()
                        .map(|equal| [read, equal])
                        .as_ref()
                        .map(|v| v.as_slice())
            {
                return Err(Bad);
            }
        } else if !self.entered.is_empty() {
            return Err(Bad);
        }
        match self.create {
            Some((id, args))
                if self.result == Value::Int(0)
                    && id == link.create
                    && args == [owner, params[0], Value::DefaultTimeZone, params[1]] => {}
            None if matches!(self.result,Value::DateFormat(n) if n<slot)
                && self.entered.len() == 2 => {}
            _ => return Err(Bad),
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        writeln!(out,"APK prologue map_miss spread={}/{} result={} field={} loaded={} returned={}/{} value=null {}={}/{}",
            map.file,map.spread,self.spread,self.table,self.loaded,map.file,map.method.id,if plan.creation().is_some(){"invoking"}else{"waiting"},link.file,self.create.ok_or(Bad)?.0).map_err(|_|Bad)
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
    ) -> Result<Lookup> {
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
        let start = self.entered.len();
        let reference = match loaded {
            0 if self.slot == 0 => Value::Int(0),
            1 if self.slot != 0 => Value::MapBuckets,
            _ => return Err(Bad),
        };
        get.frame.put(dst, reference);
        let expected = if loaded == 0 {
            reference
        } else {
            self.read_map(event, body, app, chain, get, spread)?
        };
        let result = self.returned_value(event, get, expected)?;
        self.deliver(event, caller, result)?;
        self.checked_cast(event, caller, result, link.format)?;
        let create = if result == Value::Int(0) {
            let Op::Invoke {
                target: Call::Local(create),
                args,
                argc: 4,
            } = self.step(event, caller)?
            else {
                return Err(Bad);
            };
            Some((create, object::arguments::<4>(&caller.frame, args)?))
        } else {
            None
        };
        let returned = Lookup {
            spread,
            table,
            loaded,
            result,
            create,
            entered: self.entered.get(start..).ok_or(Bad)?.to_vec(),
        };
        returned.validate(body, instance.receiver, self.params, self.slot)?;
        Ok(returned)
    }
}
