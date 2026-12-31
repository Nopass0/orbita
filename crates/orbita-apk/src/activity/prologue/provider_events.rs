//! Services reached by native parser code. The cursor belongs to one
//! authenticated document and no File created here denotes an open.
use super::*;

// AOSP android-4.4.4_r2 Environment.UserEnvironment without a configured
// emulated target or EXTERNAL_STORAGE. A lexical name does not imply that
// a volume exists, is mounted or may be accessed through the host.
const DEFAULT_PRIMARY: &str = "/storage/sdcard0";

// The original prologue allowance remains unchanged until the first
// successful loadXmlMetaData. Charge against the same event counter even
// when native code revisits a branch or stops before consuming the XML.
pub(super) fn grant_budget(capacity: &mut usize, fuel: &mut usize, roots: usize) -> Result<()> {
    if *capacity != FUEL || *fuel > FUEL || !(1..=32).contains(&roots) {
        return Err(Error::Budget);
    }
    let additional = (64 + roots * 128).min(STEPS - FUEL);
    *capacity += additional;
    *fuel += additional;
    Ok(())
}

#[derive(Default)]
pub(super) struct Progress {
    next: usize,
    names: usize,
    attrs: usize,
    comparisons: usize,
    external: usize,
}
impl Progress {
    pub(super) fn opened(&self) -> bool {
        self.next != 0
    }
    pub(super) fn report(&self, out: &mut String) -> Result<()> {
        if !self.opened() {
            return Err(Bad);
        }
        write!(
            out,
            "events={} names={} attrs={} equals={} external={}",
            self.next, self.names, self.attrs, self.comparisons, self.external
        )
        .map_err(|_| Bad)
    }
}

impl State {
    fn xml_string(&mut self, value: Option<&str>) -> Result<Value> {
        match value {
            None => Ok(Value::Int(0)),
            Some(s) => self.allocate(Object::XmlText(s.into())),
        }
    }
    pub(super) fn text<'a>(&'a self, start: &'a ProviderStart, value: Value) -> Result<&'a str> {
        match value {
            Value::String(id) => start.text(id),
            Value::Object(n) => match self.objects.get(n) {
                Some(Object::XmlText(s)) => Ok(s),
                _ => Err(Bad),
            },
            _ => Err(Bad),
        }
    }
    fn same_text(&self, start: &ProviderStart, left: Value, right: Value) -> Result<Value> {
        let text = self.text(start, left)?;
        Ok(Value::Int(i32::from(
            right != Value::Int(0) && text == self.text(start, right)?,
        )))
    }
    fn parts(&mut self, size: Value) -> Result<Value> {
        if size != Value::Int(1) {
            return Err(Bad);
        }
        self.allocate(Object::PathParts([None]))
    }
    fn put_part(
        &mut self,
        start: &ProviderStart,
        array: Value,
        index: Value,
        value: Value,
    ) -> Result<()> {
        if index != Value::Int(0) {
            return Err(Bad);
        }
        if value != Value::Int(0) {
            self.text(start, value)?;
        }
        let Some(Object::PathParts([item])) = self.objects.get_mut(array.object()?) else {
            return Err(Bad);
        };
        *item = Some(value);
        Ok(())
    }
    fn require_parts(&self, base: Value, array: Value) -> Result<()> {
        if !matches!(self.objects.get(base.object()?),Some(Object::File(path)) if !path.is_empty())
            || !matches!(
                self.objects.get(array.object()?),
                Some(Object::PathParts([Some(_)]))
            )
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn xml_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let parser = start.parser.as_ref().ok_or(Bad)?;
        let link = parser.xml.as_ref().ok_or(Bad)?;
        let doc = self.provider_xml.as_mut().ok_or(Bad)?;
        match op {
            Op::Label(dst, id) => {
                start.text(id)?;
                frame.put(dst, Value::String(id));
            }
            Op::Startup(StartupOp::ReadStatic {
                dst, opcode: 0x60, ..
            }) => {
                // This DEX member was resolved against Build.VERSION at
                // link time. The SDK value is shared with the primary DEX.
                let value = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                opcode: 0x62,
                field,
            }) => {
                let value = *state.fields.get(&field).ok_or(Bad)?;
                if start.kind(field, true)? != Service::File.owner()
                    || !matches!(state.objects.get(value.object()?), Some(Object::File(_)))
                {
                    return Err(Bad);
                }
                frame.put(dst, value);
            }
            Op::NewArray(dst, src) => {
                let array = state.parts(frame.get(src)?)?;
                frame.put(dst, array);
            }
            Op::PutObject(src, array, index) => {
                state.put_part(start, frame.get(array)?, frame.get(index)?, frame.get(src)?)?;
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let api = parser.bindings.get(&id).ok_or(Error::Framework)?;
                let arg = |i: usize| frame.get(args[i]);
                let value = match (api, argc) {
                    (XmlApi::Next, 1) if id == usize::from(link.next) => {
                        state.require_parser(arg(0)?)?;
                        state.pull.next += 1;
                        Value::Int(doc.advance())
                    }
                    (XmlApi::Name, 1) => {
                        state.require_parser(arg(0)?)?;
                        state.pull.names += 1;
                        state.xml_string(doc.tag())?
                    }
                    (XmlApi::Attribute, 3) if arg(1)? == Value::Int(0) => {
                        state.require_parser(arg(0)?)?;
                        let key = state.text(start, arg(2)?)?;
                        let raw = doc.attribute(key);
                        state.pull.attrs += 1;
                        state.xml_string(raw)?
                    }
                    (XmlApi::Equals, 2) => {
                        state.pull.comparisons += 1;
                        state.same_text(start, arg(0)?, arg(1)?)?
                    }
                    (XmlApi::ExternalStorage, 0) => {
                        state.pull.external += 1;
                        state.allocate(Object::File(DEFAULT_PRIMARY.into()))?
                    }
                    (XmlApi::BuildPath(_), 2) => {
                        state.require_parts(arg(0)?, arg(1)?)?;
                        let Some(builder) = parser.builder.as_ref() else {
                            state.attachment.as_mut().ok_or(Bad)?.waiting =
                                Some(u16::try_from(id).map_err(|_| Bad)?);
                            return Ok(true);
                        };
                        if usize::from(builder.id) != id || state.built.is_some() {
                            return Err(Bad);
                        }
                        self.provider_frame(state, start, 8, &[arg(0)?, arg(1)?])?;
                        let file = state.returned.take().ok_or(Bad)?;
                        state.file(file)?;
                        state.built = Some(file);
                        file
                    }
                    (XmlApi::AddRoot(_), 3) => {
                        let actor = arg(0)?.object()?;
                        if !matches!(state.objects.get(actor),Some(Object::Strategy(s)) if s.ready())
                            || state.built != Some(arg(2)?)
                        {
                            return Err(Bad);
                        }
                        state.file(arg(2)?)?;
                        if arg(1)? != Value::Int(0) {
                            state.text(start, arg(1)?)?;
                        }
                        let Some(root) = parser.root.as_ref() else {
                            state.attachment.as_mut().ok_or(Bad)?.waiting =
                                Some(u16::try_from(id).map_err(|_| Bad)?);
                            return Ok(true);
                        };
                        if usize::from(root.id) != id
                            || state.canonical.is_some()
                            || doc.attribute("name") != Some(state.text(start, arg(1)?)?)
                        {
                            return Err(Bad);
                        }
                        let before = state.inserted;
                        self.provider_frame(state, start, 9, &[arg(0)?, arg(1)?, arg(2)?])?;
                        if state.built.is_some()
                            || state.canonical.is_some()
                            || state.inserted != before + 1
                        {
                            return Err(Bad);
                        }
                        return Ok(false);
                    }
                    (XmlApi::Directory(_), 1) if arg(0)? == Value::Application => {
                        state.attachment.as_mut().ok_or(Bad)?.waiting =
                            Some(u16::try_from(id).map_err(|_| Bad)?);
                        return Ok(true);
                    }
                    _ => return Err(Bad),
                };
                frame.result = Some(value);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_xml_budget_only_extends_one_loaded_document_and_counts_prior_work() {
        for n in 1..=32 {
            let mut capacity = FUEL;
            let mut fuel = 41;
            grant_budget(&mut capacity, &mut fuel, n).unwrap();
            assert!(capacity > FUEL && capacity <= STEPS);
            assert_eq!(capacity - fuel, FUEL - 41);
            let before = (capacity, fuel);
            assert_eq!(
                grant_budget(&mut capacity, &mut fuel, n),
                Err(Error::Budget)
            );
            assert_eq!((capacity, fuel), before);
        }
        for (n, mut fuel) in [(0, 1), (33, 2), (usize::MAX, 2), (1, FUEL + 1)] {
            let mut capacity = FUEL;
            assert_eq!(
                grant_budget(&mut capacity, &mut fuel, n),
                Err(Error::Budget)
            );
            assert_eq!(capacity, FUEL);
        }
    }

    #[test]
    fn provider_xml_text_equals_by_content_and_null_is_not_the_empty_string() {
        let start = ProviderStart::test_bindings();
        let mut state = State::default();
        let text = state.xml_string(Some("entry")).unwrap();
        let empty = state.xml_string(Some("")).unwrap();
        let null = state.xml_string(None).unwrap();
        assert_eq!(null, Value::Int(0));
        assert_ne!(text, Value::String(1));
        assert_eq!(
            state.same_text(&start, text, Value::String(1)),
            Ok(Value::Int(1))
        );
        assert_eq!(state.same_text(&start, empty, null), Ok(Value::Int(0)));
        assert_eq!(
            state.same_text(&start, Value::String(0), text),
            Ok(Value::Int(0))
        );
        for other in [
            null,
            Value::Application,
            Value::String(19),
            Value::Object(10),
        ] {
            assert!(state.same_text(&start, other, text).is_err());
        }
    }

    #[test]
    fn provider_xml_one_string_array_requires_a_typed_element_and_file() {
        let start = ProviderStart::test_bindings();
        let mut state = State::default();
        for n in [0, -1, 2, i32::MAX] {
            assert!(state.parts(Value::Int(n)).is_err());
        }
        let text = state.xml_string(Some(".")).unwrap();
        let path = state
            .allocate(Object::File(DEFAULT_PRIMARY.into()))
            .unwrap();
        let array = state.parts(Value::Int(1)).unwrap();
        assert!(state.require_parts(path, array).is_err());
        for (a, i, v) in [
            (path, 0, text),
            (array, 1, text),
            (array, -1, text),
            (array, 0, path),
            (array, 0, Value::Int(2)),
        ] {
            assert!(state.put_part(&start, a, Value::Int(i), v).is_err());
        }
        assert!(state.require_parts(path, array).is_err());
        state.put_part(&start, array, Value::Int(0), text).unwrap();
        state.require_parts(path, array).unwrap();
        assert!(state.require_parts(text, array).is_err());
        assert!(State::default().require_parts(path, array).is_err());
    }
}
