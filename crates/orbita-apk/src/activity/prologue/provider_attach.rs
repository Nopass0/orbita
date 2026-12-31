//! Native service traps for a provider's own attachInfo. Nothing in this
//! event publishes a URI, grants a permission or maps a path to the host.
use super::*;
use crate::dex::bootstrap::ProviderAttach;

pub(super) struct Attachment {
    pub(super) uid: u32,
    pub(super) authority: String,
    exported: bool,
    grants: bool,
    pub(super) created: Option<bool>,
    // Only this event and its synchronous calls can own this private map.
    pub(super) monitor: Option<usize>,
    pub(super) miss: Option<usize>,
    pub(super) waiting: Option<u16>,
}

pub(super) fn valid_site(
    condition: u8,
    value: Value,
    from: usize,
    target: u16,
    actual: usize,
) -> bool {
    match (condition, value) {
        (0, Value::Int(0)) | (1, Value::Int(1)) => actual == usize::from(target),
        (1, Value::Int(0)) | (0, Value::Int(1)) => actual == from + 1,
        _ => false,
    }
}

impl State {
    fn bind(&mut self, params: &[Value], uid: u32, info: (&str, bool, bool)) -> Result<()> {
        if !self.detached
            || self.attachment.is_some()
            || params != [Value::Provider, Value::Application, Value::ProviderInfo]
        {
            return Err(Bad);
        }
        self.attachment = Some(Attachment {
            uid,
            authority: info.0.into(),
            exported: info.1,
            grants: info.2,
            created: None,
            monitor: None,
            miss: None,
            waiting: None,
        });
        self.detached = false;
        Ok(())
    }

    pub(super) fn created(&mut self, op: Op, frame: &Frame) -> Result<()> {
        let a = self.attachment.as_mut().ok_or(Bad)?;
        if self.detached || a.created.is_some() || frame.result.is_some() {
            return Err(Bad);
        }
        let Op::Return(Some(reg)) = op else {
            return Err(Bad);
        };
        // ContentProvider.attachInfo invokes the virtual callback and
        // discards its boolean. Keep its actual return for diagnostics.
        a.created = Some(match frame.get(reg)? {
            Value::Int(0) => false,
            Value::Int(1) => true,
            _ => return Err(Bad),
        });
        Ok(())
    }

    fn member(
        &self,
        start: &ProviderStart,
        link: &ProviderAttach,
        receiver: Value,
        field: u16,
    ) -> Result<Value> {
        let a = self.attachment.as_ref().ok_or(Bad)?;
        match receiver {
            Value::ProviderInfo if field == link.exported => Ok(Value::Int(i32::from(a.exported))),
            Value::ProviderInfo if field == link.grants => Ok(Value::Int(i32::from(a.grants))),
            Value::ProviderInfo if field == link.authority => Ok(Value::ProviderAuthority),
            Value::Provider if start.kind(field, false)? == "I" => match self.fields.get(&field) {
                Some(&v @ Value::Int(_)) => Ok(v),
                _ => Err(Bad),
            },
            _ => Err(Bad),
        }
    }

    fn monitor(&mut self, value: Value, enter: bool) -> Result<()> {
        let Value::Object(index) = value else {
            return Err(Bad);
        };
        if !matches!(self.objects.get(index), Some(Object::Map(_))) {
            return Err(Bad);
        }
        let slot = &mut self.attachment.as_mut().ok_or(Bad)?.monitor;
        match (enter, *slot) {
            (true, None) => *slot = Some(index),
            (false, Some(held)) if held == index => {
                *slot = None;
                self.attachment.as_mut().ok_or(Bad)?.miss = None;
            }
            _ => return Err(Bad),
        }
        Ok(())
    }

    fn local_call(
        &mut self,
        start: &ProviderStart,
        link: &ProviderAttach,
        id: usize,
        params: &[Value],
    ) -> Result<Option<Value>> {
        let id = u16::try_from(id).map_err(|_| Bad)?;
        let a = self.attachment.as_mut().ok_or(Bad)?;
        if a.waiting.is_some() || a.created.is_none() {
            return Err(Bad);
        }
        match *params {
            [Value::ProviderAuthority, Value::String(sep)]
                if id == link.split && start.text(sep)? == ";" =>
            {
                // The manifest reader admits one local, non-empty authority.
                // Semicolon is literal in this supported String.split pattern.
                let items = a.authority.split(';').map(String::from).collect::<Vec<_>>();
                if items.len() != 1 || items[0].is_empty() {
                    return Err(Error::Framework);
                }
                return self.allocate(Object::Authorities(items)).map(Some);
            }
            [Value::Object(i), Value::ProviderAuthority]
                if id == link.remove && a.monitor == Some(i) =>
            {
                let Some(Object::Map(map)) = self.objects.get_mut(i) else {
                    return Err(Bad);
                };
                // This verified call has no following move-result-object.
                map.remove(&a.authority);
            }
            [Value::Application, Value::ProviderAuthority, Value::Int(_)]
                if id == link.strategy && a.monitor.is_none() && !a.exported && a.grants =>
            {
                // A linked helper receives these exact registers. No
                // result is fabricated while a callee remains pending.
                if start.cache.is_none() {
                    a.waiting = Some(id);
                }
            }
            [Value::Object(i), Value::String(text)] if id == link.exception_init => {
                start.text(text)?;
                let Some(Object::SecurityException(message @ None)) = self.objects.get_mut(i)
                else {
                    return Err(Bad);
                };
                *message = Some(text);
            }
            _ => return Err(Error::Framework),
        }
        Ok(None)
    }

    fn remember(&mut self, start: &ProviderStart, args: &[Value]) -> Result<Option<Value>> {
        let cache = start.cache.as_ref().ok_or(Bad)?;
        let a = self.attachment.as_ref().ok_or(Bad)?;
        let [Value::Object(index), Value::ProviderAuthority, value] = *args else {
            return Err(Bad);
        };
        if a.waiting.is_some()
            || a.created.is_none()
            || a.exported
            || !a.grants
            || a.monitor != Some(index)
            || a.miss != Some(index)
            || self.fields.get(&cache.field) != Some(&Value::Object(index))
            || self.parsed != Some(value)
            || self.cached.is_some()
            || self.returned.is_some()
            || self.attached.is_some()
        {
            return Err(Bad);
        }
        self.checked_strategy(value)?;
        let Some(Object::Map(entries)) = self.objects.get_mut(index) else {
            return Err(Bad);
        };
        if !entries.is_empty() {
            return Err(Bad);
        }
        entries.insert(a.authority.clone(), value);
        self.cached = Some(value);
        // The verified call has no move-result-object.
        Ok(None)
    }

    pub(super) fn checked_cache(&self, start: &ProviderStart, value: Value) -> Result<()> {
        self.checked_strategy(value)?;
        let a = self.attachment.as_ref().ok_or(Bad)?;
        if a.waiting.is_some()
            || a.monitor.is_some()
            || a.miss.is_some()
            || self.parsed != Some(value)
            || self.cached != Some(value)
            || a.created.is_none()
            || a.exported
            || !a.grants
        {
            return Err(Bad);
        }
        let field = start.cache.as_ref().ok_or(Bad)?.field;
        let index = self.fields.get(&field).ok_or(Bad)?.object()?;
        let Some(Object::Map(entries)) = self.objects.get(index) else {
            return Err(Bad);
        };
        if entries.len() != 1 || entries.get(&a.authority) != Some(&value) {
            return Err(Bad);
        }
        Ok(())
    }

    fn install_strategy(&mut self, start: &ProviderStart, field: u16, value: Value) -> Result<()> {
        self.checked_cache(start, value)?;
        if self.attached.is_some()
            || self.returned.is_some()
            || !start
                .cache
                .as_ref()
                .ok_or(Bad)?
                .accepts(start.kind(field, false)?)
        {
            return Err(Bad);
        }
        let slot = self.fields.get_mut(&field).ok_or(Bad)?;
        if *slot != Value::Int(0) {
            return Err(Bad);
        }
        *slot = value;
        self.attached = Some(field);
        self.writes += 1;
        Ok(())
    }

    pub(super) fn checked_attach(&self, start: &ProviderStart) -> Result<()> {
        if self.returned.is_some() || self.built.is_some() || self.canonical.is_some() {
            return Err(Bad);
        }
        let value = *self.fields.get(&self.attached.ok_or(Bad)?).ok_or(Bad)?;
        self.checked_cache(start, value)
    }

    fn lookup(
        &mut self,
        start: &ProviderStart,
        id: usize,
        params: &[Value],
    ) -> Result<Option<Value>> {
        let cache = start.cache.as_ref().ok_or(Bad)?;
        if id == usize::from(cache.put) {
            return self.remember(start, params);
        }
        let a = self.attachment.as_mut().ok_or(Bad)?;
        if a.created.is_none() || a.waiting.is_some() || a.exported || !a.grants {
            return Err(Bad);
        }
        let index = a.monitor.ok_or(Bad)?;
        if self.fields.get(&cache.field) != Some(&Value::Object(index)) {
            return Err(Bad);
        }
        let Some(Object::Map(map)) = self.objects.get(index) else {
            return Err(Bad);
        };
        match *params {
            [Value::Object(i), Value::ProviderAuthority]
                if id == usize::from(cache.get) && i == index && a.miss.is_none() =>
            {
                let entry = map.get(&a.authority).copied();
                if entry.is_none() {
                    a.miss = Some(index);
                }
                Ok(Some(entry.unwrap_or(Value::Int(0))))
            }
            [Value::Application, Value::ProviderAuthority, Value::Int(_)]
                if id == usize::from(cache.parse)
                    && a.miss == Some(index)
                    && !map.contains_key(&a.authority) =>
            {
                if start.parser.is_none() {
                    a.waiting = Some(cache.parse);
                }
                Ok(None)
            }
            _ => Err(Error::Framework),
        }
    }

    fn part(&self, array: Value, index: Value) -> Result<Value> {
        let (Value::Object(i), Value::Int(n)) = (array, index) else {
            return Err(Bad);
        };
        let Some(Object::Authorities(items)) = self.objects.get(i) else {
            return Err(Bad);
        };
        let value = items.get(usize::try_from(n).map_err(|_| Bad)?).ok_or(Bad)?;
        if value != &self.attachment.as_ref().ok_or(Bad)?.authority {
            return Err(Bad);
        }
        Ok(Value::ProviderAuthority)
    }
}

impl Event<'_> {
    pub(super) fn attach_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        index: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.binding.as_ref().ok_or(Bad)?;
        if frame.result.is_some() != matches!(op, Op::Result(_)) {
            return Err(Bad);
        }
        if let Op::Invoke {
            target: Call::ProviderAttach,
            argc: 3,
            args,
        } = op
        {
            if index != 3 || frame.ip != 1 {
                return Err(Bad);
            }
            let context = self.checked_context()?;
            let info = context
                .loader
                .providers
                .as_ref()
                .ok_or(Bad)?
                .first_details()?;
            state.bind(
                &[
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                    frame.get(args[2])?,
                ],
                context.source.uid,
                info,
            )?;
            self.provider_frame(state, start, 2, &[Value::Provider])?;
            return Ok(false);
        }
        let a = state.attachment.as_ref().ok_or(Bad)?;
        if a.created.is_none() || a.waiting.is_some() || a.uid != self.checked_context()?.source.uid
        {
            return Err(Bad);
        }
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) => {
                frame.put(dst, state.member(start, link, frame.get(receiver)?, field)?);
            }
            Op::Label(dst, id) => {
                start.text(id)?;
                frame.put(dst, Value::String(id));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let mut values = [Value::Empty; 5];
                let count = usize::from(argc);
                for (i, &r) in args.get(..count).ok_or(Bad)?.iter().enumerate() {
                    values[i] = frame.get(r)?;
                }
                let args = &values[..count];
                match index {
                    3 => {
                        frame.result = state.local_call(start, link, id, args)?;
                        if id == usize::from(link.strategy) && start.cache.is_some() {
                            self.provider_frame(state, start, 4, args)?;
                            if state.attachment.as_ref().ok_or(Bad)?.waiting.is_none() {
                                frame.result = Some(state.returned.take().ok_or(Bad)?);
                            }
                        }
                    }
                    4 => {
                        frame.result = state.lookup(start, id, args)?;
                        if start.parser.is_some()
                            && id == usize::from(start.cache.as_ref().ok_or(Bad)?.parse)
                        {
                            self.provider_frame(state, start, 6, args)?;
                            if state.attachment.as_ref().ok_or(Bad)?.waiting.is_none() {
                                frame.result = Some(state.returned.take().ok_or(Bad)?);
                            }
                        }
                    }
                    _ => return Err(Bad),
                }
                return Ok(state.attachment.as_ref().ok_or(Bad)?.waiting.is_some());
            }
            Op::Return(Some(src)) if index == 4 => {
                let value = frame.get(src)?;
                state.checked_cache(start, value)?;
                if state.returned.is_some() {
                    return Err(Bad);
                }
                state.returned = Some(value);
                return Ok(true);
            }
            Op::ProviderField {
                register,
                field,
                store: true,
            } if index == 3 => {
                state.install_strategy(start, field, frame.get(register)?)?;
            }
            Op::Return(None) if index == 3 => {
                state.checked_attach(start)?;
                return Ok(true);
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::GetObject(dst, array, index) => {
                frame.put(dst, state.part(frame.get(array)?, frame.get(index)?)?);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if start.kind(field, true)? == Service::Map.owner() => {
                let Some(&Value::Object(i)) = state.fields.get(&field) else {
                    return Err(Bad);
                };
                if !matches!(state.objects.get(i), Some(Object::Map(_))) {
                    return Err(Bad);
                }
                frame.put(dst, Value::Object(i));
            }
            Op::Monitor { enter, register } => state.monitor(frame.get(register)?, enter)?,
            Op::Startup(StartupOp::Cast { object, interface })
                if index == 4 && interface == start.cache.as_ref().ok_or(Bad)?.cast =>
            {
                // A Java null is castable to the verified interface. A
                // non-null value requires a linked implementation.
                if frame.get(object)? != Value::Int(0) || a.miss.is_none() || a.miss != a.monitor {
                    return Err(Error::Framework);
                }
            }
            Op::Startup(StartupOp::Allocate { dst, kind }) if kind == link.exception => {
                frame.put(dst, state.allocate(Object::SecurityException(None))?);
            }
            Op::Startup(StartupOp::Throw(reg, _)) => {
                let Value::Object(i) = frame.get(reg)? else {
                    return Err(Bad);
                };
                let Some(Object::SecurityException(Some(_))) = state.objects.get(i) else {
                    return Err(Bad);
                };
                return Err(Error::Framework);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[cfg(test)]
#[path = "provider_attach_tests.rs"]
mod tests;
