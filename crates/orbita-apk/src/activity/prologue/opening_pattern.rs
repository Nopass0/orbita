//! Native DateFormatSymbols for the explicitly supplied Locale.US.
//! Each getter returns a distinct event-owned array. Names are immutable
//! strings and a caller's array edits cannot affect another object.
use super::*;

#[path = "opening_token.rs"]
mod token;

type Words = Vec<&'static str>;

fn names(language: &str, country: &str, index: usize) -> Result<Words> {
    if (language, country) != ("en", "US") {
        return Err(Error::Framework);
    }
    let values: &'static [&'static str] = match index {
        0 => &["BC", "AD"],
        1 => &[
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
            "",
        ],
        2 => &[
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "",
        ],
        3 => &[
            "",
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ],
        4 => &["", "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        5 => &["AM", "PM"],
        _ => return Err(Bad),
    };
    Ok(values.to_vec())
}

pub(super) struct Parsed {
    symbols: (u16, usize, Value),
    list: (u16, usize, Vec<Value>),
    arrays: Vec<Words>,
    length: i32,
    offsets: Vec<i32>,
    arguments: [Value; 3],
    token: usize,
    input: Vec<u16>,
    selected: Vec<token::Selection>,
    prior_months: BTreeMap<u16, token::Month>,
    returned: Option<Value>,
}
impl Parsed {
    pub(super) fn returned(&self) -> Option<Value> {
        self.returned
    }
    pub(super) fn list(&self) -> &[Value] {
        &self.list.2
    }
    pub(super) fn rule(&self, index: usize) -> Result<(u16, Value)> {
        let (class, receiver) = self.selected.get(index).ok_or(Bad)?.rule()?;
        if self.list().get(index) != Some(&receiver) {
            return Err(Bad);
        }
        Ok((class, receiver))
    }
    pub(super) fn text(&self, index: usize, field: u16) -> Result<(Value, i32)> {
        self.selected.get(index).ok_or(Bad)?.text(field)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.selected.iter().flat_map(|s| s.keys())
    }
    pub(super) fn completed(&self) -> usize {
        self.keys().count() + usize::from(self.returned.is_some())
    }
    pub(super) fn validate(&self, body: &Inherited, params: [Value; 2]) -> Result<()> {
        let link = body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.pattern())
            .ok_or(Bad)?;
        if self.symbols != (link.symbols, link.symbols_init, params[1])
            || self.list.0 != link.list
            || self.list.1 != link.list_init
            || self.list.2.len()
                != self
                    .selected
                    .iter()
                    .filter(|s| s.receiver().is_some())
                    .count()
            || self
                .returned
                .is_some_and(|v| v != Value::RuleList || self.list.2.len() != self.selected.len())
            || self.length as usize != self.input.len()
            || self.arrays.len() != link.getters.len()
            || self.arrays.iter().any(|a| a.is_empty())
            || self.length <= 0
            || self.selected.is_empty() != link.scanner.is_none()
            || self.offsets != [self.selected.last().map_or(0, token::Selection::index)]
            || self.token != link.token
            || self.arguments != [Value::DatePrinter, params[0], Value::DateOffset]
        {
            return Err(Bad);
        }
        for (slot, selection) in self.selected.iter().enumerate() {
            selection.validate(body, self, slot)?;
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
        writeln!(out,"APK prologue pattern entered={}/{} units={} ops={} switch={} symbols={} ctor={} list={} ctor={}",
            link.file,link.method.id,link.codes,link.operations(),link.cases,self.symbols.0,self.symbols.1,self.list.0,self.list.1).map_err(|_|Bad)?;
        let [a, b, c, d, e, f] = self.arrays.as_slice() else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue pattern_symbols arrays={},{},{},{},{},{} length={} index={} {}={}/{} select={} add={}",
            a.len(),b.len(),c.len(),d.len(),e.len(),f.len(),self.length,self.offsets[0],
            if self.selected.is_empty(){"waiting"}else{"invoked"},link.file,self.token,link.number,link.add).map_err(|_|Bad)?;
        for selection in &self.selected {
            selection.report(body, out)?;
        }
        writeln!(
            out,
            "APK prologue pattern_rules tokens={} added={} returned={}",
            self.selected.len(),
            self.list.2.len(),
            self.returned.is_some()
        )
        .map_err(|_| Bad)?;
        Ok(())
    }
}

impl Formatting {
    fn printer_field(
        &self,
        active: &mut linked::Active<'_>,
        op: Op,
        expected: u16,
    ) -> Result<Value> {
        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }) = op
        else {
            return Err(Bad);
        };
        if field != expected || active.frame.get(receiver)? != Value::DatePrinter {
            return Err(Bad);
        }
        let value = self.printer.as_ref().ok_or(Bad)?.member(field)?;
        active.frame.put(dst, value);
        Ok(value)
    }

    pub(super) fn deliver(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        value: Value,
    ) -> Result<()> {
        active.frame.result = Some(value);
        let Op::Result(dst) = self.step(event, active)? else {
            return Err(Bad);
        };
        let result = active.frame.result.take().ok_or(Bad)?;
        active.frame.put(dst, result);
        Ok(())
    }

    pub(super) fn read_pattern(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        previous: Option<&Parsed>,
    ) -> Result<Parsed> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.pattern().ok_or(Bad)?;
        let fields = plan.printing().ok_or(Bad)?.fields;
        let (method, receiver) = self.printer.as_ref().ok_or(Bad)?.parse_request();
        if method != usize::from(link.method.id) || receiver != Value::DatePrinter {
            return Err(Bad);
        }
        let mut active = event.enter_linked(body, app, link.key(), &[receiver])?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        self.entered.push(link.key());
        if kind != link.symbols {
            return Err(Bad);
        }
        active.frame.put(dst, Value::DateSymbols);
        let op = self.step(event, &mut active)?;
        let locale = self.printer_field(&mut active, op, fields[2])?;
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 2,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if id != link.symbols_init
            || object::arguments::<2>(&active.frame, args)? != [Value::DateSymbols, locale]
        {
            return Err(Bad);
        }
        let (language, country) = event.early.as_ref().ok_or(Bad)?.locale_parts(locale)?;
        let symbols = (kind, id, locale);
        let Op::Startup(StartupOp::Allocate { dst, kind }) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if kind != link.list {
            return Err(Bad);
        }
        active.frame.put(dst, Value::RuleList);
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if id != link.list_init || active.frame.get(args[0])? != Value::RuleList {
            return Err(Bad);
        }
        let list = (kind, id, Vec::new());
        let mut arrays = Vec::with_capacity(link.getters.len());
        for (index, &getter) in link.getters.iter().enumerate() {
            let Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 1,
            } = self.step(event, &mut active)?
            else {
                return Err(Bad);
            };
            if getter != id || active.frame.get(args[0])? != Value::DateSymbols {
                return Err(Bad);
            }
            arrays.push(names(language, country, index)?);
            self.deliver(event, &mut active, Value::DateWords(index as u8))?;
        }
        let op = self.step(event, &mut active)?;
        let pattern = self.printer_field(&mut active, op, fields[0])?;
        let Op::Invoke {
            target: Call::Local(id),
            args,
            argc: 1,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        if id != link.length || active.frame.get(args[0])? != pattern {
            return Err(Bad);
        }
        let text = event.early.as_ref().ok_or(Bad)?.generated_string(pattern)?;
        let input: Vec<_> = text.encode_utf16().collect();
        let length = i32::try_from(input.len()).map_err(|_| Bad)?;
        self.deliver(event, &mut active, Value::Int(length))?;
        let Op::NewIntArray(dst, count) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        let Value::Int(size) = active.frame.get(count)? else {
            return Err(Bad);
        };
        if size != 1 {
            return Err(Bad);
        }
        let mut offsets = vec![0; size as usize];
        active.frame.put(dst, Value::DateOffset);
        let Op::PutArrayInt(src, array, index) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        let Value::Int(value) = active.frame.get(src)? else {
            return Err(Bad);
        };
        let Value::Int(index) = active.frame.get(index)? else {
            return Err(Bad);
        };
        if active.frame.get(array)? != Value::DateOffset {
            return Err(Bad);
        }
        *offsets
            .get_mut(usize::try_from(index).map_err(|_| Bad)?)
            .ok_or(Bad)? = value;
        let op = self.step(event, &mut active)?;
        if self.printer_field(&mut active, op, fields[0])? != pattern {
            return Err(Bad);
        }
        let Op::Invoke {
            target: Call::Local(token),
            args,
            argc: 3,
        } = self.step(event, &mut active)?
        else {
            return Err(Bad);
        };
        let arguments = object::arguments::<3>(&active.frame, args)?;
        let mut prior_months = BTreeMap::new();
        if let Some(old) = previous {
            for &field in &link.months {
                if let Some(existing) = old
                    .prior_months
                    .get(&field)
                    .or_else(|| old.selected.iter().find_map(|t| t.month(field)))
                {
                    prior_months.insert(field, existing.inherited());
                }
            }
        }
        let mut parsed = Parsed {
            symbols,
            list,
            arrays,
            length,
            offsets,
            arguments,
            token,
            input,
            selected: Vec::new(),
            prior_months,
            returned: None,
        };
        if link.scanner.is_some() {
            self.collect_rules(event, body, app, &mut parsed, &mut active)?;
        }
        parsed.validate(body, self.params)?;
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn symbols_are_locale_scoped_and_each_getter_owns_its_array() {
        let mut months = names("en", "US", 1).unwrap();
        assert_eq!(months.len(), 13);
        assert_eq!(months[0], "January");
        assert_eq!(months[11], "December");
        assert_eq!(months[12], "");
        months.swap(0, 11);
        assert_eq!(names("en", "US", 1).unwrap()[0], "January");
        assert_eq!(names("en", "US", 2).unwrap()[1], "Feb");
        assert_eq!(names("en", "US", 3).unwrap()[1], "Sunday");
        assert_eq!(names("en", "US", 4).unwrap()[7], "Sat");
        assert_eq!(names("en", "US", 5).unwrap(), ["AM", "PM"]);
        assert!(names("en", "GB", 1).is_err());
        assert!(names("fr", "US", 1).is_err());
        assert!(names("en", "US", 6).is_err());
    }
}
