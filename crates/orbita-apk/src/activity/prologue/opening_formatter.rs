//! Forward the original pattern and Locale.US from FileLog.init. The
//! static and virtual bodies share the initialized cache object. The
//! nullable time-zone argument comes from the signed caller's const/4.
use super::*;

pub(super) struct Formatting {
    pub(super) calls: usize,
    steps: usize,
    pub(super) entered: Vec<usize>,
    params: [Value; 2],
    arguments: Option<[Value; 4]>,
    pending: Option<usize>,
}
impl Formatting {
    fn step(&mut self, event: &mut Event<'_>, active: &mut linked::Active<'_>) -> Result<Op> {
        let (op, cost) = active.step(event)?;
        self.calls += 1;
        self.steps += cost;
        Ok(op)
    }
    pub(super) fn validate(&self, body: &Inherited, chain: &Chain) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let instance = chain.instance.as_ref().ok_or(Bad)?;
        let [pattern, locale] = self.params;
        if self.calls == 0
            || self.steps < self.calls
            || self.entered.as_slice() != link.keys()
            || !matches!(pattern, Value::NewString(_))
            || !matches!(locale, Value::Instance(_))
            || self.arguments != Some([instance.receiver, pattern, Value::Int(0), locale])
            || self.pending != Some(link.zone)
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let [factory, lookup] = self.entered.as_slice() else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue format_call entered={}/{} cache={} virtual={}/{} pattern={} locale={} calls={} steps={} waiting={}/{} Ljava/util/TimeZone;->getDefault()Ljava/util/TimeZone;",
           factory>>16,factory&65535,plan.entries[0].field,lookup>>16,lookup&65535,
           body.delivery.configure.pattern,body.delivery.configure.locale,self.calls,self.steps,link.file,self.pending.ok_or(Bad)?).map_err(|_|Bad)?;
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
        let [factory, lookup] = link.keys();
        let mut run = Formatting {
            calls: 0,
            steps: 0,
            entered: Vec::new(),
            params,
            arguments: None,
            pending: None,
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
        run.pending = Some(id);
        run.validate(body, chain)?;
        Ok(run)
    }
}
