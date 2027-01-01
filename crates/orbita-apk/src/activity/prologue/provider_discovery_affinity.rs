//! A synchronous event owns its Handler queue. Only the two opaque handles
//! compared by this method can reach the native register file. The kernel's
//! identity tokens stay here, including when the current thread is different.
use super::*;
use core::num::NonZeroU64;

const MAIN: Value = Value::Object(usize::MAX - 700);
const OTHER: Value = Value::Object(usize::MAX - 701);

#[derive(Default)]
pub(super) struct Affinity {
    pub owner: Option<NonZeroU64>,
    current: Option<NonZeroU64>,
    delegate: Option<Value>,
    returned: Option<Value>,
}

impl Affinity {
    pub(super) fn resample(&mut self) -> Result<()> {
        self.verify(Value::Int(1))?;
        if self.returned.is_some() || self.delegate.is_none() {
            return Err(Bad);
        }
        self.current = None;
        self.delegate = None;
        Ok(())
    }
    fn main(&self) -> Result<Value> {
        self.owner.map(|_| MAIN).ok_or(Error::Framework)
    }

    fn sample(&mut self, id: Option<NonZeroU64>) -> Result<Value> {
        let owner = self.owner.ok_or(Error::Framework)?;
        let current = id.ok_or(Error::Framework)?;
        if self.current.is_some() {
            return Err(Bad);
        }
        self.current = Some(current);
        Ok(if owner == current { MAIN } else { OTHER })
    }

    pub(super) fn verify(&self, value: Value) -> Result<()> {
        let same = self.owner.ok_or(Bad)? == self.current.ok_or(Bad)?;
        (value == Value::Int(i32::from(same)))
            .then_some(())
            .ok_or(Bad)
    }

    pub(super) fn result(&mut self) -> Result<Value> {
        let value = self.returned.take().ok_or(Bad)?;
        self.verify(value)?;
        Ok(value)
    }
}

impl Event<'_> {
    pub(super) fn affinity_service(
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
        let current = r
            .probe
            .guard_owner
            .unwrap_or(r.probe.current(r.bundle.selected.ok_or(Bad)?));
        let site = init
            .eager
            .iter()
            .find(|b| b.index == current)
            .and_then(|b| b.activation.as_ref())
            .and_then(|a| a.guard.as_ref())
            .and_then(|g| g.pool.as_ref())
            .and_then(|p| p.affinity.as_ref())
            .ok_or(Bad)?;
        let which = slot.checked_sub(site.slot).ok_or(Bad)?;
        let identity = &mut r.probe.affinity;
        match (which, frame.ip, op) {
            (
                0,
                1,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == site.field
                && identity.delegate.is_none()
                && frame.get(receiver)? == r.probe.factory.checked()? =>
            {
                let object =
                    r.probe
                        .executors
                        .member(frame.get(receiver)?, field, site.delegate)?;
                identity.delegate = Some(object);
                frame.put(dst, object);
            }
            (
                0,
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == site.declaration as usize
                && Some(frame.get(args[0])?) == identity.delegate =>
            {
                self.provider_frame(
                    state,
                    start,
                    link.slot + site.slot + 1,
                    &[frame.get(args[0])?],
                )?;
                frame.result = Some(
                    state
                        .discovery
                        .as_mut()
                        .ok_or(Bad)?
                        .probe
                        .affinity
                        .result()?,
                );
            }
            (
                1,
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == site.looper as usize => {
                identity.main()?;
                frame.result = Some(Value::MainLooper);
            }
            (
                1,
                3,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == site.owner as usize && frame.get(args[0])? == Value::MainLooper => {
                frame.result = Some(identity.main()?);
            }
            (
                1,
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == site.current as usize => {
                frame.result = Some(identity.sample(self.executor.thread_id())?);
            }
            (0, 3, Op::Result(dst)) | (1, 2 | 4 | 6, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (0, 4, Op::Return(Some(src))) | (1, 11, Op::Return(Some(src))) => {
                let value = frame.get(src)?;
                identity.verify(value)?;
                if identity.returned.replace(value).is_some() {
                    return Err(Bad);
                }
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_affinity(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let action = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|init| init.eager.iter().find(|b| b.index == current))
            .and_then(|b| b.activation.as_ref())
            .ok_or(Bad)?;
        let g = action.guard.as_ref().ok_or(Bad)?;
        let site = g
            .pool
            .as_ref()
            .and_then(|p| p.affinity.as_ref())
            .ok_or(Bad)?;
        let identity = &self.probe.affinity;
        let actual = self.probe.executors.member(
            self.probe.factory.checked()?,
            site.field,
            site.delegate,
        )?;
        if identity.delegate != Some(actual) || identity.returned.is_some() {
            return Err(Bad);
        }
        identity.verify(Value::Int(1))?;
        let range = site.slot..site.slot + 2;
        let calls = self.calls.get(range.clone()).ok_or(Bad)?;
        let steps = self.steps.get(range).ok_or(Bad)?;
        if calls.contains(&0) || steps.contains(&0) {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider thread_check={}/{} calls={} steps={} delegate={} declaration={} implementation={} calls={} steps={} main={}",
            link.file,g.predicate,calls[0],steps[0],site.field,site.declaration,site.implementation,calls[1],steps[1],identity.current == identity.owner).map_err(|_|Bad)?;
        if g.selection.is_some() {
            return self.report_target(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            g.getter,
            action.event_class.escape_default(),
            g.getter_name.escape_default(),
            g.getter_signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_initialization_thread_identity_is_required_and_mismatch_cannot_pass() {
        let mut unknown = Affinity::default();
        assert!(unknown.main().is_err());
        assert!(unknown.sample(NonZeroU64::new(7)).is_err());
        assert!(unknown.verify(Value::Int(1)).is_err());
        for current in [7, 8] {
            let mut check = Affinity {
                owner: NonZeroU64::new(7),
                ..Default::default()
            };
            assert!(check.sample(None).is_err());
            let owner = check.main().unwrap();
            let sampled = check.sample(NonZeroU64::new(current)).unwrap();
            assert_eq!(owner == sampled, current == 7);
            assert!(check.sample(NonZeroU64::new(7)).is_err());
            let result = Value::Int(i32::from(current == 7));
            assert!(check.verify(Value::Int(i32::from(current != 7))).is_err());
            assert!(check.verify(Value::Int(2)).is_err());
            assert!(check.verify(owner).is_err());
            check.returned = Some(result);
            assert_eq!(check.result(), Ok(result));
            assert!(check.result().is_err());
        }
    }
}
