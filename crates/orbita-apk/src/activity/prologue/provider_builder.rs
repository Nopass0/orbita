//! File(File,String) joins a lexical Android name. Canonical resolution,
//! access to a filesystem and publishing a URI are distinct operations.
use super::*;

fn joined(parent: &str, child: &str) -> Result<String> {
    if !parent.starts_with('/')
        || parent.contains("//")
        || parent.contains('\0')
        || child.contains('\0')
        || child.contains("//")
        || child.is_empty()
        || parent.split('/').chain(child.split('/')).any(|c| c == "..")
        || parent.len() > 1024
        || child.len() > 256
    {
        return Err(Bad);
    }
    // Android's Unix path handling appends even a child beginning
    // with slash. Do not let the host's Path::join choose a new root.
    let mut out = String::from(parent.trim_end_matches('/'));
    let suffix = child.trim_matches('/');
    if !suffix.is_empty() || out.is_empty() {
        out.push('/');
    }
    out.push_str(suffix);
    if out.len() > 1024 {
        return Err(Error::Budget);
    }
    Ok(out)
}

impl State {
    pub(super) fn file(&self, value: Value) -> Result<&str> {
        let Some(Object::File(path)) = self.objects.get(value.object()?) else {
            return Err(Bad);
        };
        if path.is_empty() {
            return Err(Bad);
        }
        Ok(path)
    }

    fn child(
        &mut self,
        start: &ProviderStart,
        new: Value,
        parent: Value,
        name: Value,
    ) -> Result<()> {
        let path = joined(self.file(parent)?, self.text(start, name)?)?;
        let object = self.objects.get_mut(new.object()?).ok_or(Bad)?;
        if !matches!(object, Object::New(Service::File)) {
            return Err(Bad);
        }
        *object = Object::File(path);
        Ok(())
    }

    pub(super) fn path_parts(&self, value: Value) -> Result<&[Option<Value>]> {
        let Some(Object::PathParts(items)) = self.objects.get(value.object()?) else {
            return Err(Bad);
        };
        Ok(items)
    }

    pub(super) fn builder_service(
        &mut self,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let plan = start
            .parser
            .as_ref()
            .and_then(|p| p.builder.as_ref())
            .ok_or(Bad)?;
        if frame.result.is_some() || self.returned.is_some() || self.built.is_some() {
            return Err(Bad);
        }
        match op {
            Op::ArrayLength(dst, src) => {
                let n = self.path_parts(frame.get(src)?)?.len();
                frame.put(dst, Value::Int(i32::try_from(n).map_err(|_| Bad)?));
            }
            Op::GetObject(dst, array, index) => {
                let at = usize::try_from(frame.get(index)?.int()?).map_err(|_| Bad)?;
                let value = self
                    .path_parts(frame.get(array)?)?
                    .get(at)
                    .copied()
                    .flatten()
                    .ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) if kind == plan.ty => {
                frame.put(dst, self.allocate(Object::New(Service::File))?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(plan.init) => {
                self.child(
                    start,
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                    frame.get(args[2])?,
                )?;
            }
            Op::Return(Some(src)) => {
                let value = frame.get(src)?;
                self.file(value)?;
                self.returned = Some(value);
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
    fn provider_parser_builder_appends_relative_to_the_parent_without_canonicalizing() {
        for (parent, child, expected) in [
            ("/", "/storage/", "/storage"),
            ("/data/local/files", "/logs/", "/data/local/files/logs"),
            ("/storage/sdcard0", ".", "/storage/sdcard0/."),
            ("/one/", "two/three", "/one/two/three"),
        ] {
            assert_eq!(joined(parent, child).unwrap(), expected);
        }
        for (parent, child) in [
            ("", "path"),
            ("relative", "path"),
            ("/", "../escape"),
            ("/", "a/../b"),
            ("/a", "b\0c"),
            ("/a", "//b"),
            ("/a/../b", "path"),
            ("/a", ""),
        ] {
            assert!(joined(parent, child).is_err());
        }
        assert!(joined(&alloc::format!("/{}", "x".repeat(1023)), "a").is_err());
        assert!(joined("/a", &"x".repeat(257)).is_err());
    }

    #[test]
    fn provider_parser_builder_constructs_a_distinct_immutable_file_and_rejects_wrong_handles() {
        let start = ProviderStart::test_bindings();
        let mut state = State::default();
        let old = state.allocate(Object::File("/one".into())).unwrap();
        let new = state.allocate(Object::New(Service::File)).unwrap();
        let array = state
            .allocate(Object::PathParts([Some(Value::String(1))]))
            .unwrap();
        let child = state.path_parts(array).unwrap()[0].unwrap();
        assert!(state.file(new).is_err());
        assert!(state.path_parts(old).is_err());
        assert!(state.child(&start, new, new, child).is_err());
        assert!(state.child(&start, new, old, array).is_err());
        assert!(state.child(&start, array, old, child).is_err());
        state.child(&start, new, old, child).unwrap();
        assert_eq!(state.file(old).unwrap(), "/one");
        assert_eq!(state.file(new).unwrap(), "/one/entry");
        assert!(state.child(&start, new, old, child).is_err());
        assert!(State::default().file(new).is_err());
    }
}
