//! JVM class and field semantics for an application-defined lazy initializer.
//! Services never fill the singleton slot until the real constructor returns.
use super::*;

#[derive(Default)]
pub(super) struct Helper {
    section: Option<(u16, String)>,
    lock_allocated: bool,
    lock_initialized: bool,
    ready: bool,
    held: bool,
    allocated: bool,
    initialized: bool,
    pending: Option<(usize, bool)>,
    pub(super) discovered: Option<BTreeSet<usize>>,
    pub(super) resolved: Option<BTreeMap<usize, Value>>,
    fields: BTreeMap<u16, Value>,
    constructed: bool,
    result: Option<Value>,
}

impl Helper {
    pub(super) fn prepare(&mut self, link: &Discovery) -> Result<()> {
        if self.section.is_some() || !self.fields.is_empty() {
            return Err(Bad);
        }
        self.section = Some(link.section.clone());
        for field in [link.lock, link.instance] {
            if self.fields.insert(field, Value::Int(0)).is_some() {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn read(&self, id: u16) -> Result<Value> {
        self.fields.get(&id).copied().ok_or(Bad)
    }
    fn set(&mut self, id: u16, value: Value) -> Result<()> {
        let dst = self.fields.get_mut(&id).ok_or(Bad)?;
        if *dst != Value::Int(0) {
            return Err(Bad);
        }
        *dst = value;
        Ok(())
    }
    pub(super) fn monitor(&mut self, value: Value, enter: bool) -> Result<()> {
        if !self.ready || value != LOCK || self.held == enter {
            return Err(Bad);
        }
        self.held = enter;
        Ok(())
    }
    pub(super) fn cancel(&mut self) {
        *self = Self::default();
    }
    pub(super) fn take_result(&mut self) -> Result<Value> {
        if self.held || !self.constructed {
            return Err(Bad);
        }
        self.result.take().ok_or(Bad)
    }
    pub(super) fn bound(&self, link: &Discovery) -> Result<bool> {
        Ok(self.connected(link)? && self.discovered.as_ref().is_some_and(BTreeSet::is_empty))
    }
    pub(super) fn connected(&self, link: &Discovery) -> Result<bool> {
        self.connected_for(link, false)
    }
    pub(super) fn connected_for(&self, link: &Discovery, expect_monitor: bool) -> Result<bool> {
        Ok(self.ready
            && self.constructed
            && self.held == expect_monitor
            && self.result.is_none()
            && self.pending.is_none()
            && self.section.as_ref() == Some(&link.section)
            && self.read(link.lock)? == LOCK
            && self.read(link.instance)? == HELPER
            && self.read(link.context_field)? == Value::Application
            && self.read(link.collections[0].2)? == SET
            && self.read(link.collections[1].2)? == MAP
            && self.discovered.as_ref().is_some_and(|allowed| {
                self.resolved.as_ref().is_some_and(|map| {
                    map.iter().all(|(key, object)| {
                        allowed.contains(key) && matches!(object, Value::Object(_))
                    })
                })
            }))
    }

    fn allocate_collection(&mut self, index: usize) -> Result<Value> {
        if !self.held || !self.initialized || self.pending.is_some() {
            return Err(Bad);
        }
        let value = match index {
            0 if self.discovered.is_none() => SET,
            1 if self.discovered.is_some() && self.resolved.is_none() => MAP,
            _ => return Err(Bad),
        };
        self.pending = Some((index, false));
        Ok(value)
    }
    fn init_collection(&mut self, index: usize, receiver: Value) -> Result<()> {
        if !self.held || self.pending != Some((index, false)) {
            return Err(Bad);
        }
        match (index, receiver) {
            (0, SET) => self.discovered = Some(BTreeSet::new()),
            (1, MAP) => self.resolved = Some(BTreeMap::new()),
            _ => return Err(Bad),
        }
        self.pending = Some((index, true));
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn helper_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let row = state.discovery.as_mut().ok_or(Bad)?;
        let h = &mut row.helper;
        if h.section.is_none()
            || (slot > 2 && !h.ready)
            || (slot == 4 && (!h.allocated || !h.held || h.constructed))
        {
            return Err(Bad);
        }
        match (slot, op) {
            (2, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == link.lock_ty && !h.lock_allocated =>
            {
                h.lock_allocated = true;
                frame.put(dst, LOCK);
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.object_init)
                && h.lock_allocated
                && !h.lock_initialized
                && frame.get(args[0])? == LOCK =>
            {
                h.lock_initialized = true;
            }
            (
                2,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if field == link.lock && h.lock_initialized && frame.get(src)? == LOCK => {
                h.set(field, LOCK)?
            }
            (2, Op::Return(None)) if !h.ready && h.read(link.lock)? == LOCK => {
                h.ready = true;
                return Ok(true);
            }
            (
                3,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == link.lock || field == link.instance => {
                frame.put(dst, h.read(field)?);
            }
            (3, Op::Monitor { register, enter }) if h.read(link.lock)? == LOCK => {
                h.monitor(frame.get(register)?, enter)?
            }
            (3, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == link.helper
                    && h.held
                    && !h.allocated
                    && h.read(link.instance)? == Value::Int(0) =>
            {
                for id in [
                    link.context_field,
                    link.collections[0].2,
                    link.collections[1].2,
                ] {
                    if h.fields.insert(id, Value::Int(0)).is_some() {
                        return Err(Bad);
                    }
                }
                h.allocated = true;
                frame.put(dst, HELPER);
            }
            (
                3,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(link.constructor)
                && frame.get(args[0])? == HELPER
                && frame.get(args[1])? == Value::Application
                && h.held
                && h.allocated
                && !h.initialized =>
            {
                self.provider_frame(state, start, link.slot + 4, &[HELPER, Value::Application])?;
            }
            (
                3,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if field == link.instance && h.held && h.constructed && frame.get(src)? == HELPER => {
                h.set(field, HELPER)?
            }
            (3, Op::Return(Some(src)))
                if frame.get(src)? == HELPER
                    && (h.bound(link)?
                        || (row.looked_up && row.probe.borrowing() && h.connected(link)?)) =>
            {
                h.result = Some(HELPER);
                return Ok(true);
            }
            (
                4,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.object_init)
                && frame.get(args[0])? == HELPER
                && !h.initialized =>
            {
                h.initialized = true
            }
            (
                4,
                Op::ProviderField {
                    register,
                    field,
                    store: true,
                },
            ) if field == link.context_field
                && h.initialized
                && frame.get(register)? == Value::Application =>
            {
                h.set(field, Value::Application)?
            }
            (4, Op::Startup(StartupOp::Allocate { dst, kind }))
                if h.read(link.context_field)? == Value::Application =>
            {
                let index = link
                    .collections
                    .iter()
                    .position(|c| c.0 == kind)
                    .ok_or(Bad)?;
                frame.put(dst, h.allocate_collection(index)?);
            }
            (
                4,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) => {
                let index = link
                    .collections
                    .iter()
                    .position(|c| usize::from(c.1) == id)
                    .ok_or(Bad)?;
                h.init_collection(index, frame.get(args[0])?)?;
            }
            (
                4,
                Op::ProviderField {
                    register,
                    field,
                    store: true,
                },
            ) => {
                let index = link
                    .collections
                    .iter()
                    .position(|c| c.2 == field)
                    .ok_or(Bad)?;
                let value = frame.get(register)?;
                if h.pending != Some((index, true)) || value != [SET, MAP][index] {
                    return Err(Bad);
                }
                h.set(field, value)?;
                h.pending = None;
            }
            (4, Op::Return(None))
                if h.pending.is_none()
                    && h.read(link.context_field)? == Value::Application
                    && h.read(link.collections[0].2)? == SET
                    && h.read(link.collections[1].2)? == MAP =>
            {
                h.constructed = true;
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
    fn provider_initialization_discovery_requires_bound_identity_and_rechecks_uid() {
        let mut r = Runtime::default();
        let v = plain::Instance::receiver(1).unwrap();
        r.receiver = Some(v);
        r.uid = 7;
        assert!(r.callback_context(v, 7).is_err());
        r.instance.base(v, v).unwrap();
        r.instance.finish().unwrap();
        r.instance.bind(7, "app.init", false, false).unwrap();
        assert!(r.callback_context(HELPER, 7).is_err());
        assert!(r.callback_context(v, 8).is_err());
        assert_eq!(r.callback_context(v, 7), Ok(Value::Application));
        assert!(r.app_context(Value::BaseContext, 7).is_err());
        assert!(r.app_context(Value::Application, 8).is_err());
        assert_eq!(r.app_context(Value::Application, 7), Ok(Value::Application));
        r.waiting = Some(1);
        assert!(r.app_context(Value::Application, 7).is_err());
    }

    #[test]
    fn provider_initialization_discovery_rejects_lock_aliases_replay_and_premature_publication() {
        let mut h = Helper::default();
        assert!(h.monitor(LOCK, true).is_err());
        h.ready = true;
        assert!(h.monitor(HELPER, true).is_err());
        h.monitor(LOCK, true).unwrap();
        assert!(h.monitor(LOCK, true).is_err());
        assert!(h.allocate_collection(0).is_err());
        h.initialized = true;
        assert!(h.allocate_collection(1).is_err());
        assert_eq!(h.allocate_collection(0), Ok(SET));
        assert!(h.init_collection(0, MAP).is_err());
        h.init_collection(0, SET).unwrap();
        assert!(h.init_collection(0, SET).is_err());
        assert!(h.take_result().is_err());
        h.cancel();
        assert!(!h.held && !h.initialized && h.discovered.is_none());
        assert!(h.take_result().is_err());
    }
}
