//! The formatter requests a parser only after storing its printer. Keep
//! the class's static values private until the initializer really returns.
use super::*;
#[path = "opening_calendar.rs"]
mod calendar;
#[path = "opening_date_regex.rs"]
mod regex;
#[path = "opening_date_strategies.rs"]
mod strategies;
#[path = "opening_date_match.rs"]
mod tokenizer;

#[derive(PartialEq, Eq)]
struct Locale {
    language: String,
    country: String,
    variant: String,
    calendar: Option<&'static str>,
}

impl Locale {
    fn new(language: &str, country: &str, variant: &str) -> Result<Self> {
        if !(2..=3).contains(&language.len())
            || country.len() != 2
            || !language.bytes().all(|c| c.is_ascii_alphabetic())
            || !country.bytes().all(|c| c.is_ascii_alphabetic())
            || variant.len() > 16
            || !variant.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(Error::Framework);
        }
        let language = language.to_ascii_lowercase();
        let country = country.to_ascii_uppercase();
        // The legacy three-argument locale constructor gives ja_JP_JP
        // the Japanese calendar extension. The variant remains case-sensitive.
        let calendar = match (language.as_str(), country.as_str(), variant) {
            ("ja", "JP", "JP") => Some("japanese"),
            _ => None,
        };
        Ok(Self {
            language,
            country,
            variant: String::from(variant),
            calendar,
        })
    }
}

struct Compiled {
    program: regex::Program,
    caches: Vec<Option<Value>>,
    request: (u8, u16),
}

pub(super) struct Parsing {
    request: (u8, u16),
    key: usize,
    fields: BTreeMap<u16, Cell>,
    locale: Locale,
    arguments: [Value; 4],
    compile: (usize, u16),
    compiled: Option<Compiled>,
    strategies: Option<strategies::Table>,
    instance: Option<calendar::Instance>,
    tokenizer: Option<tokenizer::Tokenization>,
}
impl Parsing {
    pub(super) fn returned(&self) -> bool {
        self.tokenizer
            .as_ref()
            .is_some_and(tokenizer::Tokenization::returned)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        core::iter::once(self.key)
            .chain(self.strategies.iter().flat_map(|s| s.keys()))
            .chain(self.instance.iter().map(|i| i.key))
            .chain(self.tokenizer.iter().flat_map(|t| t.keys()))
    }
    pub(super) fn completed(&self) -> usize {
        self.strategies.as_ref().map_or(0, |s| s.keys().count() + 1)
            + self.tokenizer.as_ref().map_or(0, |t| t.completed())
            + 2 * usize::from(self.returned())
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        request: (u8, u16),
        params: [Value; 2],
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.parsing().ok_or(Bad)?;
        let part = &plan.creation().ok_or(Bad)?.parser;
        let [
            Value::ParserLocale,
            Value::String(a),
            Value::String(b),
            Value::String(c),
        ] = self.arguments
        else {
            return Err(Bad);
        };
        let label = |key| link.labels.get(&key).map(String::as_str).ok_or(Bad);
        if self.request != request
            || request.1 != part.kind
            || self.key != link.key()
            || self.fields.len() != link.defaults.len()
            || self.locale != Locale::new(label(a)?, label(b)?, label(c)?)?
            || self.compile != (link.compile, link.expression)
            || self.strategies.is_some() != (self.compiled.is_some() && link.constructors.is_some())
        {
            return Err(Bad);
        }
        if let Some(state) = &self.compiled
            && (state.caches.len() != 17
                || state.caches.iter().any(Option::is_some)
                || state.program.count() == 0
                || state.program.looking_at(&[]).is_some()
                || !link
                    .stores
                    .first()
                    .is_some_and(|&(_, kind)| kind == state.request.1))
        {
            return Err(Bad);
        }
        if self.instance.is_some() != (self.strategies.is_some() && link.instance.is_some()) {
            return Err(Bad);
        }
        if let Some(state) = &self.instance {
            state.validate(body, params)?;
        }
        if self.tokenizer.is_some() != (self.instance.is_some() && link.tokenizer.is_some()) {
            return Err(Bad);
        }
        if let Some(state) = &self.tokenizer {
            state.validate(body)?;
        }
        if let Some(table) = &self.strategies {
            table.validate(body, &self.fields)?;
        }
        for (&field, &value) in &link.defaults {
            let expected = if field == link.imperial {
                Cell::Reference(Value::ParserLocale)
            } else if field == link.pattern && self.compiled.is_some() {
                Cell::Reference(Value::ParserPattern)
            } else if field == link.caches && self.compiled.is_some() {
                Cell::Reference(Value::ParserCaches)
            } else if let Some(value) = self.strategies.as_ref().and_then(|s| s.member(field)) {
                Cell::Reference(value)
            } else {
                Cell::Initial(value)
            };
            if self.fields.get(&field) != Some(&expected) {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.parsing().ok_or(Bad)?;
        let expression = link.labels.get(&self.compile.1).ok_or(Bad)?;
        writeln!(out,"APK prologue parser entered={}/{} class={} ops={} fields={} locale={} ctor={} parts={},{},{} calendar={} stored={}",
            self.key>>16,self.key&65535,self.request.1,link.ops(),self.fields.len(),link.locale,link.constructor,
            self.locale.language,self.locale.country,self.locale.variant,self.locale.calendar.unwrap_or("default"),link.imperial).map_err(|_|Bad)?;
        writeln!(out,"APK prologue parser_regex label={} length={} requested={}/{} pattern_field={} caches_field={} strategies={}",
            self.compile.1,expression.encode_utf16().count(),link.file,self.compile.0,link.pattern,link.caches,link.stores.len()).map_err(|_|Bad)?;
        if let Some(state) = &self.compiled {
            writeln!(out,"APK prologue parser_pattern returned={}/{} alternatives={} groups={} atoms={} stored={} caches={} size={} requested={}/{}",
                link.file,self.compile.0,state.program.count(), state.program.groups,state.program.atoms,
                link.pattern,link.caches,state.caches.len(),link.file,state.request.1).map_err(|_|Bad)?;
        }
        if let Some(state) = &self.strategies {
            state.report(body, out)?;
        }
        if let Some(state) = &self.instance {
            state.report(body, out)?;
        }
        if let Some(state) = &self.tokenizer {
            state.report(body, out)?;
        }
        Ok(())
    }
}

impl Formatting {
    fn store_parser_value(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        fields: &mut BTreeMap<u16, Cell>,
        expected: (u16, Value),
    ) -> Result<()> {
        let Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }) = self.step(event, active)?
        else {
            return Err(Bad);
        };
        let value = active.frame.get(src)?;
        if (field, value) != expected
            || fields.insert(field, Cell::Reference(value))
                != Some(Cell::Initial(StaticValue::Null))
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn begin_parser(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        request: (u8, u16),
        caller: &mut linked::Active<'_>,
    ) -> Result<Parsing> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.parsing().ok_or(Bad)?;
        if request.1 != plan.creation().ok_or(Bad)?.parser.kind || self.parsing.is_some() {
            return Err(Bad);
        }
        let key = link.key();
        let mut fields: BTreeMap<_, _> = link
            .defaults
            .iter()
            .map(|(&id, &v)| (id, Cell::Initial(v)))
            .collect();
        let mut active = event.enter_linked(body, app, key, &[])?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if kind != link.locale {
            return Err(Bad);
        }
        self.entered.push(key);
        active.frame.put(dst, Value::ParserLocale);
        for _ in 0..2 {
            let Op::Label(dst, id) = self.step(event, &mut active)? else {
                return Err(Bad);
            };
            if !link.labels.contains_key(&id) {
                return Err(Bad);
            }
            active.frame.put(dst, Value::String(id));
        }
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 4,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let arguments = object::arguments::<4>(&active.frame, args)?;
        let [
            Value::ParserLocale,
            Value::String(language),
            Value::String(country),
            Value::String(variant),
        ] = arguments
        else {
            return Err(Bad);
        };
        if id != link.constructor {
            return Err(Bad);
        }
        let label = |key| link.labels.get(&key).map(String::as_str).ok_or(Bad);
        let locale = Locale::new(label(language)?, label(country)?, label(variant)?)?;
        self.store_parser_value(
            event,
            &mut active,
            &mut fields,
            (link.imperial, arguments[0]),
        )?;
        let Op::Label(dst, literal) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        label(literal)?;
        active.frame.put(dst, Value::String(literal));
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let Value::String(source) = active.frame.get(args[0])? else {
            return Err(Bad);
        };
        if (id, source) != (link.compile, link.expression) {
            return Err(Bad);
        }
        let compiled = match regex::Program::compile(label(source)?) {
            Ok(program) => {
                self.deliver(event, &mut active, Value::ParserPattern)?;
                self.store_parser_value(
                    event,
                    &mut active,
                    &mut fields,
                    (link.pattern, Value::ParserPattern),
                )?;
                let Op::NewArray(dst, count) = self.step(event, &mut active)? else {
                    return Err(Bad);
                };
                let Value::Int(n @ 1..=32) = active.frame.get(count)? else {
                    return Err(Bad);
                };
                let caches = vec![None; n as usize];
                active.frame.put(dst, Value::ParserCaches);
                self.store_parser_value(
                    event,
                    &mut active,
                    &mut fields,
                    (link.caches, Value::ParserCaches),
                )?;
                let Op::Startup(StartupOp::Allocate { dst, kind }) =
                    self.step(event, &mut active)?
                else {
                    return Err(Bad);
                };
                Some(Compiled {
                    program,
                    caches,
                    request: (dst, kind),
                })
            }
            // Preserve the exact outstanding call for unsupported syntax.
            Err(Error::Framework) => None,
            Err(error) => return Err(error),
        };
        let strategies = match (&compiled, &link.constructors) {
            (Some(code), Some(_)) => Some(self.build_strategies(
                event,
                body,
                app,
                &mut active,
                &mut fields,
                code.request,
            )?),
            _ => None,
        };
        let mut state = Parsing {
            instance: None,
            tokenizer: None,
            strategies,
            compiled,
            request,
            key,
            fields,
            locale,
            arguments,
            compile: (id, source),
        };
        if state.strategies.is_some() && link.instance.is_some() {
            let (instance, mut ctor) = self.construct_parser(event, body, app, caller, &state)?;
            state.instance = Some(instance);
            if link.tokenizer.is_some() {
                state.tokenizer = Some(self.start_tokenizer(event, body, app, &state)?);
                if state.returned() && !matches!(self.step(event, &mut ctor)?, Op::Return(None)) {
                    return Err(Bad);
                }
            }
        }
        state.validate(body, request, self.params)?;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_part_locale_normalizes_language_and_region_only() {
        let locale = Locale::new("JA", "jp", "JP").unwrap();
        assert_eq!(locale.language, "ja");
        assert_eq!(locale.country, "JP");
        assert_eq!(locale.variant, "JP");
        assert_eq!(locale.calendar, Some("japanese"));
        assert_ne!(
            Locale::new("ja", "JP", "jp").unwrap().calendar,
            locale.calendar
        );
        assert_eq!(Locale::new("en", "US", "").unwrap().calendar, None);
        assert!(Locale::new("ja", "J!", "JP").is_err());
        assert!(Locale::new("j", "JP", "JP").is_err());
        assert!(Locale::new("ja", "JP", "JP\n").is_err());
    }
}
