//! The signed scanner chooses the next character and controls both loops.
//! Service slots receive an event-owned UTF-16 buffer and one shared index.
use super::*;

#[path = "opening_literals.rs"]
mod literals;
#[path = "opening_months.rs"]
mod months;
pub(super) use months::Month;
#[path = "opening_numbers.rs"]
mod numbers;

enum Branch {
    Numeric {
        field: i32,
        width: i32,
        selector: usize,
        instance: Option<numbers::Number>,
    },
    Literal {
        substring: usize,
        class: u16,
        text: Vec<u16>,
        instance: Option<literals::Literal>,
    },
    Month {
        field: u16,
        instance: Option<months::Month>,
    },
}
pub(super) struct Selection {
    token: Vec<u16>,
    calls: usize,
    steps: usize,
    scanner: usize,
    index: i32,
    slot: usize,
    branch: Branch,
}
impl Selection {
    fn number(&self) -> Option<&numbers::Number> {
        match &self.branch {
            Branch::Numeric { instance, .. } => instance.as_ref(),
            _ => None,
        }
    }
    fn literal(&self) -> Option<&literals::Literal> {
        match &self.branch {
            Branch::Literal { instance, .. } => instance.as_ref(),
            _ => None,
        }
    }
    fn singleton(&self) -> Option<&months::Month> {
        match &self.branch {
            Branch::Month { instance, .. } => instance.as_ref(),
            _ => None,
        }
    }
    pub(super) fn month(&self, which: u16) -> Option<&months::Month> {
        match &self.branch {
            Branch::Month { field, instance } if *field == which => instance.as_ref(),
            _ => None,
        }
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        core::iter::once(self.scanner)
            .chain(self.number().into_iter().flat_map(|n| n.keys()))
            .chain(self.literal().map(|l| l.key))
            .chain(
                self.singleton()
                    .and_then(|m| m.keys(self.slot))
                    .into_iter()
                    .flatten(),
            )
    }
    pub(super) fn rule(&self) -> Result<(u16, Value)> {
        let kind = match &self.branch {
            Branch::Numeric { .. } => self.number().ok_or(Bad)?.kind,
            Branch::Literal { class, .. } => *class,
            Branch::Month { .. } => self.singleton().ok_or(Bad)?.kind,
        };
        Ok((kind, self.receiver().ok_or(Bad)?))
    }
    pub(super) fn text(&self, field: u16) -> Result<(Value, i32)> {
        let Branch::Literal { text, .. } = &self.branch else {
            return Err(Bad);
        };
        let value = self.literal().ok_or(Bad)?.read(field)?;
        if value != Value::DateLiteral(self.slot) {
            return Err(Bad);
        }
        Ok((value, i32::try_from(text.len()).map_err(|_| Bad)?))
    }
    pub(super) fn receiver(&self) -> Option<Value> {
        self.number()
            .map(|n| n.receiver)
            .or_else(|| self.literal().map(|l| l.receiver))
            .or_else(|| self.singleton().map(|m| m.receiver))
    }
    pub(super) fn validate(&self, body: &Inherited, parsed: &Parsed, slot: usize) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let scan = link.scanner.as_ref().ok_or(Bad)?;
        if usize::from(scan.method.id) != parsed.token
            || self.scanner != scan.key(link.file)
            || self.calls == 0
            || self.steps < self.calls
            || self.token.is_empty()
            || self.token.len() > parsed.length as usize + 1
            || !(0..=parsed.length).contains(&self.index)
            || slot > 0 && self.index <= parsed.selected[slot - 1].index
            || self.receiver() != parsed.list.2.get(slot).copied()
            || slot != self.slot
            || self.singleton().is_none()
                && self.receiver().is_some_and(|v| v != Value::DateRule(slot))
            || self.receiver().is_none() && slot + 1 != parsed.selected.len()
        {
            return Err(Bad);
        }
        match &self.branch {
            Branch::Numeric {
                field,
                width,
                selector,
                instance,
            } => {
                if *width < 1
                    || *field < 0
                    || *selector != link.number
                    || instance.is_some() != link.numbers.is_some()
                {
                    return Err(Bad);
                }
                if let Some(n) = instance {
                    n.validate(body, *field, *width)?;
                }
            }
            Branch::Literal {
                substring,
                class,
                text,
                instance,
            } => {
                if *substring != link.substring
                    || self.token[0] != u16::from(b'\'')
                    || self.token[1..] != text[..]
                    || *class != link.literals[usize::from(text.len() != 1)]
                    || instance.is_some() != link.text_rules.is_some()
                {
                    return Err(Bad);
                }
                if let Some(rule) = instance {
                    rule.validate(body, slot, text)?;
                }
            }
            Branch::Month { field, instance } => {
                if !link.months.contains(field) || instance.is_some() != link.month_rules.is_some()
                {
                    return Err(Bad);
                }
                if let Some(value) = instance {
                    value.validate(body, *field, slot)?;
                    let first = !parsed.prior_months.contains_key(field)
                        && parsed.selected[..slot]
                            .iter()
                            .all(|s| s.month(*field).is_none());
                    if value.keys(slot).is_some() != first {
                        return Err(Bad);
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn index(&self) -> i32 {
        self.index
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let scan = link.scanner.as_ref().ok_or(Bad)?;
        write!(out,"APK prologue pattern_token returned={}/{} units={} ops={} calls={} steps={} first={} length={}",
            link.file,scan.method.id,scan.units,scan.operations(),self.calls,self.steps,
            self.token.first().ok_or(Bad)?,self.token.len()).map_err(|_|Bad)?;
        match &self.branch {
            Branch::Numeric {
                field,
                width,
                selector,
                instance,
            } => {
                writeln!(
                    out,
                    " field={field} width={width} {}={}/{selector}",
                    if instance.is_some() {
                        "invoked"
                    } else {
                        "waiting"
                    },
                    link.file
                )
                .map_err(|_| Bad)?;
                if let Some(n) = instance {
                    n.report(out)?;
                }
            }
            Branch::Literal {
                substring,
                class,
                text,
                instance,
            } => {
                writeln!(
                    out,
                    " substring={substring} units={} {}={}/{class}",
                    text.len(),
                    if instance.is_some() {
                        "allocated"
                    } else {
                        "next_allocation"
                    },
                    link.file
                )
                .map_err(|_| Bad)?;
                if let Some(rule) = instance {
                    rule.report(out)?
                }
            }
            Branch::Month { field, instance } => {
                writeln!(
                    out,
                    " {}={}/{field}",
                    if instance.is_some() {
                        "read_static"
                    } else {
                        "waiting_static"
                    },
                    link.file
                )
                .map_err(|_| Bad)?;
                if let Some(value) = instance {
                    value.report(out)?;
                }
            }
        }
        Ok(())
    }
}

fn character(input: &[u16], index: Value) -> Result<Value> {
    let at = usize::try_from(index.int()?).map_err(|_| Bad)?;
    Ok(Value::Int(i32::from(*input.get(at).ok_or(Bad)?)))
}

impl Formatting {
    fn scan_token(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &mut Parsed,
    ) -> Result<Vec<u16>> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.pattern().ok_or(Bad)?;
        let scan = link.scanner.as_ref().ok_or(Bad)?;
        let [object, pattern, offset] = parsed.arguments;
        if parsed.token != usize::from(scan.method.id)
            || object != Value::DatePrinter
            || pattern != self.params[0]
            || offset != Value::DateOffset
            || parsed.offsets.len() != 1
        {
            return Err(Bad);
        }
        let input = &parsed.input;
        if i32::try_from(input.len()).map_err(|_| Bad)? != parsed.length {
            return Err(Bad);
        }
        let key = scan.key(link.file);
        let mut active = event.enter_linked(body, app, key, &parsed.arguments)?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        self.entered.push(key);
        if kind != scan.builder {
            return Err(Bad);
        }
        active.frame.put(dst, Value::DateBuilder);
        let Op::Invoke {
            target: Call::Local(init),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if init != scan.init || active.frame.get(args[0])? != Value::DateBuilder {
            return Err(Bad);
        }
        // One optional leading quote plus at most one output unit per input unit.
        let limit = input.len().checked_add(1).ok_or(Bad)?;
        let mut builder = Vec::with_capacity(limit.min(16));
        let Op::GetInt(dst, array, at) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if active.frame.get(array)? != offset || active.frame.get(at)?.int()? != 0 {
            return Err(Bad);
        }
        active.frame.put(dst, Value::Int(parsed.offsets[0]));
        let Op::Invoke {
            target: Call::Local(length),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if length != link.length || active.frame.get(args[0])? != pattern {
            return Err(Bad);
        }
        self.deliver(event, &mut active, Value::Int(parsed.length))?;

        loop {
            match self.step(event, &mut active)? {
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 2,
                } if id == link.char_at => {
                    if active.frame.get(args[0])? != pattern {
                        return Err(Bad);
                    }
                    let unit = character(input, active.frame.get(args[1])?)?;
                    self.deliver(event, &mut active, unit)?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 2,
                } if id == scan.append => {
                    if active.frame.get(args[0])? != Value::DateBuilder || builder.len() >= limit {
                        return Err(Bad);
                    }
                    builder
                        .push(u16::try_from(active.frame.get(args[1])?.int()?).map_err(|_| Bad)?);
                }
                Op::PutArrayInt(src, array, at) => {
                    if active.frame.get(array)? != offset || active.frame.get(at)?.int()? != 0 {
                        return Err(Bad);
                    }
                    parsed.offsets[0] = active.frame.get(src)?.int()?;
                    break;
                }
                _ => return Err(Bad),
            }
        }
        let Op::Invoke {
            target: Call::Local(text),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if text != scan.text || active.frame.get(args[0])? != Value::DateBuilder {
            return Err(Bad);
        }
        self.deliver(event, &mut active, Value::DateToken(parsed.selected.len()))?;
        let Op::Return(Some(reg)) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if active.frame.get(reg)? != Value::DateToken(parsed.selected.len()) {
            return Err(Bad);
        }
        // No builder escapes the method, so ownership transfers to the returned string.
        Ok(builder)
    }
    fn select_rule(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &mut Parsed,
        caller: &mut linked::Active<'_>,
    ) -> Result<Selection> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let (before, prior) = (self.calls, self.steps);
        let token = self.scan_token(event, body, app, parsed)?;
        let (calls, steps) = (self.calls - before, self.steps - prior);
        self.deliver(event, caller, Value::DateToken(parsed.selected.len()))?;
        let Op::GetInt(dst, array, at) = self.step(event, caller)? else {
            return Err(Bad);
        };
        if caller.frame.get(array)? != Value::DateOffset || caller.frame.get(at)?.int()? != 0 {
            return Err(Bad);
        }
        caller.frame.put(dst, Value::Int(parsed.offsets[0]));
        let Op::Invoke {
            target: Call::Local(length),
            args,
            argc: 1,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        if length != link.length
            || caller.frame.get(args[0])? != Value::DateToken(parsed.selected.len())
        {
            return Err(Bad);
        }
        self.deliver(
            event,
            caller,
            Value::Int(i32::try_from(token.len()).map_err(|_| Bad)?),
        )?;
        let Op::Invoke {
            target: Call::Local(at),
            args,
            argc: 2,
        } = self.step(event, caller)?
        else {
            return Err(Bad);
        };
        if at != link.char_at
            || caller.frame.get(args[0])? != Value::DateToken(parsed.selected.len())
        {
            return Err(Bad);
        }
        let first = character(&token, caller.frame.get(args[1])?)?;
        self.deliver(event, caller, first)?;
        let slot = parsed.selected.len();
        let scanner = link.scanner.as_ref().ok_or(Bad)?.key(link.file);
        let index = parsed.offsets[0];
        let branch = match self.step(event, caller)? {
            Op::Invoke {
                target: Call::Local(selector),
                args,
                argc: 3,
            } if selector == link.number => {
                let arguments = object::arguments::<3>(&caller.frame, args)?;
                let [Value::DatePrinter, Value::Int(field), Value::Int(width)] = arguments else {
                    return Err(Bad);
                };
                let instance = if link.numbers.is_some() {
                    let rule =
                        self.construct_number(event, body, app, arguments, Value::DateRule(slot))?;
                    self.deliver(event, caller, rule.receiver)?;
                    Some(rule)
                } else {
                    None
                };
                Branch::Numeric {
                    field,
                    width,
                    selector,
                    instance,
                }
            }
            Op::Invoke {
                target: Call::Local(substring),
                args,
                argc: 2,
            } if substring == link.substring => {
                if caller.frame.get(args[0])? != Value::DateToken(slot) {
                    return Err(Bad);
                }
                let from = usize::try_from(caller.frame.get(args[1])?.int()?).map_err(|_| Bad)?;
                let text = token.get(from..).ok_or(Bad)?.to_vec();
                self.deliver(event, caller, Value::DateLiteral(slot))?;
                let Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } = self.step(event, caller)?
                else {
                    return Err(Bad);
                };
                if id != link.length || caller.frame.get(args[0])? != Value::DateLiteral(slot) {
                    return Err(Bad);
                }
                self.deliver(
                    event,
                    caller,
                    Value::Int(i32::try_from(text.len()).map_err(|_| Bad)?),
                )?;
                let Op::Startup(StartupOp::Allocate { dst, kind: class }) =
                    self.step(event, caller)?
                else {
                    return Err(Bad);
                };
                if class != link.literals[usize::from(text.len() != 1)] {
                    return Err(Bad);
                }
                let instance = if link.text_rules.is_some() {
                    caller.frame.put(dst, Value::DateRule(slot));
                    Some(self.construct_literal(event, body, app, caller, slot, &text)?)
                } else {
                    None
                };
                Branch::Literal {
                    substring,
                    class,
                    text,
                    instance,
                }
            }
            Op::Startup(StartupOp::ReadStatic {
                field,
                opcode: 0x62,
                dst,
            }) if link.months.contains(&field) => {
                let instance = if link.month_rules.is_some() {
                    let result = self.read_month(event, body, app, parsed, field)?;
                    caller.frame.put(dst, result.receiver);
                    Some(result)
                } else {
                    None
                };
                Branch::Month { field, instance }
            }
            _ => return Err(Error::Framework),
        };
        Ok(Selection {
            token,
            calls,
            steps,
            scanner,
            index,
            slot,
            branch,
        })
    }

    pub(super) fn collect_rules(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parsed: &mut Parsed,
        caller: &mut linked::Active<'_>,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.pattern().ok_or(Bad)?;
        let field = plan.printing().ok_or(Bad)?.fields[0];
        loop {
            if parsed.selected.len() >= parsed.input.len() {
                return Err(Bad);
            }
            let selection = self.select_rule(event, body, app, parsed, caller)?;
            let value = selection.receiver();
            let end = selection.index;
            parsed.selected.push(selection);
            let Some(value) = value else { return Ok(()) };
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } = self.step(event, caller)?
            else {
                return Err(Bad);
            };
            if id != link.add
                || object::arguments::<2>(&caller.frame, args)? != [Value::RuleList, value]
            {
                return Err(Bad);
            }
            // ArrayList.add discards the boolean result at this call site.
            parsed.list.2.push(value);
            match self.step(event, caller)? {
                Op::Return(Some(reg)) => {
                    let result = caller.frame.get(reg)?;
                    if result != Value::RuleList || end + 1 < parsed.length {
                        return Err(Bad);
                    }
                    parsed.returned = Some(result);
                    return Ok(());
                }
                Op::PutArrayInt(src, array, at) => {
                    let start = caller.frame.get(src)?.int()?;
                    if caller.frame.get(array)? != Value::DateOffset
                        || caller.frame.get(at)?.int()? != 0
                        || start != end.checked_add(1).ok_or(Bad)?
                        || !(0..parsed.length).contains(&start)
                    {
                        return Err(Bad);
                    }
                    parsed.offsets[0] = start;
                }
                _ => return Err(Bad),
            }
            let op = self.step(event, caller)?;
            if self.printer_field(caller, op, field)? != parsed.arguments[1] {
                return Err(Bad);
            }
            let Op::Invoke {
                target: Call::Local(token),
                args,
                argc: 3,
            } = self.step(event, caller)?
            else {
                return Err(Bad);
            };
            if token != parsed.token
                || object::arguments::<3>(&caller.frame, args)? != parsed.arguments
            {
                return Err(Bad);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn char_at_returns_one_utf16_unit_and_rejects_other_registers() {
        let units: Vec<_> = "a🙂".encode_utf16().collect();
        assert_eq!(character(&units, Value::Int(0)).unwrap(), Value::Int(97));
        assert_eq!(
            character(&units, Value::Int(1)).unwrap(),
            Value::Int(0xd83d)
        );
        assert_eq!(
            character(&units, Value::Int(2)).unwrap(),
            Value::Int(0xde42)
        );
        for index in [Value::Int(-1), Value::Int(3), Value::DateToken(0)] {
            assert!(character(&units, index).is_err());
        }
    }
}
