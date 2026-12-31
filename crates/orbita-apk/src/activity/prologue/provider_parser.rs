//! The private parser's own implementation object and the provider
//! information obtained through this Application's PackageManager.
use super::*;

#[derive(Default)]
pub(super) struct Strategy {
    initialized: bool,
    roots: Option<usize>,
    authority: Option<String>,
}

impl Strategy {
    pub(super) fn bound_to(&self, authority: &str) -> bool {
        self.ready() && self.authority.as_deref() == Some(authority)
    }
    pub(super) fn root_map(&self) -> Option<usize> {
        if self.ready() { self.roots } else { None }
    }
    pub(super) fn ready(&self) -> bool {
        self.initialized && self.roots.is_some() && self.authority.is_some()
    }
}

impl State {
    fn strategy(&mut self, index: usize) -> Result<&mut Strategy> {
        let Some(Object::Strategy(instance)) = self.objects.get_mut(index) else {
            return Err(Bad);
        };
        Ok(instance)
    }

    pub(super) fn resolved(&self) -> Result<u32> {
        let mut ids = self.objects.iter().filter_map(|object| {
            if let Object::ResolvedInfo(id) = object {
                Some(*id)
            } else {
                None
            }
        });
        let first = ids.next().ok_or(Bad)?;
        if ids.next().is_some() {
            return Err(Bad);
        }
        Ok(first)
    }

    pub(super) fn strategy_constructor(
        &mut self,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.parser.as_ref().ok_or(Bad)?;
        let body = start
            .process_methods()
            .get(5)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        let receiver = body.registers.checked_sub(2).ok_or(Bad)?;
        let Value::Object(index) = frame.get(receiver)? else {
            return Err(Bad);
        };
        if frame.result.is_some() || frame.get(receiver + 1)? != Value::ProviderAuthority {
            return Err(Bad);
        }
        match op {
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(link.super_init) && args[0] == receiver => {
                let instance = self.strategy(index)?;
                if instance.initialized {
                    return Err(Bad);
                }
                instance.initialized = true;
            }
            Op::Startup(StartupOp::Allocate { dst, kind })
                if kind == link.map_type && dst < receiver && self.strategy(index)?.initialized =>
            {
                frame.put(dst, self.allocate(Object::New(Service::Map))?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(link.map_init) => {
                self.initialize(start, Service::Map, &[frame.get(args[0])?])?;
            }
            Op::ProviderField {
                register,
                field,
                store: true,
            } if field == link.root_field => {
                let Value::Object(i) = frame.get(register)? else {
                    return Err(Bad);
                };
                if !matches!(self.objects.get(i),Some(Object::Map(map)) if map.is_empty())
                    || self.fields.values().any(|v| *v == Value::Object(i))
                {
                    return Err(Bad);
                }
                let instance = self.strategy(index)?;
                if !instance.initialized || instance.roots.is_some() {
                    return Err(Bad);
                }
                instance.roots = Some(i);
            }
            Op::ProviderField {
                register,
                field,
                store: true,
            } if field == link.name_field && frame.get(register)? == Value::ProviderAuthority => {
                let name = self.attachment.as_ref().ok_or(Bad)?.authority.clone();
                let instance = self.strategy(index)?;
                if instance.roots.is_none() || instance.authority.is_some() {
                    return Err(Bad);
                }
                instance.authority = Some(name);
            }
            Op::Return(None) if self.strategy(index)?.ready() => return Ok(true),
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Event<'_> {
    pub(super) fn parser_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.parser.as_ref().ok_or(Bad)?;
        let a = state.attachment.as_ref().ok_or(Bad)?;
        let ctx = self.checked_context()?;
        if a.uid != ctx.source.uid
            || a.miss.is_none()
            || a.miss != a.monitor
            || a.waiting.is_some()
            || frame.result.is_some() != matches!(op, Op::Result(_))
        {
            return Err(Bad);
        }
        match op {
            Op::Startup(StartupOp::Allocate { dst, kind }) if kind == link.ty && frame.ip == 1 => {
                let handle = state.allocate(Object::Strategy(Strategy::default()))?;
                frame.put(dst, handle);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            } if id == usize::from(link.init) => {
                let actor = frame.get(args[0])?;
                let Value::Object(index) = actor else {
                    return Err(Bad);
                };
                if state.strategy(index)?.initialized {
                    return Err(Bad);
                }
                self.provider_frame(state, start, 5, &[actor, frame.get(args[1])?])?;
                if !state.strategy(index)?.ready() {
                    return Err(Bad);
                }
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(link.manager) && frame.get(args[0])? == Value::Application => {
                if !state
                    .objects
                    .iter()
                    .any(|o| matches!(o,Object::Strategy(s) if s.ready()))
                {
                    return Err(Bad);
                }
                ctx.loader.providers.as_ref().ok_or(Bad)?;
                frame.result = Some(Value::PackageManager);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(link.resolve)
                && frame.get(args[0])? == Value::PackageManager
                && frame.get(args[1])? == Value::ProviderAuthority =>
            {
                let Value::Int(flags) = frame.get(args[2])? else {
                    return Err(Bad);
                };
                let item = ctx
                    .loader
                    .providers
                    .as_ref()
                    .ok_or(Bad)?
                    .resolve_paths(&a.authority, flags)?;
                // A resolved ProviderInfo is distinct from the attach argument.
                frame.result = Some(state.allocate(Object::ResolvedInfo(item))?);
            }
            Op::Result(dst) => {
                let result = frame.result.take().ok_or(Bad)?;
                frame.put(dst, result);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 4,
                args,
            } if id == usize::from(link.metadata)
                && frame.get(args[0])? == Value::Application
                && frame.get(args[1])? == Value::ProviderAuthority
                && matches!(frame.get(args[3])?, Value::Int(_)) =>
            {
                let Value::Object(index) = frame.get(args[2])? else {
                    return Err(Bad);
                };
                let Some(Object::ResolvedInfo(resource)) = state.objects.get(index) else {
                    return Err(Bad);
                };
                if *resource != state.resolved()? {
                    return Err(Bad);
                }
                if link.xml.is_none() {
                    state.attachment.as_mut().ok_or(Bad)?.waiting = Some(link.metadata);
                    return Ok(true);
                }
                let params = [
                    frame.get(args[0])?,
                    frame.get(args[1])?,
                    frame.get(args[2])?,
                    frame.get(args[3])?,
                ];
                self.provider_frame(state, start, 7, &params)?;
                frame.result = Some(state.returned.take().ok_or(Bad)?);
            }
            _ if link.xml.is_some() && self.provider_xml.is_some() => {
                return self.xml_service(state, start, op, frame);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[cfg(test)]
impl Strategy {
    pub(super) fn fixture(map: usize) -> Self {
        Self {
            initialized: true,
            roots: Some(map),
            authority: Some("app.test.share".into()),
        }
    }
}
