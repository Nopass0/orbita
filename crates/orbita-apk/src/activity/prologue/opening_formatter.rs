//! Forward the original pattern and Locale.US from FileLog.init. The
//! static and virtual bodies share the initialized cache object. The
//! nullable time-zone argument comes from the signed caller's const/4.
use super::*;
#[path = "opening_estimates.rs"]
mod estimates;
#[path = "opening_key_hash.rs"]
mod key_hash;
#[path = "opening_lookup.rs"]
mod lookup;
#[path = "opening_format_object.rs"]
mod object;
#[path = "opening_date_parser.rs"]
mod parser;
#[path = "opening_pattern.rs"]
mod pattern;
#[path = "opening_printer.rs"]
mod printer;
#[path = "opening_map_write.rs"]
mod writes;

pub(super) struct Formatting {
    pub(super) calls: usize,
    steps: usize,
    entered: Vec<usize>,
    params: [Value; 2],
    arguments: Option<[Value; 4]>,
    zone: Option<(usize, crate::TimeZone)>,
    allocated: Option<(u16, Value)>,
    array: [Option<Value>; 3],
    object: Option<(usize, Value)>,
    member: Option<(u16, Value)>,
    returned: Option<usize>,
    request: Option<(usize, Value, Value)>,
    hash: Option<(usize, Value)>,
    computed: Option<key_hash::Hashed>,
    miss: Option<lookup::Miss>,
    creation: Option<object::Creating>,
    insert: Option<(usize, [Value; 3])>,
    delegate: Option<(usize, usize, [Value; 4])>,
    written: Option<writes::Written>,
    printer: Option<printer::Printer>,
    parsed: Option<pattern::Parsed>,
    initialized: Option<estimates::Initialized>,
    parsing: Option<parser::Parsing>,
}
impl Formatting {
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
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
    pub(super) fn entered(&self) -> usize {
        self.entered.len() + self.printer.as_ref().map_or(0, printer::Printer::repeated)
    }
    pub(super) fn completed(&self) -> usize {
        usize::from(self.returned.is_some())
            + usize::from(self.computed.is_some())
            + 2 * usize::from(self.miss.is_some())
            + self.printer.as_ref().map_or(0, printer::Printer::completed)
            + self.parsed.as_ref().map_or(0, pattern::Parsed::completed)
            + self
                .initialized
                .as_ref()
                .map_or(0, estimates::Initialized::completed)
            + self.parsing.as_ref().map_or(0, parser::Parsing::completed)
            + 4 * usize::from(self.insert.is_some())
            + self.written.as_ref().map_or(0, writes::Written::completed)
    }
    pub(super) fn inserted(&self) -> bool {
        self.written.is_some()
    }
    pub(super) fn result(&self) -> Option<Value> {
        self.written.as_ref().map(|w| w.result)
    }
    pub(super) fn validate_insert(
        &self,
        body: &Inherited,
        record: &Requested,
        capacity: i32,
    ) -> Result<()> {
        let spread = self.miss.as_ref().ok_or(Bad)?.spread;
        self.written
            .as_ref()
            .ok_or(Bad)?
            .validate(body, record, capacity, spread)
    }

    pub(super) fn validate(&self, body: &Inherited, chain: &Chain) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let instance = chain.instance.as_ref().ok_or(Bad)?;
        let [pattern, locale] = self.params;
        if self.calls == 0
            || self.steps < self.calls
            || !self.entered.iter().copied().eq(link
                .keys()
                .into_iter()
                .chain(plan.search().map(|s| s.key()))
                .chain(plan.key_hash().map(|h| h.key()))
                .chain(plan.spread_key())
                .chain(plan.creation().into_iter().flat_map(|c| c.keys()))
                .chain(plan.printing().into_iter().flat_map(|p| p.keys()))
                .chain(plan.pattern().map(|p| p.key()))
                .chain(self.parsed.iter().flat_map(|p| p.keys()))
                .chain(self.initialized.iter().flat_map(|p| p.keys()))
                .chain(self.parsing.iter().flat_map(|p| p.keys()))
                .chain(self.delegate.map(|v| v.0))
                .chain(self.written.iter().flat_map(|w| w.keys())))
            || self.written.is_some() != (self.delegate.is_some() && plan.write().is_some())
            || self.parsing.is_some() != (self.initialized.is_some() && plan.parsing().is_some())
            || self.initialized.is_some()
                != (self.parsed.as_ref().and_then(|p| p.returned()).is_some()
                    && plan.pattern().is_some_and(|p| p.estimates.is_some()))
            || self.parsed.is_some() != plan.pattern().is_some()
            || self.printer.is_some() != plan.printing().is_some()
            || self.creation.is_some() != plan.creation().is_some()
            || self.miss.is_some() != plan.spread_key().is_some()
            || self.computed.is_some() != plan.key_hash().is_some()
            || self.hash != plan.search().map(|s| (s.hash, Value::FormatKey))
            || !matches!(pattern, Value::NewString(_))
            || !matches!(locale, Value::Instance(_))
            || self.arguments != Some([instance.receiver, pattern, Value::Int(0), locale])
            || self.zone.map(|(id, _)| id) != Some(link.zone)
            || self.allocated != Some((link.key, Value::FormatKey))
            || self.array != [Some(pattern), Some(Value::DefaultTimeZone), Some(locale)]
            || self.object != Some((link.object, Value::FormatKey))
            || self.member != Some((link.keys_field, Value::FormatKeyArray))
            || self.returned != Some(link.keys()[2])
            || self.request
                != Some((
                    link.get,
                    instance.map(instance.receiver, plan.cache.as_ref().ok_or(Bad)?.field)?,
                    Value::FormatKey,
                ))
        {
            return Err(Bad);
        }
        if let Some(state) = &self.computed {
            state.validate(body)?
        }
        if let Some(miss) = &self.miss {
            miss.validate(body, instance.receiver, self.params)?
        }
        if let Some(state) = &self.creation {
            state.validate(body, self.params)?
        }
        if let Some(state) = &self.printer {
            state.validate(body, chain, self.params)?
        }
        if let Some(state) = &self.parsed {
            state.validate(body, self.params)?
        }
        if let Some(state) = &self.initialized {
            state.validate(body, self.parsed.as_ref().ok_or(Bad)?)?
        }
        if let Some(state) = &self.parsing {
            state.validate(
                body,
                self.initialized.as_ref().ok_or(Bad)?.parser(),
                self.params,
            )?
        }
        let returned = self.creation.as_ref().and_then(|s| s.returned);
        if returned.is_some() != self.parsing.as_ref().is_some_and(parser::Parsing::returned)
            || self.insert.is_some() != returned.is_some()
        {
            return Err(Bad);
        }
        if let Some((_, _, created)) = returned {
            let cache = plan.cache.as_ref().ok_or(Bad)?;
            let map = instance.map(instance.receiver, cache.field)?;
            if self.insert != Some((link.insert, [map, Value::FormatKey, created])) {
                return Err(Bad);
            }
        }
        let expected = self.insert.and_then(|(_, [receiver, key, value])| {
            plan.insertion()
                .map(|(owner, target)| (owner, target, [receiver, key, value, Value::Int(1)]))
        });
        if self.delegate != expected {
            return Err(Bad);
        }
        if self.inserted() {
            let record = instance.request(self.request.ok_or(Bad)?.1)?;
            self.validate_insert(body, record, record.build.as_ref().ok_or(Bad)?.control()?)?;
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let [factory, lookup, constructor, ..] = self.entered.as_slice() else {
            return Err(Bad);
        };
        let (returned, zone) = self.zone.ok_or(Bad)?;
        writeln!(out,"APK prologue format_call entered={}/{} cache={} virtual={}/{} pattern={} locale={} calls={} steps={} returned={}/{} Ljava/util/TimeZone;->getDefault()Ljava/util/TimeZone;",
           factory>>16,factory&65535,plan.entries[0].field,lookup>>16,lookup&65535,
           body.delivery.configure.pattern,body.delivery.configure.locale,self.calls,self.steps,link.file,returned).map_err(|_|Bad)?;
        writeln!(
            out,
            "APK prologue time_zone id={} fallback={} allocated={}/{}",
            zone.id(),
            zone.fallback_minutes(),
            link.file,
            self.allocated.ok_or(Bad)?.0
        )
        .map_err(|_| Bad)?;
        writeln!(out,"APK prologue format_key returned={}/{} base={} values={} field={} cache_member={} {}={}/{} Ljava/util/concurrent/ConcurrentMap;->get(Ljava/lang/Object;)Ljava/lang/Object;",
              constructor>>16,constructor&65535,self.object.ok_or(Bad)?.0,self.array.iter().flatten().count(),self.member.ok_or(Bad)?.0,
              plan.cache.as_ref().ok_or(Bad)?.field,if self.hash.is_some(){"invoking"}else{"waiting"},link.file,self.request.ok_or(Bad)?.0).map_err(|_|Bad)?;
        if let Some(search) = plan.search() {
            writeln!(out,"APK prologue map_get entered={}/{} table={} index={} node={} spread={} {}={}/{} Ljava/lang/Object;->hashCode()I",search.file,search.method.id,search.table,search.index,search.node,search.spread,if self.computed.is_some(){"invoking"}else{"waiting"},search.file,self.hash.ok_or(Bad)?.0).map_err(|_|Bad)?;
        }
        if let Some(state) = &self.computed {
            state.report(body, out)?
        }
        if let Some(miss) = &self.miss {
            miss.report(body, out)?
        }
        if let Some(state) = &self.creation {
            state.report(body, out)?
        }
        if let Some(state) = &self.printer {
            state.report(body, out)?
        }
        if let Some(state) = &self.parsed {
            state.report(body, out)?
        }
        if let Some(state) = &self.initialized {
            state.report(body, out)?
        }
        if let Some(state) = &self.parsing {
            state.report(body, out)?
        }
        if let Some((id, _)) = self.insert {
            let c = plan.creation().ok_or(Bad)?;
            writeln!(out,"APK prologue format_return parser={}/{} stored={} constructors={},{} factory={} bridge={} requested={}/{}",
                c.file,c.parser.constructor,c.parser.field,c.second.id,c.first.id,c.factory.id,c.bridge.id,c.file,id).map_err(|_| Bad)?;
        }
        if let Some((key, target, _)) = self.delegate {
            writeln!(
                out,
                "APK prologue map_insert entered={}/{} only_if_absent=true {}={}/{}",
                key >> 16,
                key & 65535,
                if self.inserted() {
                    "invoking"
                } else {
                    "requested"
                },
                key >> 16,
                target
            )
            .map_err(|_| Bad)?;
        }
        if let Some(written) = &self.written {
            written.report(body, out)?;
        }
        writeln!(out,"APK prologue format_bindings dex={} locale={} key={} ctor={} get={} create={} bridge={} put={}",
            link.file,link.locale,link.key,link.key_ctor,link.get,link.create,link.bridge,link.insert).map_err(|_|Bad)
    }
}
impl Event<'_> {
    pub(super) fn call_formatter(
        &mut self,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        params: [Value; 2],
    ) -> Result<Formatting> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let config = &body.delivery.configure;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let runtime = self.early.as_mut().ok_or(Bad)?;
        if runtime.generated_string(params[0])? != config.label(config.pattern)?
            || runtime.locale_us()? != params[1]
        {
            return Err(Bad);
        }
        let [factory, lookup, constructor] = link.keys();
        let mut run = Formatting {
            calls: 0,
            steps: 0,
            entered: Vec::new(),
            params,
            arguments: None,
            zone: None,
            allocated: None,
            array: [None; 3],
            object: None,
            member: None,
            returned: None,
            request: None,
            hash: None,
            computed: None,
            miss: None,
            creation: None,
            insert: None,
            delegate: None,
            written: None,
            printer: None,
            parsed: None,
            initialized: None,
            parsing: None,
        };
        let mut active = self.enter_linked(body, app, factory, &params)?;
        let Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x62,
        }) = run.step(self, &mut active)?
        else {
            return Err(Bad);
        };
        run.entered.push(factory);
        let class = chain.started.first().ok_or(Bad)?;
        let Some(Cell::Reference(receiver)) = class.fields.get(&field) else {
            return Err(Bad);
        };
        if field != plan.entries[0].field
            || class.returned != Some(class.method.2)
            || *receiver != chain.instance.as_ref().ok_or(Bad)?.receiver
        {
            return Err(Bad);
        }
        active.frame.put(dst, *receiver);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 4,
        } = run.step(self, &mut active)?
        else {
            return Err(Bad);
        };
        let frame = &active.frame;
        let arguments = [
            frame.get(args[0])?,
            frame.get(args[1])?,
            frame.get(args[2])?,
            frame.get(args[3])?,
        ];
        if id != usize::from(link.lookup.id)
            || arguments != [*receiver, params[0], Value::Int(0), params[1]]
        {
            return Err(Bad);
        }
        run.arguments = Some(arguments);
        let mut search = self.enter_linked(body, app, lookup, &arguments)?;
        let Op::Invoke {
            target: Call::Local(id),
            argc: 0,
            ..
        } = run.step(self, &mut search)?
        else {
            return Err(Bad);
        };
        if id != link.zone {
            return Err(Bad);
        }
        run.entered.push(lookup);
        run.zone = Some((id, self.zone));
        search.frame.result = Some(Value::DefaultTimeZone);
        let Op::Result(dst) = run.step(self, &mut search)? else {
            return Err(Bad);
        };
        let zone = search.frame.result.take().ok_or(Bad)?;
        search.frame.put(dst, zone);
        // Locale.US was explicitly supplied. The signed branch must skip
        // Locale.getDefault and reach the verified cache-key allocation.
        let Op::Startup(StartupOp::Allocate { dst: 0, kind }) = run.step(self, &mut search)? else {
            return Err(Bad);
        };
        let frame = &search.frame;
        if kind != link.key
            || frame.get(3)? != *receiver
            || frame.get(4)? != params[0]
            || frame.get(5)? != zone
            || frame.get(6)? != params[1]
        {
            return Err(Bad);
        }
        run.allocated = Some((kind, Value::FormatKey));
        search.frame.put(0, Value::FormatKey);
        let Op::NewArray(dst, count) = run.step(self, &mut search)? else {
            return Err(Bad);
        };
        if search.frame.get(count)? != Value::Int(3) {
            return Err(Bad);
        }
        search.frame.put(dst, Value::FormatKeyArray);
        // Keep the actual references in their signed array order. No
        // aliases to the caller's registers survive the stores.
        for expected in [params[0], zone, params[1]] {
            let Op::PutObject(src, array, index) = run.step(self, &mut search)? else {
                return Err(Bad);
            };
            let frame = &search.frame;
            let value = frame.get(src)?;
            let Value::Int(index) = frame.get(index)? else {
                return Err(Bad);
            };
            let slot = usize::try_from(index).map_err(|_| Bad)?;
            if frame.get(array)? != Value::FormatKeyArray
                || value != expected
                || run.array.get_mut(slot).ok_or(Bad)?.replace(value).is_some()
            {
                return Err(Bad);
            }
        }
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = run.step(self, &mut search)?
        else {
            return Err(Bad);
        };
        let args = [search.frame.get(args[0])?, search.frame.get(args[1])?];
        if id != link.key_ctor || args != [Value::FormatKey, Value::FormatKeyArray] {
            return Err(Bad);
        }
        let mut key = self.enter_linked(body, app, constructor, &args)?;
        let Op::Invoke {
            target: Call::Local(id),
            args: registers,
            argc: 1,
        } = run.step(self, &mut key)?
        else {
            return Err(Bad);
        };
        run.entered.push(constructor);
        let object = key.frame.get(registers[0])?;
        if id != link.object || object != args[0] {
            return Err(Bad);
        }
        run.object = Some((id, object));
        let Op::Field {
            store: true,
            actor,
            register,
            field,
        } = run.step(self, &mut key)?
        else {
            return Err(Bad);
        };
        let array = key.frame.get(register)?;
        if field != link.keys_field || key.frame.get(actor)? != object || array != args[1] {
            return Err(Bad);
        }
        run.member = Some((field, array));
        if !matches!(run.step(self, &mut key)?, Op::Return(None)) {
            return Err(Bad);
        }
        run.returned = Some(constructor);

        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }) = run.step(self, &mut search)?
        else {
            return Err(Bad);
        };
        let map = chain
            .instance
            .as_ref()
            .ok_or(Bad)?
            .map(search.frame.get(receiver)?, field)?;
        search.frame.put(dst, map);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = run.step(self, &mut search)?
        else {
            return Err(Bad);
        };
        let args = [search.frame.get(args[0])?, search.frame.get(args[1])?];
        if id != link.get || args != [map, Value::FormatKey] {
            return Err(Bad);
        }
        run.request = Some((id, args[0], args[1]));
        if let Some(target) = plan.search() {
            let mut get = self.enter_linked(body, app, target.key(), &args)?;
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 1,
            } = run.step(self, &mut get)?
            else {
                return Err(Bad);
            };
            run.entered.push(target.key());
            run.hash = Some((id, get.frame.get(args[0])?));
            if plan.key_hash().is_some() {
                run.computed = Some(run.hash_key(self, body, app, &mut get)?);
                if plan.spread_key().is_some() {
                    run.miss =
                        Some(run.finish_get(self, body, app, chain, &mut get, &mut search)?);
                }
            }
        }
        if plan.creation().is_some() {
            run.creation = Some(run.create_object(self, body, app, chain)?);
            if let Some((_, _, created)) = run.creation.as_ref().and_then(|state| state.returned) {
                run.deliver(self, &mut search, created)?;
                let Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }) = run.step(self, &mut search)?
                else {
                    return Err(Bad);
                };
                let current = chain
                    .instance
                    .as_ref()
                    .ok_or(Bad)?
                    .map(search.frame.get(receiver)?, field)?;
                if current != map {
                    return Err(Bad);
                }
                search.frame.put(dst, current);
                let Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 3,
                } = run.step(self, &mut search)?
                else {
                    return Err(Bad);
                };
                let args = object::arguments::<3>(&search.frame, args)?;
                if id != link.insert || args != [map, Value::FormatKey, created] {
                    return Err(Bad);
                }
                run.insert = Some((id, args));
                if let Some((key, put)) = plan.insertion() {
                    let mut concrete = self.enter_linked(body, app, key, &args)?;
                    run.entered.push(key);
                    let Op::Invoke {
                        target: Call::Local(target),
                        args,
                        argc: 4,
                    } = run.step(self, &mut concrete)?
                    else {
                        return Err(Bad);
                    };
                    let values = object::arguments::<4>(&concrete.frame, args)?;
                    if target != put || values != [map, Value::FormatKey, created, Value::Int(1)] {
                        return Err(Bad);
                    }
                    run.delegate = Some((key, target, values));
                    if plan.write().is_some() {
                        let written = run.write_map(
                            self,
                            body,
                            app,
                            chain,
                            &mut concrete,
                            &mut search,
                            &mut active,
                        )?;
                        run.written = Some(written);
                    }
                }
            }
        }
        run.validate(body, chain)?;
        Ok(run)
    }
}
