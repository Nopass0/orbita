//! Canonical names in the event-local Android namespace. Its immutable
//! directory and file model has no symlinks, mounts or host path lookup.
//! A strategy entry never by itself publishes a URI or permits an open.
use super::*;

fn canonical(path: &str) -> Result<String> {
    let tail = path.strip_prefix('/').ok_or(Bad)?;
    if path.len() > 1024 || path.contains("//") {
        return Err(Bad);
    }
    let mut out = String::new();
    if !tail.is_empty() {
        for item in tail.split('/') {
            if item == "." {
                continue;
            }
            if matches!(item, "" | "..")
                || !item
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                return Err(Bad);
            }
            out.push('/');
            out.push_str(item);
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    Ok(out)
}

impl State {
    pub(super) fn owns_roots(&self, index: usize, map: &BTreeMap<String, Value>) -> bool {
        self.inserted != 0
            && map.len() == self.inserted
            && !self.fields.values().any(|v| *v == Value::Object(index))
            && self
                .objects
                .iter()
                .any(|o| matches!(o,Object::Strategy(s) if s.root_map()==Some(index)))
            && map
                .iter()
                .all(|(k, &v)| !k.is_empty() && self.file(v).is_ok())
    }

    pub(super) fn checked_strategy(&self, actor: Value) -> Result<()> {
        let authority = &self.attachment.as_ref().ok_or(Bad)?.authority;
        if !matches!(self.objects.get(actor.object()?),Some(Object::Strategy(s)) if s.bound_to(authority))
        {
            return Err(Bad);
        }
        let map = self.root_map(actor)?;
        let Some(Object::Map(entries)) = self.objects.get(map) else {
            return Err(Bad);
        };
        if !self.owns_roots(map, entries) {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn root_map(&self, actor: Value) -> Result<usize> {
        let Some(Object::Strategy(owner)) = self.objects.get(actor.object()?) else {
            return Err(Bad);
        };
        let map = owner.root_map().ok_or(Bad)?;
        if self.fields.values().any(|v| *v == Value::Object(map))
            || !matches!(self.objects.get(map), Some(Object::Map(_)))
        {
            return Err(Bad);
        }
        Ok(map)
    }

    fn canonical_file(&mut self, source: Value) -> Result<Value> {
        if self.built != Some(source) || self.canonical.is_some() {
            return Err(Bad);
        }
        let path = canonical(self.file(source)?)?;
        let value = self.allocate(Object::File(path))?;
        self.canonical = Some(value);
        Ok(value)
    }

    fn insert_root(&mut self, actor: Value, map: Value, key: &str, file: Value) -> Result<()> {
        if key.is_empty()
            || key.len() > 64
            || self.canonical != Some(file)
            || self.built.is_none()
            || self.root_map(actor)? != map.object()?
            || self.inserted >= 32
        {
            return Err(Bad);
        }
        self.file(file)?;
        let Some(Object::Map(items)) = self.objects.get_mut(map.object()?) else {
            return Err(Bad);
        };
        if items.len() != self.inserted || items.contains_key(key) {
            return Err(Bad);
        }
        // The signed method discards HashMap.put's previous value. The
        // validated document additionally excludes duplicate root names.
        items.insert(key.into(), file);
        self.inserted += 1;
        Ok(())
    }

    fn inserted_root(&self, actor: Value, key: &str, file: Value) -> Result<()> {
        let map = self.root_map(actor)?;
        let Some(Object::Map(items)) = self.objects.get(map) else {
            return Err(Bad);
        };
        if items.get(key) != Some(&file)
            || self.canonical != Some(file)
            || !self.owns_roots(map, items)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn root_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let parser = start.parser.as_ref().ok_or(Bad)?;
        let root = parser.root.as_ref().ok_or(Bad)?;
        let method = start
            .process_methods()
            .get(9)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        let base = method.registers.checked_sub(3).ok_or(Bad)?;
        let actor = frame.get(base)?;
        let name = frame.get(base + 1)?;
        let path = frame.get(base + 2)?;
        let a = state.attachment.as_ref().ok_or(Bad)?;
        let key = self
            .provider_xml
            .as_ref()
            .and_then(|d| d.attribute("name"))
            .ok_or(Bad)?;
        if a.miss.is_none()
            || a.miss != a.monitor
            || a.waiting.is_some()
            || state.built.is_none()
            || state.text(start, name)? != key
            || frame.result.is_some() != matches!(op, Op::Result(_))
        {
            return Err(Bad);
        }
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(root.empty) && frame.get(args[0])? == name => {
                frame.result = Some(Value::Int(i32::from(key.is_empty())));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(root.canonical) && frame.get(args[0])? == path => {
                frame.result = Some(state.canonical_file(path)?);
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == parser.root_field
                && frame.get(receiver)? == actor
                && state.canonical == Some(path) =>
            {
                frame.put(dst, Value::Object(state.root_map(actor)?));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(root.put)
                && frame.get(args[1])? == name
                && frame.get(args[2])? == path =>
            {
                state.insert_root(actor, frame.get(args[0])?, key, path)?;
            }
            Op::Return(None) => {
                state.inserted_root(actor, key, path)?;
                state.built = None;
                state.canonical = None;
                return Ok(true);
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
    fn provider_parser_root_canonicalization_is_confined_to_checked_absolute_names() {
        for (raw, result) in [
            ("/", "/"),
            ("/.", "/"),
            ("/storage/sdcard0/.", "/storage/sdcard0"),
            (
                "/data/user/0/app.test/files/logs",
                "/data/user/0/app.test/files/logs",
            ),
            ("/one/./two/./.", "/one/two"),
        ] {
            assert_eq!(canonical(raw).unwrap(), result);
        }
        for raw in [
            "", "one", "//two", "/a//b", "/a/../b", "/../b", "/a/", "/a%2fb", "/a\0b", "/a:b",
            "/a\\b",
        ] {
            assert!(canonical(raw).is_err());
        }
    }
    #[test]
    fn provider_parser_root_only_inserts_a_distinct_canonical_file_into_its_own_map() {
        let mut state = State::default();
        let actor = state
            .allocate(Object::Strategy(parser::Strategy::fixture(1)))
            .unwrap();
        let map = state.allocate(Object::Map(BTreeMap::new())).unwrap();
        let foreign = state.allocate(Object::Map(BTreeMap::new())).unwrap();
        let source = state.allocate(Object::File("/base/.".into())).unwrap();
        assert!(state.canonical_file(source).is_err());
        state.built = Some(source);
        let file = state.canonical_file(source).unwrap();
        assert_ne!(source, file);
        assert_eq!(state.file(file), Ok("/base"));
        assert_eq!(state.file(source), Ok("/base/."));
        assert!(state.canonical_file(source).is_err());
        assert!(state.inserted_root(actor, "media", file).is_err());
        for (owner, target, k, v) in [
            (foreign, map, "media", file),
            (actor, foreign, "media", file),
            (actor, map, "", file),
            (actor, map, "media", source),
        ] {
            assert!(state.insert_root(owner, target, k, v).is_err());
        }
        state.fields.insert(2, map);
        assert!(state.insert_root(actor, map, "media", file).is_err());
        state.fields.clear();
        state.insert_root(actor, map, "media", file).unwrap();
        state.inserted_root(actor, "media", file).unwrap();
        assert!(state.insert_root(actor, map, "media", file).is_err());
        assert!(state.inserted_root(actor, "other", file).is_err());
        assert!(state.inserted_root(actor, "media", source).is_err());
        assert_eq!(state.inserted, 1);
        assert!(
            State::default()
                .inserted_root(actor, "media", file)
                .is_err()
        );
    }
}
