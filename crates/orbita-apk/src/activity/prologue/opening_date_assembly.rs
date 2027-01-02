//! Continue the original init loop. The two rolling strategy references
//! follow the signed field writes, not token names. Only selected captures
//! reach the typed array. Matcher input and builder data stay event-local.
use super::*;
#[path = "opening_date_append.rs"]
mod append;
use append::{Builder, Fields};
const MAX_TOKENS: usize = 32;

pub(super) struct Output {
    selected: Vec<Selected>,
    entered: Vec<usize>,
    array: (u16, Vec<Value>),
    cleared: [(u16, Value); 2],
    units: usize,
    request: (usize, Value),
    compiled: Option<CompiledPattern>,
}
struct CompiledPattern {
    program: regex::Program,
    field: (u16, Value),
}
impl Output {
    pub(super) fn returned(&self) -> bool {
        self.compiled.is_some()
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.entered.iter().copied()
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        state: &Tokenization,
        start: &Lookahead,
    ) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let token = parser.tokenizer.as_ref().ok_or(Bad)?;
        let emit = parser.emit.as_ref().ok_or(Bad)?;
        let [number, next, numeric, digit, width, quote, forward, escape] = emit.keys(parser.file);
        let bounds = state.matcher.region();
        let captures = self
            .selected
            .iter()
            .filter(|item| item.copy.is_none())
            .map(|item| item.receiver);
        if !matches!(self.selected.as_slice(),[first,second,..] if *first==start.first && *second==start.second)
            || self.selected.len() > MAX_TOKENS
            || bounds.start != bounds.end
            || bounds.end != state.region.end
            || state.matcher.span().is_ok()
            || self.array.0 != token.strategies
            || self.array.1 != state.list
            || !captures.eq(state.list.iter().copied())
            || self.cleared != [(token.next, Value::Int(0)), (token.current, Value::Int(0))]
            || self.request.0 != parser.compile
            || !matches!(self.request.1, Value::NewString(_))
            || self.units == 0
            || self.units > append::MAX_UNITS
            || self.compiled.as_ref().is_some_and(|p| {
                p.field != (token.parse_pattern, Value::ParserCompiled)
                    || p.program.groups != state.list.len()
                    || p.program.count() == 0
            })
        {
            return Err(Bad);
        }
        let mut trace = self.entered.iter().copied().peekable();
        for (index, item) in self.selected.iter().enumerate() {
            item.validate(body, index as u8)?;
            let after = self.selected.get(index + 1);
            if index > 0
                && let Some(selected) = after
            {
                for key in selected.keys() {
                    if trace.next() != Some(key) {
                        return Err(Bad);
                    }
                }
            }
            if item.copy.is_some() {
                for key in [quote, forward, escape] {
                    if trace.next() != Some(key) {
                        return Err(Bad);
                    }
                }
            } else {
                if trace.next() != Some(number) || trace.next() != Some(next) {
                    return Err(Bad);
                }
                if let Some(following) = after {
                    let key = if following.copy.is_some() {
                        digit
                    } else {
                        numeric
                    };
                    if trace.next() != Some(key) {
                        return Err(Bad);
                    }
                    if trace.peek() == Some(&width) {
                        trace.next();
                    }
                }
            }
        }
        if trace.next().is_some() {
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
        let emit = parser.emit.as_ref().ok_or(Bad)?;
        let literal = self.selected.iter().filter(|s| s.copy.is_some()).count();
        writeln!(out,"APK prologue parser_emit number={} quote={} digit={} tokens={} literals={} array={} size={} units={} requested={}/{}",
            emit.number.id,emit.quote.id,emit.is_digit,self.selected.len(),literal,
            self.array.0,state.list.len(),self.units,parser.file,self.request.0).map_err(|_|Bad)?;
        if let Some(value) = &self.compiled {
            let init = parser.tokenizer.as_ref().ok_or(Bad)?;
            writeln!(out, "APK prologue parser_generated returned={}/{} groups={} atoms={} stored={} init={}/{}",
                parser.file,self.request.0,value.program.groups,value.program.atoms,
                value.field.0,parser.file,init.method.id).map_err(|_| Bad)?;
        }
        Ok(())
    }
}

impl Formatting {
    pub(super) fn finish_tokens(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        active: &mut linked::Active<'_>,
        parser: &Parsing,
        state: &mut Tokenization,
        start: &Lookahead,
    ) -> Result<Output> {
        let binding = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = binding.tokenizer.as_ref().ok_or(Bad)?;
        let compiled = parser.class.compiled.as_ref().ok_or(Bad)?;
        let mut builder = Builder {
            body,
            app,
            receiver: state.builder,
            units: Vec::new(),
            entered: Vec::new(),
        };
        let mut selected = vec![start.first, start.second];
        let mut fields = Fields {
            current: start.first,
            text: state.current.1,
            next: Some(start.second),
        };
        let mut following = start.second_text;
        let mut next = start.next;
        let current = loop {
            let capture = builder.emit(self, event, fields)?;
            self.deliver(event, active, Value::Int(i32::from(capture)))?;
            if capture {
                self.call_exact(
                    event,
                    active,
                    link.insert,
                    [Value::ParserList, fields.current.receiver],
                )?;
                if state.list.len() >= MAX_TOKENS {
                    return Err(Error::Budget);
                }
                state.list.push(fields.current.receiver);
            }
            let current = self.store_date_field(event, active, link.current)?;
            if current.1 != following {
                return Err(Bad);
            }
            let Some(item) = fields.next else {
                break current;
            };
            let Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) = self.step(event, active)?
            else {
                return Err(Bad);
            };
            if field != link.next
                || next != (field, item.receiver)
                || active.frame.get(receiver)? != Value::DateParser
            {
                return Err(Bad);
            }
            active.frame.put(dst, item.receiver);
            fields.current = item;
            fields.text = current.1;

            let m = Value::ParserMatcher;
            self.call_exact(event, active, link.end, [m])?;
            let first = state.matcher.span()?.end;
            self.deliver(event, active, Value::Int(first as i32))?;
            self.call_exact(event, active, link.region_end, [m])?;
            let last = state.matcher.region().end;
            self.deliver(event, active, Value::Int(last as i32))?;
            self.call_exact(
                event,
                active,
                link.region,
                [m, Value::Int(first as i32), Value::Int(last as i32)],
            )?;
            state.matcher.set_region(first, last)?;
            self.call_exact(event, active, link.looking_at, [m])?;
            let matched = state
                .matcher
                .prefix(|units| compiled.program.looking_at(units))?;
            self.deliver(event, active, Value::Int(i32::from(matched)))?;
            if matched {
                if selected.len() >= MAX_TOKENS {
                    return Err(Error::Budget);
                }
                self.call_exact(event, active, link.group, [m])?;
                let group = state.matcher.span()?;
                if group.end <= first {
                    return Err(Bad);
                }
                let token = state.matcher.text(group)?;
                following = event.early.as_mut().ok_or(Bad)?.literal(&token)?;
                self.deliver(event, active, following)?;
                let args = [Value::DateParser, following, Value::ParserCalendar];
                self.call_exact(event, active, link.strategy, args)?;
                let new =
                    self.select_token(event, body, app, parser, selected.len() as u8, args)?;
                builder.entered.extend(new.keys());
                selected.push(new);
                fields.next = Some(new);
                self.deliver(event, active, new.receiver)?;
                next = self.store_date_field(event, active, link.next)?;
                if next.1 != new.receiver {
                    return Err(Bad);
                }
            } else {
                next = self.store_date_field(event, active, link.next)?;
                if next.1 != Value::Int(0) {
                    return Err(Bad);
                }
                fields.next = None;
                following = Value::Int(0);
                self.call_exact(event, active, link.region_start, [m])?;
                self.deliver(event, active, Value::Int(first as i32))?;
                self.call_exact(event, active, link.region_end, [m])?;
                self.deliver(event, active, Value::Int(last as i32))?;
                if first != last {
                    return Err(Error::Framework);
                }
            }
            self.call_exact(
                event,
                active,
                link.add_regex,
                [item.receiver, Value::DateParser, state.builder],
            )?;
        };
        self.call_exact(event, active, link.size, [Value::ParserList])?;
        self.deliver(event, active, Value::Int(state.list.len() as i32))?;
        let Op::NewArray(dst, size) = self.step(event, active)? else {
            return Err(Bad);
        };
        if active.frame.get(size)? != Value::Int(state.list.len() as i32) {
            return Err(Bad);
        }
        active.frame.put(dst, Value::ParserArray);
        self.call_exact(
            event,
            active,
            link.to_array,
            [Value::ParserList, Value::ParserArray],
        )?;
        let mut array = Vec::with_capacity(state.list.len());
        for &item in &state.list {
            let Value::ParserStrategy(index) = item else {
                return Err(Bad);
            };
            let field = binding.stores.get(usize::from(index)).ok_or(Bad)?.0;
            if parser
                .class
                .strategies
                .as_ref()
                .and_then(|s| s.member(field))
                != Some(item)
            {
                return Err(Bad);
            }
            array.push(item);
        }
        self.deliver(event, active, Value::ParserArray)?;
        let Op::Startup(StartupOp::Cast { object, interface }) = self.step(event, active)? else {
            return Err(Bad);
        };
        if interface != link.array_ty || active.frame.get(object)? != Value::ParserArray {
            return Err(Bad);
        }
        let member = self.store_date_field(event, active, link.strategies)?;
        if member.1 != Value::ParserArray {
            return Err(Bad);
        }
        self.call_exact(event, active, link.to_string, [state.builder])?;
        let runtime = event.early.as_mut().ok_or(Bad)?;
        let text = String::from_utf16(&builder.units).map_err(|_| Bad)?;
        runtime.append(state.builder, &text)?;
        let raw = runtime.finish_builder(event.plan.early.as_ref().ok_or(Bad)?, state.builder)?;
        if runtime.generated_string(raw)? != text {
            return Err(Bad);
        }
        self.deliver(event, active, raw)?;
        self.call_exact(event, active, binding.compile, [raw])?;
        // Only the grammar whose Java semantics we can preserve is consumed.
        // Leave other expressions suspended at this actual invocation.
        let compiled = match regex::Program::compile(&text) {
            Ok(program) if program.groups == state.list.len() => {
                self.deliver(event, active, Value::ParserCompiled)?;
                let field = self.store_date_field(event, active, link.parse_pattern)?;
                if field.1 != Value::ParserCompiled
                    || !matches!(self.step(event, active)?, Op::Return(None))
                {
                    return Err(Bad);
                }
                Some(CompiledPattern { program, field })
            }
            Ok(_) | Err(Error::Framework) => None,
            Err(e) => return Err(e),
        };
        let output = Output {
            selected,
            entered: builder.entered,
            array: (member.0, array),
            cleared: [next, current],
            units: builder.units.len(),
            request: (binding.compile, raw),
            compiled,
        };
        output.validate(body, state, start)?;
        Ok(output)
    }
}
