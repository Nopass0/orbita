//! Linkage errors are dispatched to the exact typed handler declared by the
//! signed method. The synchronous call cannot return without a real result.
use super::*;

const MISSING_METHOD: Value = Value::Object(usize::MAX - 80);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    NoSuchMethod { service: u16, handler: usize },
}

#[derive(Default)]
pub(super) struct Probe {
    cached: Option<Value>,
    raised: Option<Fault>,
    caught: Option<Fault>,
}
impl Probe {
    fn load(&mut self) -> Result<Value> {
        if self.caught.is_some() || self.raised.is_some() {
            return Err(Bad);
        }
        // The linked class has one encoded String and no <clinit>.
        // Its private static Method references start null.
        Ok(*self.cached.get_or_insert(Value::Int(0)))
    }
    fn missing(&mut self, api: i32, service: u16, handler: usize) -> Result<usize> {
        // AOSP Trace.java in android-4.4.4_r2 supplies isTagEnabled(long).
        // The public no-argument overload exists in API 29 and later.
        if !(18..29).contains(&api)
            || self.cached != Some(Value::Int(0))
            || self.raised.is_some()
            || self.caught.is_some()
        {
            return Err(Error::Framework);
        }
        self.raised = Some(Fault::NoSuchMethod { service, handler });
        Ok(handler)
    }
    fn consume(&mut self, service: u16, ip: usize) -> Result<Value> {
        let cause = Fault::NoSuchMethod {
            service,
            handler: ip,
        };
        if self.raised != Some(cause) || self.caught.is_some() {
            return Err(Bad);
        }
        self.caught = self.raised.take();
        Ok(MISSING_METHOD)
    }
    fn handled(&self, service: u16, handler: usize) -> bool {
        self.raised.is_none() && self.caught == Some(Fault::NoSuchMethod { service, handler })
    }
}

impl Event<'_> {
    pub(super) fn initialize_service(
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
        let guard = &init.wrapper;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.bundle.selected.ok_or(Bad)?;
        if !r.helper.connected(link)?
            || !r
                .helper
                .discovered
                .as_ref()
                .is_some_and(|d| d.contains(&current))
        {
            return Err(Bad);
        }
        match (slot, op) {
            (
                9,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(init.enabled) && r.calls[9] == 1 && r.calls[10] == 0 => {
                self.provider_frame(state, start, link.slot + 10, &[])?;
                return Ok(true);
            }
            (
                10,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x62,
                }),
            ) if field == guard.field => {
                frame.put(dst, r.probe.load()?);
            }
            (
                10,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(guard.service) && frame.ip == guard.invoke + 1 => {
                frame.ip =
                    r.probe
                        .missing(r.trace.level.ok_or(Bad)?, guard.service, guard.handler)?;
            }
            (10, Op::Startup(StartupOp::Catch(dst))) if frame.ip == guard.handler + 1 => {
                frame.put(dst, r.probe.consume(guard.service, frame.ip - 1)?);
            }
            (
                10,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(guard.fallback)
                && r.probe.handled(guard.service, guard.handler) =>
            {
                r.waiting = Some(guard.fallback);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_initialize(&self, link: &Discovery, out: &mut String) -> Result<()> {
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let Some(init) = &bundle.initialize else {
            return self.calls[9..]
                .iter()
                .all(|n| *n == 0)
                .then_some(())
                .ok_or(Bad);
        };
        let guard = &init.wrapper;
        if self.calls[9] != 1
            || self.calls[10] == 0
            || !self.probe.handled(guard.service, guard.handler)
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider recursive={} calls={} steps={} invoking={}/{} cache_field={} calls={} steps={}",
            bundle.sites.target,self.calls[9],self.steps[9],link.file,init.enabled,guard.field,self.calls[10],self.steps[10]).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider trace_missing={} NoSuchMethodError caught_op={} waiting={}/{} {}()Z",
            guard.service,guard.handler,link.file,guard.fallback,guard.name.escape_default()).map_err(|_|Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_trace_linkage_failure_is_owned_by_one_api_method_and_handler() {
        let mut probe = Probe::default();
        assert!(probe.missing(19, 3, 7).is_err());
        assert_eq!(probe.load(), Ok(Value::Int(0)));
        for level in [0, 17, 29, 30] {
            assert!(probe.missing(level, 3, 7).is_err());
        }
        assert_eq!(probe.missing(19, 3, 7), Ok(7));
        assert!(probe.consume(2, 7).is_err());
        assert!(probe.consume(3, 6).is_err());
        assert!(!probe.handled(3, 7));
        assert_eq!(probe.consume(3, 7), Ok(MISSING_METHOD));
        assert!(probe.handled(3, 7));
        assert!(probe.consume(3, 7).is_err());
        assert!(probe.missing(19, 3, 7).is_err());
        assert!(!Probe::default().handled(3, 7));
    }
}
