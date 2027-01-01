//! Reenter the published singleton through its actual static accessor.
//! Discovery must be queried in the same event with the class identity
//! obtained by Object.getClass on the just constructed instance.
use super::*;
use bundle::token;

const FAILURE: Value = Value::Object(usize::MAX - 144);
const MESSAGE: Value = Value::Object(usize::MAX - 145);

#[derive(Default)]
pub(super) struct Eager {
    identity: Option<(usize, Value)>,
    requested: bool,
    helper: Option<Value>,
    class: Option<Value>,
    querying: bool,
    answer: Option<bool>,
    result: Option<Value>,
    checking: bool,
    exception: Option<Option<String>>,
}
impl Eager {
    pub(super) fn start(&mut self, index: usize, receiver: Value) -> Result<()> {
        if self.identity.is_some() || index >= 16 || !matches!(receiver, Value::Object(_)) {
            return Err(Bad);
        }
        self.identity = Some((index, receiver));
        Ok(())
    }
    fn request(&mut self, context: Value) -> Result<()> {
        if self.identity.is_none() || self.requested || context != Value::Application {
            return Err(Bad);
        }
        self.requested = true;
        Ok(())
    }
    pub(super) fn borrowing(&self) -> bool {
        self.requested && self.helper.is_none()
    }
    fn accept(&mut self, helper: Value) -> Result<()> {
        if !self.borrowing() || helper != HELPER {
            return Err(Bad);
        }
        self.helper = Some(helper);
        Ok(())
    }
    fn class_of(&mut self, object: Value) -> Result<Value> {
        let (index, receiver) = self.identity.ok_or(Bad)?;
        if object != receiver || self.helper != Some(HELPER) || self.class.is_some() {
            return Err(Bad);
        }
        let value = token(index)?;
        self.class = Some(value);
        Ok(value)
    }
    fn query(&mut self, object: Value, class: Value) -> Result<()> {
        if self.querying || self.helper != Some(object) || self.class != Some(class) {
            return Err(Bad);
        }
        self.querying = true;
        Ok(())
    }
    fn contains(
        &mut self,
        collection: Value,
        class: Value,
        set: &BTreeSet<usize>,
    ) -> Result<Value> {
        let index = self.identity.ok_or(Bad)?.0;
        if !self.querying || collection != SET || self.class != Some(class) || self.answer.is_some()
        {
            return Err(Bad);
        }
        let present = set.contains(&index);
        self.answer = Some(present);
        Ok(Value::Int(i32::from(present)))
    }
    fn complete(&mut self, value: Value) -> Result<()> {
        if !self.querying
            || self.checking
            || value != Value::Int(i32::from(self.answer.ok_or(Bad)?))
        {
            return Err(Bad);
        }
        self.result = Some(value);
        self.checking = true;
        Ok(())
    }
    pub(super) fn ready(&self, current: usize) -> Result<()> {
        if self.identity.ok_or(Bad)?.0 != current
            || self.class != Some(token(current)?)
            || self.answer != Some(true)
            || !self.checking
            || self.result.is_some()
            || self.exception.is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn eager_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let binding = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let e = &mut r.probe.eager;
        let step = slot.checked_sub(binding.slot).ok_or(Bad)?;
        match (step, op) {
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.factory) && binding.factory == link.factory => {
                let context = frame.get(args[0])?;
                e.request(context)?;
                self.provider_frame(state, start, link.slot + 3, &[context])?;
                let r = state.discovery.as_mut().ok_or(Bad)?;
                let value = r.helper.take_result()?;
                r.probe.eager.accept(value)?;
                frame.result = Some(value);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.class_of) => {
                frame.result = Some(e.class_of(frame.get(args[0])?)?);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(binding.check) => {
                let helper = frame.get(args[0])?;
                let class = frame.get(args[1])?;
                e.query(helper, class)?;
                self.provider_frame(state, start, link.slot + slot + 1, &[helper, class])?;
                let r = state.discovery.as_mut().ok_or(Bad)?;
                frame.result = Some(r.probe.eager.result.take().ok_or(Bad)?);
            }
            (
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == link.collections[0].2 && frame.get(receiver)? == HELPER && e.querying => {
                frame.put(dst, r.helper.read(field)?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(init.launch.contains) => {
                frame.result = Some(e.contains(
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                    r.helper.discovered.as_ref().ok_or(Bad)?,
                )?);
            }
            (0 | 1, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (1, Op::Return(Some(src))) => {
                e.complete(frame.get(src)?)?;
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.dispatch)
                && frame.get(args[0])? == Value::Application =>
            {
                e.ready(current)?;
                if binding.hooks.is_some() {
                    self.provider_frame(state, start, link.slot + binding.slot + 2, &[])?;
                    self.provider_frame(
                        state,
                        start,
                        link.slot + binding.slot + 3,
                        &[Value::Application],
                    )?;
                    return Ok(false);
                }
                r.waiting = Some(binding.dispatch);
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if binding
                .hooks
                .as_ref()
                .is_some_and(|h| usize::from(h.next) == id)
                && frame.get(args[0])? == Value::Application =>
            {
                let hooks = binding.hooks.as_ref().ok_or(Bad)?;
                e.ready(current)?;
                r.probe
                    .hooks
                    .completed(r.uid, hooks.callback, hooks.events)?;
                if let Some(objects) = binding.objects.as_ref() {
                    let id = *objects.ids.first().ok_or(Bad)?;
                    r.probe.heap.begin(id, &objects.constants)?;
                    self.provider_frame(state, start, link.slot + objects.slot, &[])?;
                    let heap = &state.discovery.as_ref().ok_or(Bad)?.probe.heap;
                    heap.verify(id, objects.owner, objects.singleton, &objects.labels, None)?;
                }
                if let Some(action) = &binding.activation {
                    if action.entry != hooks.next {
                        return Err(Bad);
                    }
                    self.provider_frame(
                        state,
                        start,
                        link.slot + action.slot,
                        &[Value::Application],
                    )?;
                    return Ok(state.discovery.as_ref().ok_or(Bad)?.waiting.is_some());
                }
                state.discovery.as_mut().ok_or(Bad)?.waiting = Some(hooks.next);
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if binding
                .activation
                .as_ref()
                .is_some_and(|a| id == a.getter as usize) =>
            {
                let action = binding.activation.as_ref().ok_or(Bad)?;
                let reg = action.registration.as_ref().ok_or(Bad)?;
                r.probe
                    .activation
                    .completed(action.listener_type, reg.field)?;
                r.probe
                    .hooks
                    .verify_second(r.uid, action.listener_type, reg.events)?;
                if r.probe.activation.getter.replace(action.getter).is_some() {
                    return Err(Bad);
                }
                if let Some(slot) = action.getter_slot {
                    self.provider_frame(state, start, link.slot + slot, &[])?;
                    let r = state.discovery.as_ref().ok_or(Bad)?;
                    frame.result = Some(
                        r.probe
                            .receiver
                            .publication
                            .value(delegates::Passed::Accessor)?,
                    );
                } else {
                    r.waiting = Some(action.getter);
                    return Ok(true);
                }
            }
            (0, Op::Return(Some(src))) => {
                e.ready(current)?;
                r.probe
                    .receiver
                    .publication
                    .returned(frame.get(src)?, delegates::Passed::Accessor)?;
                return Ok(true);
            }
            (0, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == binding.error
                    && e.answer == Some(false)
                    && e.checking
                    && e.exception.is_none() =>
            {
                e.exception = Some(None);
                frame.put(dst, FAILURE);
            }
            (0, Op::Label(dst, 0)) if e.exception == Some(None) => frame.put(dst, MESSAGE),
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(binding.cause)
                && frame.get(args[0])? == FAILURE
                && frame.get(args[1])? == MESSAGE
                && e.exception == Some(None) =>
            {
                e.exception = Some(Some(binding.message.clone()));
            }
            (0, Op::Startup(StartupOp::Throw(src, _)))
                if frame.get(src)? == FAILURE && matches!(e.exception, Some(Some(_))) =>
            {
                return Err(Error::Framework);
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
    fn provider_initialization_eager_uses_the_same_instance_and_returned_class() {
        let mut e = Eager::default();
        let object = Value::Object(13);
        assert!(e.request(Value::Application).is_err());
        e.start(2, object).unwrap();
        assert!(e.start(2, object).is_err());
        assert!(e.request(Value::BaseContext).is_err());
        e.request(Value::Application).unwrap();
        assert!(e.borrowing());
        assert!(e.accept(LOCK).is_err());
        e.accept(HELPER).unwrap();
        assert!(!e.borrowing());
        assert!(e.class_of(HELPER).is_err());
        let class = e.class_of(object).unwrap();
        assert_eq!(class, token(2).unwrap());
        assert!(e.query(HELPER, token(0).unwrap()).is_err());
        e.query(HELPER, class).unwrap();
        let set = BTreeSet::from([2, 3]);
        assert!(e.contains(MAP, class, &set).is_err());
        assert!(e.contains(SET, token(3).unwrap(), &set).is_err());
        assert_eq!(e.contains(SET, class, &set), Ok(Value::Int(1)));
        assert!(e.complete(Value::Int(0)).is_err());
        e.complete(Value::Int(1)).unwrap();
        assert!(e.ready(2).is_err());
        assert_eq!(e.result.take(), Some(Value::Int(1)));
        e.ready(2).unwrap();
        assert!(e.ready(3).is_err());
        assert!(Eager::default().ready(2).is_err());
    }
    #[test]
    fn provider_initialization_absent_class_does_not_enter_the_dispatcher() {
        let mut e = Eager::default();
        let object = Value::Object(13);
        e.start(2, object).unwrap();
        e.request(Value::Application).unwrap();
        e.accept(HELPER).unwrap();
        let class = e.class_of(object).unwrap();
        e.query(HELPER, class).unwrap();
        assert_eq!(
            e.contains(SET, class, &BTreeSet::from([0, 1])),
            Ok(Value::Int(0))
        );
        assert!(e.complete(Value::Int(1)).is_err());
        e.complete(Value::Int(0)).unwrap();
        assert_eq!(e.result.take(), Some(Value::Int(0)));
        assert!(e.ready(2).is_err());
    }
}
