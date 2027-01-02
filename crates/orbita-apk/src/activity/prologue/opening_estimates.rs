//! Resume init on its original frame. The typed array is independent of
//! the list. Each interface call uses the class of the actual element,
//! including repeated references to the same static month instance.
use super::*;

struct Measurement {
    index: usize,
    key: usize,
    value: i32,
}

pub(super) struct Initialized {
    array: Vec<Option<Value>>,
    rules: (u16, Value),
    measured: Vec<Measurement>,
    maximum: (u16, i32),
    returned: [usize; 2],
    printer: (u16, Value),
    next: (u8, u16),
}
impl Initialized {
    pub(super) fn parser(&self) -> (u8, u16) {
        self.next
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.measured.iter().map(|m| m.key)
    }
    pub(super) fn completed(&self) -> usize {
        self.measured.len() + self.returned.len()
    }
    pub(super) fn validate(&self, body: &Inherited, parsed: &pattern::Parsed) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let creation = plan.creation().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let pattern = plan.pattern().ok_or(Bad)?;
        let dispatch = pattern.estimates.as_ref().ok_or(Bad)?;
        let [_, ctor, init] = printing.keys();
        if parsed.returned() != Some(Value::RuleList)
            || self.rules != (printing.rules, Value::RuleArray)
            || self.maximum.0 != printing.maximum
            || self.returned != [init, ctor]
            || self.printer != (creation.printer.field, Value::DatePrinter)
            || self.next.1 != creation.parser.kind
            || self.measured.len() != self.array.len()
            || self.array.len() != parsed.list().len()
        {
            return Err(Bad);
        }
        let mut total = 0i32;
        for (index, entry) in self.measured.iter().rev().enumerate() {
            let (class, receiver) = parsed.rule(index)?;
            let target = dispatch.iter().find(|r| r.kind == class).ok_or(Bad)?;
            if entry.index != index
                || self.array[index] != Some(receiver)
                || entry.key != target.key(pattern.file)
                || entry.value < 0
            {
                return Err(Bad);
            }
            total = total.checked_add(entry.value).ok_or(Bad)?;
        }
        if total != self.maximum.1 {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let creation = plan.creation().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        writeln!(out,"APK prologue printer_rules size={} to_array={} array={} rules={} count={} interface={}",
            printing.size,printing.to_array,printing.array,self.rules.0,self.array.len(),printing.estimate).map_err(|_|Bad)?;
        write!(out, "APK prologue printer_estimates returned=").map_err(|_| Bad)?;
        for (i, entry) in self.measured.iter().enumerate() {
            write!(
                out,
                "{}{}:{}",
                if i == 0 { "" } else { "," },
                entry.key & 65535,
                entry.value
            )
            .map_err(|_| Bad)?;
        }
        writeln!(out, " field={} maximum={}", self.maximum.0, self.maximum.1).map_err(|_| Bad)?;
        let [init, ctor] = self.returned;
        writeln!(out,"APK prologue printer_return init={}/{} constructor={}/{} stored={} requested={}/{} clinit={}",
            init>>16,init&65535,ctor>>16,ctor&65535,self.printer.0,creation.file,self.next.1,creation.parser.initializer).map_err(|_|Bad)
    }
}

impl Formatting {
    fn rule_array(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        parsed: &pattern::Parsed,
        setup: &mut linked::Active<'_>,
    ) -> Result<(Vec<Option<Value>>, (u16, Value))> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let pattern = plan.pattern().ok_or(Bad)?;
        let dispatch = pattern.estimates.as_ref().ok_or(Bad)?;
        let list = parsed.returned().ok_or(Bad)?;
        self.deliver(event, setup, list)?;
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = self.step(event, setup)?
        else {
            return Err(Bad);
        };
        if list != Value::RuleList || id != printing.size || setup.frame.get(args[0])? != list {
            return Err(Bad);
        }
        let count = i32::try_from(parsed.list().len()).map_err(|_| Bad)?;
        self.deliver(event, setup, Value::Int(count))?;
        let Op::NewArray(dst, len) = self.step(event, setup)? else {
            return Err(Bad);
        };
        let Value::Int(n) = setup.frame.get(len)? else {
            return Err(Bad);
        };
        if n != count {
            return Err(Bad);
        }
        let mut array = vec![None; usize::try_from(n).map_err(|_| Bad)?];
        setup.frame.put(dst, Value::RuleArray);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = self.step(event, setup)?
        else {
            return Err(Bad);
        };
        let [source, buffer] = object::arguments::<2>(&setup.frame, args)?;
        if id != printing.to_array || source != list || buffer != Value::RuleArray {
            return Err(Bad);
        }
        for (index, slot) in array.iter_mut().enumerate() {
            let (class, receiver) = parsed.rule(index)?;
            if !dispatch.iter().any(|r| r.kind == class) {
                return Err(Bad);
            }
            *slot = Some(receiver);
        }
        self.deliver(event, setup, buffer)?;
        let Op::Startup(StartupOp::Cast { object, interface }) = self.step(event, setup)? else {
            return Err(Bad);
        };
        if interface != printing.array || setup.frame.get(object)? != buffer {
            return Err(Bad);
        }
        let Op::Field {
            actor,
            register,
            field,
            store: true,
        } = self.step(event, setup)?
        else {
            return Err(Bad);
        };
        let rules = (field, setup.frame.get(register)?);
        if setup.frame.get(actor)? != Value::DatePrinter || rules != (printing.rules, buffer) {
            return Err(Bad);
        }
        let Op::ArrayLength(dst, src) = self.step(event, setup)? else {
            return Err(Bad);
        };
        if setup.frame.get(src)? != buffer {
            return Err(Bad);
        }
        setup.frame.put(
            dst,
            Value::Int(i32::try_from(array.len()).map_err(|_| Bad)?),
        );
        Ok((array, rules))
    }

    fn estimate(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &pattern::Parsed,
        index: usize,
        receiver: Value,
    ) -> Result<Measurement> {
        let pattern = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let (class, instance) = parsed.rule(index)?;
        if receiver != instance {
            return Err(Bad);
        }
        let target = pattern
            .estimates
            .as_ref()
            .ok_or(Bad)?
            .iter()
            .find(|r| r.kind == class)
            .ok_or(Bad)?;
        let key = target.key(pattern.file);
        let mut call = event.enter_linked(body, app, key, &[receiver])?;
        let mut op = self.step(event, &mut call)?;
        self.entered.push(key);
        if let Some(member) = target.text {
            let Op::Startup(StartupOp::ReadMember {
                dst,
                receiver: actor,
                field,
            }) = op
            else {
                return Err(Bad);
            };
            if field != member || call.frame.get(actor)? != receiver {
                return Err(Bad);
            }
            let (text, length) = parsed.text(index, field)?;
            call.frame.put(dst, text);
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 1,
            } = self.step(event, &mut call)?
            else {
                return Err(Bad);
            };
            if id != pattern.length || call.frame.get(args[0])? != text {
                return Err(Bad);
            }
            self.deliver(event, &mut call, Value::Int(length))?;
            op = self.step(event, &mut call)?;
        }
        let Op::Return(Some(reg)) = op else {
            return Err(Bad);
        };
        let Value::Int(value) = call.frame.get(reg)? else {
            return Err(Bad);
        };
        Ok(Measurement { index, key, value })
    }

    pub(super) fn finish_printer(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &pattern::Parsed,
        setup: &mut linked::Active<'_>,
        ctor: &mut linked::Active<'_>,
        caller: &mut linked::Active<'_>,
    ) -> Result<Initialized> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let printing = plan.printing().ok_or(Bad)?;
        let creation = plan.creation().ok_or(Bad)?;
        let (array, rules) = self.rule_array(event, body, parsed, setup)?;
        let mut measured = Vec::with_capacity(array.len());
        let maximum = loop {
            match self.step(event, setup)? {
                Op::Field {
                    actor,
                    register,
                    field,
                    store: true,
                } if field == printing.maximum
                    && setup.frame.get(actor)? == Value::DatePrinter
                    && measured.len() == array.len() =>
                {
                    let Value::Int(value) = setup.frame.get(register)? else {
                        return Err(Bad);
                    };
                    break (field, value);
                }
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }) if field == rules.0 && setup.frame.get(receiver)? == Value::DatePrinter => {
                    setup.frame.put(dst, rules.1);
                }
                _ => return Err(Bad),
            }
            let Op::GetObject(dst, src, idx) = self.step(event, setup)? else {
                return Err(Bad);
            };
            let Value::Int(index) = setup.frame.get(idx)? else {
                return Err(Bad);
            };
            let index = usize::try_from(index).map_err(|_| Bad)?;
            if setup.frame.get(src)? != rules.1
                || index.checked_add(1) != array.len().checked_sub(measured.len())
            {
                return Err(Bad);
            }
            let receiver = array.get(index).copied().flatten().ok_or(Bad)?;
            setup.frame.put(dst, receiver);
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 1,
            } = self.step(event, setup)?
            else {
                return Err(Bad);
            };
            if id != printing.estimate || setup.frame.get(args[0])? != receiver {
                return Err(Bad);
            }
            let item = self.estimate(event, body, app, parsed, index, receiver)?;
            self.deliver(event, setup, Value::Int(item.value))?;
            measured.push(item);
        };
        if !matches!(self.step(event, setup)?, Op::Return(None))
            || !matches!(self.step(event, ctor)?, Op::Return(None))
        {
            return Err(Bad);
        }
        let [_, constructor, init] = printing.keys();
        let Op::Field {
            actor,
            register,
            field,
            store: true,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        let printer = (field, caller.frame.get(register)?);
        if caller.frame.get(actor)? != Value::DateFormat(self.slot)
            || printer != (creation.printer.field, Value::DatePrinter)
        {
            return Err(Bad);
        }
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, caller)? else {
            return Err(Bad);
        };
        let state = Initialized {
            array,
            rules,
            measured,
            maximum,
            returned: [init, constructor],
            printer,
            next: (dst, kind),
        };
        state.validate(body, parsed)?;
        Ok(state)
    }
}
