//! The formatter requests a parser only after storing its printer. Keep
//! the class's static values private until the initializer really returns.
use super::*;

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

pub(super) struct Parsing {
    request: (u8, u16),
    key: usize,
    fields: BTreeMap<u16, Cell>,
    locale: Locale,
    arguments: [Value; 4],
    compile: (usize, u16),
}
impl Parsing {
    pub(super) fn key(&self) -> usize {
        self.key
    }
    pub(super) fn validate(&self, body: &Inherited, request: (u8, u16)) -> Result<()> {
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
        {
            return Err(Bad);
        }
        for (&field, &value) in &link.defaults {
            let expected = if field == link.imperial {
                Cell::Reference(Value::ParserLocale)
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
            self.compile.1,expression.encode_utf16().count(),link.file,self.compile.0,link.pattern,link.caches,link.stores.len()).map_err(|_|Bad)
    }
}

impl Formatting {
    pub(super) fn begin_parser(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        request: (u8, u16),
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
        let Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }) = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let value = active.frame.get(src)?;
        if value != arguments[0]
            || field != link.imperial
            || fields.insert(field, Cell::Reference(value))
                != Some(Cell::Initial(StaticValue::Null))
        {
            return Err(Bad);
        }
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
        let state = Parsing {
            request,
            key,
            fields,
            locale,
            arguments,
            compile: (id, source),
        };
        state.validate(body, request)?;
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
