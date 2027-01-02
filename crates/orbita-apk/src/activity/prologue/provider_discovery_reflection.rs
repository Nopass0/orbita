//! Method and field objects for a bounded Trace API. Resolution accepts
//! only the verified literal names, a single long parameter and a null
//! receiver for static calls. Each array has its own component kind.
use super::*;
use crate::dex::ClassId;
use trace::APP_TAG;

const TRACE: Value = Value::Class(ClassId::Defined(20));
const PRIMITIVE: Value = Value::Class(ClassId::Defined(21));
const METHOD_NAME: Value = Value::Object(usize::MAX - 82);
const FIELD_NAME: Value = Value::Object(usize::MAX - 83);
const FIELD: Value = Value::Object(usize::MAX - 84);
pub(super) const METHOD: Value = Value::Object(usize::MAX - 85);
const PARAMS: Value = Value::Object(usize::MAX - 86);
const ARGS: Value = Value::Object(usize::MAX - 87);
const LONG: Value = Value::Object(usize::MAX - 88);
const BOOLEAN: Value = Value::Object(usize::MAX - 89);
const FALSE: Value = Value::Object(usize::MAX - 716);

// Java Boolean.valueOf and the reflective return share the same
// immutable boxed references for the lifetime of this event.
pub(super) fn boolean(value: bool) -> Value {
    if value { BOOLEAN } else { FALSE }
}
pub(super) fn value_of(primitive: Value) -> Result<Value> {
    match primitive {
        Value::Int(0) => Ok(boolean(false)),
        Value::Int(1) => Ok(boolean(true)),
        _ => Err(Bad),
    }
}

const NULL: Value = Value::Int(0);

#[derive(Default)]
pub(super) struct Reflection {
    field: bool,
    params: Option<Option<Value>>,
    arguments: Option<Option<Value>>,
    pub(super) long: Option<i64>,
    pub(super) boolean: Option<bool>,
    resolved: bool,
}

impl Reflection {
    // The tag and the resolved Method are static fields of this event.
    // The next invocation allocates a new argument array and boxed values.
    pub(super) fn reenter(&mut self, cached: Option<Value>, tag: Option<i64>) -> Result<()> {
        if !self.resolved
            || cached != Some(METHOD)
            || tag.is_none()
            || self.long != tag
            || self.arguments != Some(Some(LONG))
            || self.boolean.is_none()
        {
            return Err(Bad);
        }
        self.arguments = None;
        self.long = None;
        self.boolean = None;
        Ok(())
    }
    fn array(&mut self, cached: Value, size: Value) -> Result<Value> {
        if size != Value::Int(1) {
            return Err(Bad);
        }
        let (cell, handle) = match cached {
            NULL if self.field => (&mut self.params, PARAMS),
            METHOD => (&mut self.arguments, ARGS),
            _ => return Err(Bad),
        };
        if cell.is_some() {
            return Err(Bad);
        }
        *cell = Some(None);
        Ok(handle)
    }
    fn put(&mut self, array: Value, index: Value, item: Value) -> Result<()> {
        if index != NULL {
            return Err(Bad);
        }
        let cell = match (array, item) {
            (PARAMS, PRIMITIVE) => self.params.as_mut(),
            (ARGS, LONG) if self.long.is_some() => self.arguments.as_mut(),
            _ => None,
        }
        .ok_or(Bad)?;
        if cell.is_some() {
            return Err(Bad);
        }
        *cell = Some(item);
        Ok(())
    }
    fn get_field(&mut self, class: Value, name: Value) -> Result<Value> {
        if self.field || class != TRACE || name != FIELD_NAME {
            return Err(Bad);
        }
        self.field = true;
        Ok(FIELD)
    }
    fn get_method(&mut self, class: Value, name: Value, params: Value) -> Result<Value> {
        if self.resolved
            || class != TRACE
            || name != METHOD_NAME
            || params != PARAMS
            || self.params != Some(Some(PRIMITIVE))
        {
            return Err(Bad);
        }
        self.resolved = true;
        Ok(METHOD)
    }
    fn invoke(
        &mut self,
        method: Value,
        receiver: Value,
        params: Value,
        trace: &trace::Lookup,
    ) -> Result<Value> {
        if method != METHOD
            || receiver != NULL
            || params != ARGS
            || self.arguments != Some(Some(LONG))
            || self.boolean.is_some()
        {
            return Err(Bad);
        }
        let value = trace.enabled(self.long.ok_or(Bad)?);
        self.boolean = Some(value);
        Ok(boolean(value))
    }
}

impl Event<'_> {
    pub(super) fn reflection_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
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
        let binding = init.reflect.as_ref().ok_or(Bad)?;
        let runtime = state.discovery.as_mut().ok_or(Bad)?;
        let p = &mut runtime.probe;
        let r = &mut p.reflected;
        match op {
            Op::Label(dst, 0) => frame.put(dst, METHOD_NAME),
            Op::Label(dst, 1) => frame.put(dst, FIELD_NAME),
            Op::Class(dst, ClassId::Defined(20)) => frame.put(dst, TRACE),
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x60,
            }) if field == binding.sdk => {
                let sdk = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                if sdk != Value::Int(runtime.trace.level.ok_or(Bad)?) {
                    return Err(Bad);
                }
                frame.put(dst, sdk);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == init.wrapper.field => {
                frame.put(dst, p.cached.ok_or(Bad)?);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == binding.primitive => {
                frame.put(dst, PRIMITIVE);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x61,
            }) if field == binding.tag => {
                frame.put_long(dst, p.tag.ok_or(Bad)?)?;
            }
            Op::Startup(StartupOp::Store {
                src,
                field,
                opcode: 0x68,
            }) if field == binding.tag && p.tag.is_none() && r.field => {
                p.tag = Some(frame.long(src)?);
            }
            Op::Startup(StartupOp::Store {
                src,
                field,
                opcode: 0x69,
            }) if field == init.wrapper.field
                && p.cached == Some(NULL)
                && r.resolved
                && frame.get(src)? == METHOD =>
            {
                p.cached = Some(METHOD)
            }
            Op::WideResult(dst) => {
                let Some(Value::Long(value)) = frame.result.take() else {
                    return Err(Bad);
                };
                frame.put_long(dst, value)?;
            }
            Op::NewArray(dst, size) => {
                let value = r.array(p.cached.ok_or(Bad)?, frame.get(size)?)?;
                frame.put(dst, value);
            }
            Op::PutObject(src, array, index) => {
                r.put(frame.get(array)?, frame.get(index)?, frame.get(src)?)?
            }
            Op::Startup(StartupOp::Cast { object, interface })
                if interface == binding.boolean
                    && Some(frame.get(object)?) == r.boolean.map(boolean) => {}
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let id = u16::try_from(id).map_err(|_| Bad)?;
                let get = |i: usize| frame.get(args[i]);
                let value = match argc {
                    2 if id == binding.get_field => r.get_field(get(0)?, get(1)?)?,
                    2 if id == binding.get_long
                        && r.field
                        && get(0)? == FIELD
                        && get(1)? == NULL =>
                    {
                        Value::Long(APP_TAG)
                    }
                    3 if id == binding.get_method => r.get_method(get(0)?, get(1)?, get(2)?)?,
                    2 if id == binding.box_long && args[1] == args[0] + 1 && r.long.is_none() => {
                        r.long = Some(frame.long(args[0])?);
                        LONG
                    }
                    3 if id == binding.invoke && p.cached == Some(METHOD) => {
                        r.invoke(get(0)?, get(1)?, get(2)?, &runtime.trace)?
                    }
                    1 if id == binding.unbox && Some(get(0)?) == r.boolean.map(boolean) => {
                        Value::Int(i32::from(r.boolean.ok_or(Bad)?))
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_boolean_reuses_only_the_two_boxed_values() {
        assert_eq!(value_of(Value::Int(1)), Ok(BOOLEAN));
        assert_eq!(value_of(Value::Int(0)), Ok(FALSE));
        assert_ne!(BOOLEAN, FALSE);
        assert!(value_of(Value::Int(2)).is_err());
        assert!(value_of(Value::Int(-1)).is_err());
        assert!(value_of(BOOLEAN).is_err());
    }
    #[test]
    fn provider_initialization_trace_rejects_forged_members_mixed_arrays_and_non_static_receiver() {
        let mut r = Reflection::default();
        assert!(r.get_field(TRACE, METHOD_NAME).is_err());
        assert_eq!(r.get_field(TRACE, FIELD_NAME), Ok(FIELD));
        assert!(r.array(NULL, Value::Int(2)).is_err());
        assert_eq!(r.array(NULL, Value::Int(1)), Ok(PARAMS));
        assert!(r.put(PARAMS, NULL, LONG).is_err());
        assert!(r.get_method(TRACE, METHOD_NAME, PARAMS).is_err());
        r.put(PARAMS, NULL, PRIMITIVE).unwrap();
        assert!(r.put(PARAMS, NULL, PRIMITIVE).is_err());
        assert!(r.get_method(PRIMITIVE, METHOD_NAME, PARAMS).is_err());
        assert_eq!(r.get_method(TRACE, METHOD_NAME, PARAMS), Ok(METHOD));
        assert_eq!(r.array(METHOD, Value::Int(1)), Ok(ARGS));
        assert!(r.put(ARGS, NULL, LONG).is_err());
        r.long = Some(APP_TAG);
        assert!(r.put(ARGS, Value::Int(1), LONG).is_err());
        r.put(ARGS, NULL, LONG).unwrap();
        let trace = trace::Lookup::default();
        assert!(r.invoke(METHOD, TRACE, ARGS, &trace).is_err());
        assert!(r.invoke(FIELD, NULL, ARGS, &trace).is_err());
        assert!(r.invoke(METHOD, NULL, PARAMS, &trace).is_err());
        assert_eq!(r.invoke(METHOD, NULL, ARGS, &trace), Ok(FALSE));
        assert_eq!(r.boolean, Some(false));
        assert!(r.reenter(Some(NULL), Some(APP_TAG)).is_err());
        assert!(r.reenter(Some(METHOD), Some(APP_TAG + 1)).is_err());
        r.reenter(Some(METHOD), Some(APP_TAG)).unwrap();
        assert!(r.reenter(Some(METHOD), Some(APP_TAG)).is_err());
        assert!(r.invoke(METHOD, NULL, ARGS, &trace).is_err());
        assert!(r.get_method(TRACE, METHOD_NAME, PARAMS).is_err());
        assert_eq!(r.array(METHOD, Value::Int(1)), Ok(ARGS));
        r.long = Some(APP_TAG);
        r.put(ARGS, NULL, LONG).unwrap();
        assert_eq!(r.invoke(METHOD, NULL, ARGS, &trace), Ok(FALSE));
    }
}
