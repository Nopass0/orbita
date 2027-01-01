//! Per-event volatile reference and class monitor. The factory's two
//! null checks and both return paths are selected by native instructions.
use super::*;
use crate::dex::ClassId;
use core::sync::atomic::{AtomicUsize, Ordering};
const LOCK: Value = Value::Class(ClassId::Defined(22));

#[derive(Default)]
pub(super) struct Singleton {
    held: bool,
    instance: AtomicUsize,
    constructing: Option<Value>,
    built: Option<Value>,
    returned: Option<Value>,
}

impl Singleton {
    fn read(&self) -> Value {
        match self.instance.load(Ordering::SeqCst) {
            0 => Value::Int(0),
            id => Value::Object(id),
        }
    }
    fn monitor(&mut self, object: Value, enter: bool) -> Result<()> {
        if object != LOCK || self.held == enter || (!enter && self.constructing.is_some()) {
            return Err(Bad);
        }
        self.held = enter;
        Ok(())
    }
    fn start(&mut self, object: Value) -> Result<()> {
        if !self.held
            || self.read() != Value::Int(0)
            || self.constructing.is_some()
            || self.built.is_some()
        {
            return Err(Bad);
        }
        self.constructing = Some(object);
        Ok(())
    }
    fn finish(&mut self, object: Value) -> Result<()> {
        if !self.held || self.constructing != Some(object) || self.built.is_some() {
            return Err(Bad);
        }
        self.constructing = None;
        self.built = Some(object);
        Ok(())
    }
    fn publish(&mut self, object: Value) -> Result<()> {
        let Value::Object(id) = object else {
            return Err(Bad);
        };
        if !self.held || id == 0 || self.built != Some(object) {
            return Err(Bad);
        }
        self.instance
            .compare_exchange(0, id, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| Bad)?;
        self.built = None;
        Ok(())
    }
    pub(super) fn checked(&self) -> Result<Value> {
        let object = self.read();
        if !matches!(object, Value::Object(_))
            || self.held
            || self.constructing.is_some()
            || self.built.is_some()
        {
            return Err(Bad);
        }
        Ok(object)
    }
    pub(super) fn result(&mut self) -> Result<Value> {
        let value = self.checked()?;
        if self.returned != Some(value) {
            return Err(Bad);
        }
        self.returned = None;
        Ok(value)
    }
}

impl Event<'_> {
    pub(super) fn pool_service(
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
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r
            .probe
            .guard_owner
            .unwrap_or(r.probe.current(r.bundle.selected.ok_or(Bad)?));
        let pool = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .and_then(|g| g.pool.as_ref())
            .ok_or(Bad)?;
        let heap = &mut r.probe.executors;
        let factory = &mut r.probe.factory;
        let graph = &pool.graph;
        match op {
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == pool.field => {
                frame.put(dst, factory.read());
            }
            Op::Class(dst, ClassId::Defined(22)) => frame.put(dst, LOCK),
            Op::Monitor { register, enter } => factory.monitor(frame.get(register)?, enter)?,
            Op::Startup(StartupOp::Allocate { dst, kind }) if kind == graph.owner => {
                let object = heap.allocate(kind)?;
                factory.start(object)?;
                frame.put(dst, object);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if Some(id) == graph.ids.first().copied().map(usize::from)
                && factory.constructing == Some(frame.get(args[0])?) =>
            {
                let object = frame.get(args[0])?;
                heap.enter(id as u16, Some(object))?;
                self.provider_frame(state, start, link.slot + graph.slot, &[object])?;
                let r = state.discovery.as_mut().ok_or(Bad)?;
                r.probe
                    .executors
                    .initialized_instance(object, graph.owner)?;
                r.probe.factory.finish(object)?;
            }
            Op::Startup(StartupOp::Store {
                src,
                field,
                opcode: 0x69,
            }) if field == pool.field => {
                factory.publish(frame.get(src)?)?;
            }
            Op::Return(Some(src)) => {
                let value = factory.checked()?;
                if frame.get(src)? != value || factory.returned.is_some() {
                    return Err(Bad);
                }
                factory.returned = Some(value);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_pool(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let init = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .ok_or(Bad)?;
        let g = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .ok_or(Bad)?;
        let pool = g.pool.as_ref().ok_or(Bad)?;
        let graph = &pool.graph;
        let site = graph.pool.as_ref().ok_or(Bad)?;
        let actual = self.probe.factory.checked()?;
        self.probe
            .executors
            .initialized_instance(actual, graph.owner)?;
        let (limit, started, queued, counter) = self
            .probe
            .executors
            .pool_status(site.service, site.factory)?;
        let range = graph.slot..graph.slot + graph.ids.len();
        let calls = self.calls.get(range.clone()).ok_or(Bad)?;
        let steps = self.steps.get(range).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) || self.probe.factory.returned.is_some() {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider task_factory={}/{} calls={} steps={} volatile={} released=true constructors={} calls={} steps={}",
            link.file,g.factory,self.calls[pool.slot],self.steps[pool.slot],pool.field,graph.ids.len(),calls.iter().sum::<usize>(),steps.iter().sum::<usize>()).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider fixed_pool={} limit={} workers={} queued={} factory={} newThread={} stem={} counter={}",
            site.method,limit,started,queued,site.factory,site.create,site.field,counter).map_err(|_|Bad)?;
        if pool.affinity.is_some() {
            return self.report_affinity(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}()Z",
            link.file,
            g.predicate,
            g.target.escape_default(),
            pool.predicate.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_volatile_reference_waits_for_the_constructor_and_unlock() {
        let mut factory = Singleton::default();
        let value = Value::Object(4);
        assert_eq!(factory.read(), Value::Int(0));
        assert!(factory.start(value).is_err());
        assert!(factory.monitor(value, true).is_err());
        factory.monitor(LOCK, true).unwrap();
        factory.start(value).unwrap();
        assert!(factory.publish(value).is_err());
        assert!(factory.monitor(LOCK, false).is_err());
        assert!(factory.finish(LOCK).is_err());
        factory.finish(value).unwrap();
        factory.publish(value).unwrap();
        assert!(factory.publish(value).is_err());
        assert!(factory.checked().is_err());
        factory.monitor(LOCK, false).unwrap();
        assert_eq!(factory.checked(), Ok(value));
        assert!(factory.result().is_err());
        assert_eq!(Singleton::default().read(), Value::Int(0));
    }
}
