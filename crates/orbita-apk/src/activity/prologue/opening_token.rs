//! The signed scanner chooses the next character and controls both loops.
//! Service slots receive an event-owned UTF-16 buffer and one shared index.
use super::*;

pub(super) struct Selection {
    token: Vec<u16>,
    calls: usize,
    steps: usize,
    field: i32,
    width: i32,
    selector: usize,
}
impl Selection {
    pub(super) fn validate(&self, body: &Inherited, parsed: &Parsed) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let scan = link.scanner.as_ref().ok_or(Bad)?;
        if usize::from(scan.method.id) != parsed.token
            || self.calls == 0
            || self.steps < self.calls
            || self.token.is_empty()
            || self.token.len() > parsed.length as usize + 1
            || self.width < 1
            || self.field < 0
            || self.selector != link.number
            || parsed.offsets.len() != 1
            || !(0..=parsed.length).contains(&parsed.offsets[0])
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        let scan = link.scanner.as_ref().ok_or(Bad)?;
        writeln!(out,"APK prologue pattern_token returned={}/{} units={} ops={} calls={} steps={} first={} length={} field={} width={} waiting={}/{}",
            link.file,scan.method.id,scan.units,scan.operations(),self.calls,self.steps,
            self.token.first().ok_or(Bad)?,self.token.len(),self.field,self.width,link.file,self.selector).map_err(|_|Bad)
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
        let input: Vec<_> = event
            .early
            .as_ref()
            .ok_or(Bad)?
            .generated_string(pattern)?
            .encode_utf16()
            .collect();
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
        let mut builder = Vec::with_capacity(limit);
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
                    let unit = character(&input, active.frame.get(args[1])?)?;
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
        self.deliver(event, &mut active, Value::DateToken)?;
        let Op::Return(Some(reg)) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if active.frame.get(reg)? != Value::DateToken {
            return Err(Bad);
        }
        // No builder escapes the method, so ownership transfers to the returned string.
        Ok(builder)
    }
    pub(super) fn first_token(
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
        self.deliver(event, caller, Value::DateToken)?;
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
        if length != link.length || caller.frame.get(args[0])? != Value::DateToken {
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
        if at != link.char_at || caller.frame.get(args[0])? != Value::DateToken {
            return Err(Bad);
        }
        let first = character(&token, caller.frame.get(args[1])?)?;
        self.deliver(event, caller, first)?;
        let Op::Invoke {
            target: Call::Local(selector),
            args,
            argc: 3,
        } = self.step(event, caller)?
        else {
            return Err(Error::Framework);
        };
        let [receiver, Value::Int(field), Value::Int(width)] =
            object::arguments::<3>(&caller.frame, args)?
        else {
            return Err(Bad);
        };
        if selector != link.number || receiver != Value::DatePrinter {
            return Err(Bad);
        }
        Ok(Selection {
            token,
            calls,
            steps,
            field,
            width,
            selector,
        })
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
        for index in [Value::Int(-1), Value::Int(3), Value::DateToken] {
            assert!(character(&units, index).is_err());
        }
    }
}
