//! Execute the first token request using the linked constructor's exact
//! Calendar, source string and already-compiled Pattern. Nothing crosses
//! into another application, Activity or event.
use super::*;
use crate::activity::regex::{Matcher, Span};

#[path = "opening_date_selector.rs"]
mod selector;

pub(super) struct Tokenization {
    pub(super) key: usize,
    builder: Value,
    list: Vec<Value>,
    matcher: Matcher,
    region: Span,
    first: Span,
    current: (u16, Value),
    strategy: (usize, [Value; 3]),
    lookahead: Option<selector::Lookahead>,
}

impl Tokenization {
    pub(super) fn returned(&self) -> bool {
        self.lookahead
            .as_ref()
            .is_some_and(selector::Lookahead::returned)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        core::iter::once(self.key).chain(self.lookahead.iter().flat_map(|s| s.keys()))
    }
    pub(super) fn completed(&self) -> usize {
        self.lookahead.as_ref().map_or(0, |s| s.keys().count())
    }

    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let parser = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = parser.tokenizer.as_ref().ok_or(Bad)?;
        let range = self.region;
        let group = self.first;
        if let Some(state) = &self.lookahead {
            state.validate(body, self)?;
        } else if self.matcher.region() != range || self.matcher.span()? != group {
            return Err(Bad);
        }
        if self.key != link.key(parser.file)
            || self.lookahead.is_some() != parser.selector.is_some()
            || self.current.0 != link.current
            || !matches!(self.current.1, Value::NewString(_))
            || !matches!(self.builder, Value::Instance(_))
            || self.lookahead.is_none() && !self.list.is_empty()
            || range.start != 0
            || group.start != range.start
            || group.end <= group.start
            || group.end > range.end
            || self.strategy
                != (
                    link.strategy,
                    [Value::DateParser, self.current.1, Value::ParserCalendar],
                )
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
        let link = parser.tokenizer.as_ref().ok_or(Bad)?;
        let range = self.region;
        let group = self.first;
        writeln!(out, "APK prologue parser_init entered={}/{} builder={} ctor={} list={} ctor={} matcher={} looking_at={} group={} region={}/{} span={}/{} current={} requested={}/{}",
            parser.file,link.method.id,link.builder,link.builder_init,link.list,link.list_init,
            link.matcher,link.looking_at,link.group,range.start,range.end,group.start,group.end,
            self.current.0,parser.file,self.strategy.0).map_err(|_| Bad)?;
        if let Some(state) = &self.lookahead {
            state.report(body, self, out)?;
        }
        Ok(())
    }
}

impl Formatting {
    pub(super) fn start_tokenizer(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        parser: &Parsing,
    ) -> Result<Tokenization> {
        let binding = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let link = binding.tokenizer.as_ref().ok_or(Bad)?;
        let instance = parser.instance.as_ref().ok_or(Bad)?;
        let compiled = parser.class.compiled.as_ref().ok_or(Bad)?;
        let key = link.key(binding.file);
        let receiver = Value::DateParser;
        let calendar = Value::ParserCalendar;
        let args = [receiver, calendar];
        let mut active = event.enter_linked(body, app, key, &args)?;
        self.entered.push(key);

        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if kind != link.builder {
            return Err(Bad);
        }
        let builder = event.early.as_mut().ok_or(Bad)?.new_builder()?;
        active.frame.put(dst, builder);
        self.call_exact(event, &mut active, link.builder_init, [builder])?;
        event
            .early
            .as_mut()
            .ok_or(Bad)?
            .initialize_builder(event.plan.early.as_ref().ok_or(Bad)?, builder)?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if kind != link.list {
            return Err(Bad);
        }
        active.frame.put(dst, Value::ParserList);
        self.call_exact(event, &mut active, link.list_init, [Value::ParserList])?;
        let list = Vec::new();

        let Op::Startup(StartupOp::ReadStatic {
            dst,
            field,
            opcode: 0x62,
        }) = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if field != binding.pattern
            || parser.class.fields.get(&field) != Some(&Cell::Reference(Value::ParserPattern))
        {
            return Err(Bad);
        }
        active.frame.put(dst, Value::ParserPattern);
        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver: actor,
            field,
        }) = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let (source, input) = instance.fields[0];
        if field != source || active.frame.get(actor)? != receiver || input != self.params[0] {
            return Err(Bad);
        }
        active.frame.put(dst, input);
        self.call_exact(
            event,
            &mut active,
            link.matcher,
            [Value::ParserPattern, input],
        )?;
        let mut matcher = Matcher::new(event.early.as_ref().ok_or(Bad)?.generated_string(input)?)?;
        self.deliver(event, &mut active, Value::ParserMatcher)?;
        self.call_exact(event, &mut active, link.looking_at, [Value::ParserMatcher])?;
        let matched = matcher.prefix(|units| compiled.program.looking_at(units))?;
        self.deliver(event, &mut active, Value::Int(i32::from(matched)))?;
        if !matched {
            // An unmatched first token takes the signed exception path.
            // No valid group or strategy request exists at this point.
            return Err(Error::Framework);
        }
        self.call_exact(event, &mut active, link.group, [Value::ParserMatcher])?;
        let token = matcher.text(matcher.span()?)?;
        let group = event.early.as_mut().ok_or(Bad)?.literal(&token)?;
        self.deliver(event, &mut active, group)?;
        let current = self.store_date_field(event, &mut active, link.current)?;
        if current.1 != group {
            return Err(Bad);
        }
        let args = [receiver, group, calendar];
        self.call_exact(event, &mut active, link.strategy, args)?;
        let mut state = Tokenization {
            key,
            builder,
            list,
            region: matcher.region(),
            first: matcher.span()?,
            matcher,
            current,
            strategy: (link.strategy, args),
            lookahead: None,
        };
        if binding.selector.is_some() {
            state.lookahead =
                Some(self.read_ahead(event, body, app, &mut active, parser, &mut state)?);
        }
        state.validate(body)?;
        Ok(state)
    }
}
