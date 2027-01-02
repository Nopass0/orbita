//! Enter the same getStrategy body for both tokens. The application's
//! switch, never a host table of token characters, selects the field or
//! the constructor. Preserve the strategy references at addRegex.
use super::*;
#[path = "opening_date_assembly.rs"]
mod assembly;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Selected {
    method: usize,
    receiver: Value,
    member: u16,
    copy: Option<([usize; 3], Value)>,
}
impl Selected {
    fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        core::iter::once(self.method).chain(self.copy.into_iter().flat_map(|c| c.0))
    }
    fn validate(&self, body: &Inherited, slot: u8) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = parser.selector.as_ref().ok_or(Bad)?;
        let [select, copy] = link.keys(parser.file);
        let keys = parser.constructors.as_ref().ok_or(Bad)?.keys(parser.file);
        if select != self.method {
            return Err(Bad);
        }
        match (self.receiver, self.copy) {
            (Value::ParserStrategy(i), None)
                if parser
                    .stores
                    .get(usize::from(i))
                    .is_some_and(|v| v.0 == self.member) =>
            {
                Ok(())
            }
            (Value::ParserCopy(n), Some((chain, Value::NewString(_))))
                if n == slot && chain == [copy, keys[5], keys[6]] && self.member == link.member =>
            {
                Ok(())
            }
            _ => Err(Bad),
        }
    }
}

pub(super) struct Lookahead {
    first: Selected,
    second: Selected,
    second_text: Value,
    region: Span,
    span: Span,
    next: (u16, Value),
    request: (usize, [Value; 3]),
    output: Option<assembly::Output>,
}
impl Lookahead {
    pub(super) fn returned(&self) -> bool {
        self.output.as_ref().is_some_and(assembly::Output::returned)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.first
            .keys()
            .chain(self.second.keys())
            .chain(self.output.iter().flat_map(|o| o.keys()))
    }
    pub(super) fn validate(&self, body: &Inherited, state: &Tokenization) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = parser.tokenizer.as_ref().ok_or(Bad)?;
        self.first.validate(body, 0)?;
        self.second.validate(body, 1)?;
        let region = self.region;
        let group = self.span;
        if self.output.is_some() != parser.emit.is_some() {
            return Err(Bad);
        }
        if let Some(output) = &self.output {
            output.validate(body, state, self)?;
        } else if !state.list.is_empty()
            || state.matcher.region() != region
            || state.matcher.span()? != group
        {
            return Err(Bad);
        }
        if region.start != state.first.end
            || region.end != state.region.end
            || group.start != region.start
            || group.end <= group.start
            || group.end > region.end
            || self.next != (link.next, self.second.receiver)
            || self.request
                != (
                    link.add_regex,
                    [self.first.receiver, Value::DateParser, state.builder],
                )
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(
        &self,
        body: &Inherited,
        state: &Tokenization,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = parser.tokenizer.as_ref().ok_or(Bad)?;
        let region = self.region;
        let group = self.span;
        writeln!(out,"APK prologue parser_select returned={}/{} calls=2 first={} end={} region_end={} region_call={} region={}/{} span={}/{} second={} next={} requested={}/{}",
            parser.file,link.strategy,self.first.member,link.end,link.region_end,link.region,region.start,region.end,group.start,group.end,self.second.member,self.next.0,parser.file,self.request.0).map_err(|_|Bad)?;
        if let Some(output) = &self.output {
            output.report(body, state, out)?;
        }
        Ok(())
    }
}

impl Formatting {
    fn select_token(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parser: &Parsing,
        slot: u8,
        args: [Value; 3],
    ) -> Result<Selected> {
        let binding = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = binding.selector.as_ref().ok_or(Bad)?;
        let [method, copy] = link.keys(binding.file);
        let keys = binding.constructors.as_ref().ok_or(Bad)?.keys(binding.file);
        let [Value::DateParser, input, Value::ParserCalendar] = args else {
            return Err(Bad);
        };
        let mut active = event.enter_linked(body, app, method, &args)?;
        self.entered.push(method);
        self.call_exact(event, &mut active, link.char_at, [input, Value::Int(0)])?;
        let units: Vec<_> = event
            .early
            .as_ref()
            .ok_or(Bad)?
            .generated_string(input)?
            .encode_utf16()
            .collect();
        let first = i32::from(*units.first().ok_or(Bad)?);
        self.deliver(event, &mut active, Value::Int(first))?;
        let mut selected = None;
        // Each valid path has one field read or allocation and at most
        // two length calls, one substring, one constructor and a return.
        for _ in 0..6 {
            match self.step(event, &mut active)? {
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }) if selected.is_none() => {
                    let receiver = parser
                        .class
                        .strategies
                        .as_ref()
                        .and_then(|s| s.member(field))
                        .ok_or(Bad)?;
                    if parser.class.fields.get(&field) != Some(&Cell::Reference(receiver)) {
                        return Err(Bad);
                    }
                    active.frame.put(dst, receiver);
                    selected = Some(Selected {
                        method,
                        receiver,
                        member: field,
                        copy: None,
                    });
                }
                Op::Startup(StartupOp::Allocate { dst, kind })
                    if selected.is_none() && kind == link.kind =>
                {
                    active.frame.put(dst, Value::ParserCopy(slot));
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                } if id == link.length && active.frame.get(args[0])? == input => {
                    self.deliver(event, &mut active, Value::Int(units.len() as i32))?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                } if id == link.substring => {
                    let [text, Value::Int(lo), Value::Int(hi)] =
                        object::arguments::<3>(&active.frame, args)?
                    else {
                        return Err(Bad);
                    };
                    if text != input {
                        return Err(Bad);
                    }
                    let range = units.get(lo as usize..hi as usize).ok_or(Bad)?;
                    let literal = String::from_utf16(range).map_err(|_| Bad)?;
                    let value = event.early.as_mut().ok_or(Bad)?.literal(&literal)?;
                    self.deliver(event, &mut active, value)?;
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                } if id == usize::from(link.copy.id) && selected.is_none() => {
                    let pair = object::arguments::<2>(&active.frame, args)?;
                    let [receiver, text] = pair;
                    if receiver != Value::ParserCopy(slot) || !matches!(text, Value::NewString(_)) {
                        return Err(Bad);
                    }
                    let mut ctor = event.enter_linked(body, app, copy, &pair)?;
                    self.entered.push(copy);
                    self.call_exact(event, &mut ctor, keys[5] & 65535, [receiver, Value::Int(0)])?;
                    self.strategy_base(event, body, app, receiver)?;
                    let Op::Field {
                        actor,
                        register,
                        store: true,
                        field,
                    } = self.step(event, &mut ctor)?
                    else {
                        return Err(Bad);
                    };
                    if field != link.member
                        || ctor.frame.get(actor)? != receiver
                        || ctor.frame.get(register)? != text
                        || !matches!(self.step(event, &mut ctor)?, Op::Return(None))
                    {
                        return Err(Bad);
                    }
                    selected = Some(Selected {
                        method,
                        receiver,
                        member: field,
                        copy: Some(([copy, keys[5], keys[6]], text)),
                    });
                }
                Op::Return(Some(reg)) => {
                    let result = selected.ok_or(Bad)?;
                    if active.frame.get(reg)? != result.receiver {
                        return Err(Bad);
                    }
                    result.validate(body, slot)?;
                    return Ok(result);
                }
                _ => return Err(Error::Framework),
            }
        }
        Err(Bad)
    }

    pub(super) fn read_ahead(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        active: &mut linked::Active<'_>,
        parser: &Parsing,
        state: &mut Tokenization,
    ) -> Result<Lookahead> {
        let binding = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = binding.tokenizer.as_ref().ok_or(Bad)?;
        let compiled = parser.class.compiled.as_ref().ok_or(Bad)?;
        let first = self.select_token(event, body, app, parser, 0, state.strategy.1)?;
        self.deliver(event, active, first.receiver)?;
        let receiver = Value::ParserMatcher;
        self.call_exact(event, active, link.end, [receiver])?;
        let start = state.matcher.span()?.end;
        self.deliver(event, active, Value::Int(start as i32))?;
        self.call_exact(event, active, link.region_end, [receiver])?;
        let end = state.matcher.region().end;
        self.deliver(event, active, Value::Int(end as i32))?;
        self.call_exact(
            event,
            active,
            link.region,
            [receiver, Value::Int(start as i32), Value::Int(end as i32)],
        )?;
        state.matcher.set_region(start, end)?;
        self.call_exact(event, active, link.looking_at, [receiver])?;
        let matched = state
            .matcher
            .prefix(|units| compiled.program.looking_at(units))?;
        self.deliver(event, active, Value::Int(i32::from(matched)))?;
        if !matched {
            return Err(Error::Framework);
        }
        self.call_exact(event, active, link.group, [receiver])?;
        let token = state.matcher.text(state.matcher.span()?)?;
        let text = event.early.as_mut().ok_or(Bad)?.literal(&token)?;
        self.deliver(event, active, text)?;
        let args = [Value::DateParser, text, Value::ParserCalendar];
        self.call_exact(event, active, link.strategy, args)?;
        let second = self.select_token(event, body, app, parser, 1, args)?;
        self.deliver(event, active, second.receiver)?;
        let next = self.store_date_field(event, active, link.next)?;
        let args = [first.receiver, Value::DateParser, state.builder];
        self.call_exact(event, active, link.add_regex, args)?;
        let mut result = Lookahead {
            first,
            second,
            second_text: text,
            region: state.matcher.region(),
            span: state.matcher.span()?,
            next,
            request: (link.add_regex, args),
            output: None,
        };
        if binding.emit.is_some() {
            result.output =
                Some(self.finish_tokens(event, body, app, active, parser, state, &result)?);
        }
        Ok(result)
    }
}
