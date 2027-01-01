//! Public constructor lookup on a class selected by the APK itself.
//! The parameter array and invocation array are distinct even when empty.
use super::*;
use bundle::{VISITING, token};
use trace::CHILD_LABEL;

const PARAMETERS: Value = Value::Object(usize::MAX - 90);
const ARGUMENTS: Value = Value::Object(usize::MAX - 91);
const CONSTRUCTOR: Value = Value::Object(usize::MAX - 92);

#[derive(Default)]
pub(super) struct Launch {
    label: Option<String>,
    parameters: bool,
    arguments: bool,
    resolved: Option<(usize, u16)>,
    pending: Option<u16>,
}

impl Launch {
    pub(super) fn label(&self) -> Result<&str> {
        self.label.as_deref().ok_or(Bad)
    }
    fn simple_name(&mut self, binary: &str) -> Result<Value> {
        let name = binary.rsplit('.').next().ok_or(Bad)?;
        if name.is_empty() || name.contains('$') || self.label.is_some() {
            return Err(Bad);
        }
        self.label = Some(name.into());
        Ok(CHILD_LABEL)
    }
    fn empty_array(&mut self, size: Value) -> Result<Value> {
        if size != Value::Int(0) {
            return Err(Bad);
        }
        match (self.parameters, self.resolved, self.arguments) {
            (false, None, false) => {
                self.parameters = true;
                Ok(PARAMETERS)
            }
            (true, Some(_), false) => {
                self.arguments = true;
                Ok(ARGUMENTS)
            }
            _ => Err(Bad),
        }
    }
    fn resolve(&mut self, index: usize, constructor: u16, params: Value) -> Result<Value> {
        if !self.parameters || self.resolved.is_some() || params != PARAMETERS {
            return Err(Bad);
        }
        self.resolved = Some((index, constructor));
        Ok(CONSTRUCTOR)
    }
    fn invoke(&mut self, index: usize, receiver: Value, args: Value) -> Result<u16> {
        let (owner, target) = self.resolved.ok_or(Bad)?;
        if index != owner
            || receiver != CONSTRUCTOR
            || !self.arguments
            || args != ARGUMENTS
            || self.pending.is_some()
        {
            return Err(Bad);
        }
        self.pending = Some(target);
        Ok(target)
    }
}

impl Event<'_> {
    pub(super) fn launch_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let bundle = trace.bundle.as_ref().ok_or(Bad)?;
        let init = bundle.initialize.as_ref().ok_or(Bad)?;
        let sites = &init.launch;
        let runtime = state.discovery.as_mut().ok_or(Bad)?;
        let current = runtime.probe.current(runtime.bundle.selected.ok_or(Bad)?);
        let token = token(current)?;
        let candidate = bundle.classes.get(current).ok_or(Bad)?;
        let visiting = runtime.bundle.visiting.as_mut().ok_or(Bad)?;
        let launch = &mut runtime.probe.launch;
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == link.collections[1].2 && frame.get(receiver)? == HELPER => {
                frame.put(dst, runtime.helper.read(field)?);
            }
            Op::NewArray(dst, size) if visiting.contains(&current) => {
                let array = launch.empty_array(frame.get(size)?)?;
                frame.put(dst, array);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let id = u16::try_from(id).map_err(|_| Bad)?;
                let receiver = frame.get(args[0])?;
                let value = match argc {
                    1 if id == sites.simple && receiver == token => {
                        launch.simple_name(&candidate.name)?
                    }
                    1 if id == trace.lookup.begin && receiver == CHILD_LABEL => {
                        runtime
                            .trace
                            .request_child(launch.label.as_deref().ok_or(Bad)?)?;
                        self.provider_frame(state, start, link.slot + 6, &[CHILD_LABEL])?;
                        return Ok(false);
                    }
                    2 if id == sites.contains
                        && receiver == VISITING
                        && frame.get(args[1])? == token =>
                    {
                        Value::Int(i32::from(visiting.contains(&current)))
                    }
                    2 if id == sites.has && receiver == MAP && frame.get(args[1])? == token => {
                        Value::Int(i32::from(
                            runtime
                                .helper
                                .resolved
                                .as_ref()
                                .ok_or(Bad)?
                                .contains_key(&current),
                        ))
                    }
                    2 if id == bundle.sites.add
                        && receiver == VISITING
                        && frame.get(args[1])? == token =>
                    {
                        // No move-result follows this call.
                        visiting.insert(current);
                        return Ok(false);
                    }
                    2 if id == sites.constructor
                        && receiver == token
                        && visiting.contains(&current) =>
                    {
                        launch.resolve(
                            current,
                            candidate.constructor.ok_or(Bad)?,
                            frame.get(args[1])?,
                        )?
                    }
                    2 if id == sites.invoke && visiting.contains(&current) => {
                        let target = launch.invoke(current, receiver, frame.get(args[1])?)?;
                        if let Some(bindings) = &init.delegates {
                            if Some(target) != candidate.constructor
                                || bindings.get(current).is_none()
                            {
                                return Err(Bad);
                            }
                            let object = runtime.probe.receiver.allocate(current)?;
                            self.provider_frame(
                                state,
                                start,
                                link.slot + 12 + current * 2,
                                &[object],
                            )?;
                            let runtime = state.discovery.as_ref().ok_or(Bad)?;
                            frame.result = Some(runtime.probe.receiver.published(current)?);
                            return Ok(false);
                        }
                        runtime.waiting = Some(target);
                        return Ok(true);
                    }
                    _ => return Err(Error::Framework),
                };
                frame.result = Some(value);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_launch(
        &self,
        link: &Discovery,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let init = bundle.initialize.as_ref().ok_or(Bad)?;
        let binding = init.reflect.as_ref().ok_or(Bad)?;
        let probe = &self.probe;
        if self.calls[11] == 0
            || probe.tag.is_none()
            || probe.returns.is_some()
            || probe.tag != probe.reflected.long
            || probe.records() > MAX_ACTIVE
        {
            return Err(Bad);
        }
        let enabled = probe.reflected.boolean.ok_or(Bad)?;
        writeln!(out,"APK prologue provider reflection={} calls={} steps={} tag_field={} tag={} invoke={} enabled={}",
            init.wrapper.fallback,self.calls[11],self.steps[11],binding.tag,probe.tag.ok_or(Bad)?,binding.invoke,enabled).map_err(|_|Bad)?;
        let root = self.bundle.selected.ok_or(Bad)?;
        for depth in 0..probe.records() {
            let (index, _, launch) = probe.activation(root, depth)?;
            if launch.pending.is_none()
                || launch.pending != bundle.classes.get(index).ok_or(Bad)?.constructor
            {
                return Err(Bad);
            }
            if let Some((name, step)) = self.trace.recorded(depth) {
                if !enabled || launch.label.as_deref() != Some(name) {
                    return Err(Bad);
                }
                writeln!(
                    out,
                    "APK prologue provider section={} started_step={} nested=true",
                    name.escape_default(),
                    step
                )
                .map_err(|_| Bad)?;
            } else if enabled {
                return Err(Bad);
            }
        }
        if self.trace.recorded(probe.records()).is_some() {
            return Err(Bad);
        }
        if init.delegates.is_some() {
            return self.report_delegates(link, out);
        }
        writeln!(out,"APK prologue provider getDeclaredConstructor={} newInstance={} visiting={} waiting={}/{} <init>()V",
            init.launch.constructor,init.launch.invoke,self.bundle.visiting.as_ref().ok_or(Bad)?.len(),link.file,probe.launch.pending.ok_or(Bad)?).map_err(|_|Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_constructor_requires_owner_and_distinct_empty_arrays() {
        let mut launch = Launch::default();
        assert!(launch.simple_name("app.Outer$Inner").is_err());
        assert_eq!(launch.simple_name("org.app.Example"), Ok(CHILD_LABEL));
        assert_eq!(launch.label.as_deref(), Some("Example"));
        assert!(launch.resolve(2, 40, PARAMETERS).is_err());
        assert!(launch.empty_array(Value::Int(1)).is_err());
        assert_eq!(launch.empty_array(Value::Int(0)), Ok(PARAMETERS));
        assert!(launch.empty_array(Value::Int(0)).is_err());
        assert!(launch.resolve(2, 40, ARGUMENTS).is_err());
        assert_eq!(launch.resolve(2, 40, PARAMETERS), Ok(CONSTRUCTOR));
        assert!(launch.invoke(2, CONSTRUCTOR, ARGUMENTS).is_err());
        assert_eq!(launch.empty_array(Value::Int(0)), Ok(ARGUMENTS));
        assert!(launch.invoke(3, CONSTRUCTOR, ARGUMENTS).is_err());
        assert!(launch.invoke(2, CONSTRUCTOR, PARAMETERS).is_err());
        assert!(launch.invoke(2, HELPER, ARGUMENTS).is_err());
        assert_eq!(launch.invoke(2, CONSTRUCTOR, ARGUMENTS), Ok(40));
        assert!(launch.invoke(2, CONSTRUCTOR, ARGUMENTS).is_err());
    }
}
