//! Keep one reference across the accessor, typed result, erased bridge,
//! removal from the active set and insertion into the initializer cache.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(in super::super) enum Passed {
    #[default]
    Empty,
    Loaded,
    Accessor,
    Typed,
    Bridge,
    Removed,
    Inserted,
}
#[derive(Default)]
pub(in super::super) struct Publication {
    object: Option<Value>,
    phase: Passed,
}
impl Publication {
    pub(in super::super) fn begin(&mut self, owner: Value) -> Result<()> {
        if self.phase != Passed::Empty
            || self.object.is_some()
            || !matches!(owner, Value::Object(_))
        {
            return Err(Bad);
        }
        self.object = Some(owner);
        self.phase = Passed::Loaded;
        Ok(())
    }
    // Unlike the lifecycle singleton, this result comes directly
    // from the typed initializer. It still has to cross its bridge.
    pub(in super::super) fn typed_boolean(&mut self, object: Value) -> Result<()> {
        if self.phase != Passed::Empty
            || self.object.is_some()
            || ![reflection::boolean(true), reflection::boolean(false)].contains(&object)
        {
            return Err(Bad);
        }
        self.object = Some(object);
        self.phase = Passed::Typed;
        Ok(())
    }
    pub(in super::super) fn value(&self, required: Passed) -> Result<Value> {
        if self.phase != required {
            return Err(Bad);
        }
        self.object.ok_or(Bad)
    }
    pub(in super::super) fn returned(&mut self, value: Value, source: Passed) -> Result<()> {
        if self.value(source)? != value {
            return Err(Bad);
        }
        self.phase = match source {
            Passed::Loaded => Passed::Accessor,
            Passed::Accessor => Passed::Typed,
            Passed::Typed => Passed::Bridge,
            _ => return Err(Bad),
        };
        Ok(())
    }
    fn remove(&mut self, visiting: &mut BTreeSet<usize>, current: usize, key: Value) -> Result<()> {
        self.value(Passed::Bridge)?;
        if token(current)? != key || !visiting.remove(&current) {
            return Err(Bad);
        }
        self.phase = Passed::Removed;
        Ok(())
    }
    fn insert(
        &mut self,
        resolved: &mut BTreeMap<usize, Value>,
        current: usize,
        key: Value,
        object: Value,
    ) -> Result<()> {
        if self.value(Passed::Removed)? != object
            || token(current)? != key
            || resolved.contains_key(&current)
        {
            return Err(Bad);
        }
        resolved.insert(current, object);
        self.phase = Passed::Inserted;
        Ok(())
    }
    pub(in super::super) fn confirm(
        &self,
        resolved: &BTreeMap<usize, Value>,
        current: usize,
    ) -> Result<Value> {
        let value = self.value(Passed::Inserted)?;
        if resolved.get(&current) != Some(&value) {
            return Err(Bad);
        }
        Ok(value)
    }
}

impl Receiver {
    pub(in super::super) fn inserted(&self) -> bool {
        self.publication.phase == Passed::Inserted
    }
    pub(super) fn publishing(&self) -> bool {
        matches!(
            self.publication.phase,
            Passed::Bridge | Passed::Removed | Passed::Inserted
        )
    }
}

impl Runtime {
    pub(super) fn publish_service(
        &mut self,
        link: &Discovery,
        op: Op,
        frame: &mut Frame,
        current: usize,
    ) -> Result<bool> {
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let init = trace
            .bundle
            .as_ref()
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let launch = &init.launch;
        self.probe.receiver.check(current, Phase::Returned)?;
        let result = &mut self.probe.receiver.publication;
        let visiting = self.bundle.visiting.as_mut().ok_or(Bad)?;
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(launch.remove) && frame.get(args[0])? == VISITING => {
                result.remove(visiting, current, frame.get(args[1])?)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == link.collections[1].2
                && frame.get(receiver)? == HELPER
                && !visiting.contains(&current) =>
            {
                result.value(Passed::Removed)?;
                frame.put(dst, self.helper.read(field)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(launch.put)
                && frame.get(args[0])? == MAP
                && !visiting.contains(&current) =>
            {
                result.insert(
                    self.helper.resolved.as_mut().ok_or(Bad)?,
                    current,
                    frame.get(args[1])?,
                    frame.get(args[2])?,
                )?;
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
    fn provider_initialization_boxed_result_must_cross_the_erased_return() {
        let mut pass = Publication::default();
        let value = reflection::boolean(true);
        assert!(pass.typed_boolean(Value::Int(1)).is_err());
        pass.typed_boolean(value).unwrap();
        let mut visiting = BTreeSet::from([0]);
        assert!(pass.remove(&mut visiting, 0, token(0).unwrap()).is_err());
        assert!(
            pass.returned(reflection::boolean(false), Passed::Typed)
                .is_err()
        );
        pass.returned(value, Passed::Typed).unwrap();
        pass.remove(&mut visiting, 0, token(0).unwrap()).unwrap();
        let mut resolved = BTreeMap::new();
        pass.insert(&mut resolved, 0, token(0).unwrap(), value)
            .unwrap();
        assert_eq!(pass.confirm(&resolved, 0), Ok(value));
    }

    #[test]
    fn provider_initialization_exact_owner_crosses_both_returns_before_publication() {
        let mut pass = Publication::default();
        let owner = Value::Object(15);
        let other = Value::Object(14);
        assert!(pass.begin(Value::Int(0)).is_err());
        pass.begin(owner).unwrap();
        assert!(pass.begin(owner).is_err());
        let key = token(1).unwrap();
        let mut visiting = BTreeSet::from([0, 1]);
        let mut resolved = BTreeMap::new();
        for source in [Passed::Loaded, Passed::Accessor, Passed::Typed] {
            assert!(pass.remove(&mut visiting, 1, key).is_err());
            assert!(pass.returned(other, source).is_err());
            pass.returned(owner, source).unwrap();
            assert!(pass.returned(owner, source).is_err());
        }
        assert!(pass.insert(&mut resolved, 1, key, owner).is_err());
        assert!(pass.remove(&mut visiting, 0, key).is_err());
        pass.remove(&mut visiting, 1, key).unwrap();
        assert_eq!(visiting, BTreeSet::from([0]));
        assert!(pass.remove(&mut visiting, 1, key).is_err());
        assert!(pass.insert(&mut resolved, 0, key, owner).is_err());
        assert!(pass.insert(&mut resolved, 1, key, other).is_err());
        assert!(resolved.is_empty());
        resolved.insert(1, other);
        assert!(pass.insert(&mut resolved, 1, key, owner).is_err());
        assert_eq!(resolved.remove(&1), Some(other));
        pass.insert(&mut resolved, 1, key, owner).unwrap();
        assert_eq!(pass.confirm(&resolved, 1), Ok(owner));
        assert!(pass.insert(&mut resolved, 1, key, owner).is_err());
        resolved.insert(1, other);
        assert!(pass.confirm(&resolved, 1).is_err());
    }
}
