//! Attach the next metadata provider to the already constructed
//! Application. New objects and locks are scoped to this event.
use super::*;
use crate::dex::bootstrap::Discovery;
use alloc::collections::BTreeSet;
#[path = "provider_discovery_bundle.rs"]
mod bundle;
#[path = "provider_discovery_helper.rs"]
mod helper;
#[path = "provider_discovery_initialize.rs"]
mod initialize;
#[path = "provider_discovery_trace.rs"]
mod trace;

const MAX_ACTIVE: usize = 4;
const LOCK: Value = Value::Object(usize::MAX - 16);
const HELPER: Value = Value::Object(usize::MAX - 17);
const SET: Value = Value::Object(usize::MAX - 18);
const MAP: Value = Value::Object(usize::MAX - 19);

#[derive(Default)]
pub(super) struct Runtime {
    instance: plain::Instance,
    receiver: Option<Value>,
    uid: u32,
    metadata: usize,
    helper: helper::Helper,
    looked_up: bool,
    waiting: Option<u16>,
    boxed: Option<(u16, Value)>,
    trace: trace::Lookup,
    bundle: bundle::Walk,
    probe: initialize::Probe,
    calls: Vec<usize>,
    steps: Vec<usize>,
}

impl Runtime {
    fn boundary(&self, method: u16) -> bool {
        match (self.waiting, self.boxed) {
            (Some(pending), None) => pending == method && !self.instance.completed(),
            (None, Some((returned, _))) => returned == method && self.instance.completed(),
            _ => false,
        }
    }
    pub(super) fn completed(&self) -> bool {
        self.instance.completed()
            && self.waiting.is_none()
            && self.bundle.finished
            && self.trace.finished()
            && self.boxed.is_some()
    }
    pub(super) fn calls(&self) -> usize {
        self.calls.iter().sum()
    }
    fn callback_context(&self, receiver: Value, uid: u32) -> Result<Value> {
        self.instance.private_authority(uid)?;
        if self.uid != uid || self.receiver != Some(receiver) || self.waiting.is_some() {
            return Err(Bad);
        }
        Ok(Value::Application)
    }
    fn app_context(&self, receiver: Value, uid: u32) -> Result<Value> {
        self.instance.private_authority(uid)?;
        if self.uid != uid || receiver != Value::Application || self.waiting.is_some() {
            return Err(Bad);
        }
        Ok(receiver)
    }
}

impl Event<'_> {
    pub(super) fn discovery_provider(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
    ) -> Result<()> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        if state.discovery.is_some()
            || state.completed() != link.index
            || link.slot != state.calls.len() + 2 * state.plain.len()
        {
            return Err(Bad);
        }
        let receiver = plain::Instance::receiver(link.index.checked_sub(2).ok_or(Bad)?)?;
        let mut runtime = alloc::boxed::Box::<Runtime>::default();
        let count = start
            .process_methods()
            .len()
            .checked_sub(link.slot)
            .ok_or(Bad)?;
        if !(5..=Discovery::MAX_METHODS).contains(&count) {
            return Err(Error::Limit);
        }
        runtime.calls = vec![0; count.max(12)];
        runtime.steps = vec![0; count.max(12)];
        runtime.receiver = Some(receiver);
        state.discovery = Some(runtime);
        self.provider_frame(state, start, link.slot, &[receiver])?;
        let context = self.checked_context()?;
        let (_, authority, count) = context
            .loader
            .providers
            .as_ref()
            .and_then(|p| p.discovery_details(link.index))
            .ok_or(Bad)?;
        let uid = context.source.uid;
        if state.attachment.as_ref().ok_or(Bad)?.uid != uid {
            return Err(Bad);
        }
        let runtime = state.discovery.as_mut().ok_or(Bad)?;
        runtime.instance.bind(uid, authority, false, false)?;
        runtime.uid = uid;
        runtime.metadata = count;
        self.provider_frame(state, start, link.slot + 1, &[receiver])
    }

    pub(super) fn discovery_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
        cost: usize,
    ) -> Result<bool> {
        if frame.result.is_some()
            != (matches!(op, Op::Result(_)) || slot == 11 && matches!(op, Op::WideResult(_)))
        {
            return Err(Bad);
        }
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let uid = self.checked_context()?.source.uid;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        if r.waiting.is_some() || slot >= r.calls.len() || slot >= r.steps.len() {
            return Err(Bad);
        }
        r.calls[slot] += 1;
        r.steps[slot] += cost;
        if slot > 0 {
            r.instance.private_authority(uid)?;
        }
        match (slot, op) {
            (
                0,
                Op::Invoke {
                    target: Call::ProviderInit,
                    argc: 1,
                    args,
                },
            ) => {
                r.instance
                    .base(frame.get(args[0])?, r.receiver.ok_or(Bad)?)?;
            }
            (0, Op::Return(None)) => {
                r.instance.finish()?;
                return Ok(true);
            }
            (1 | 4, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.context) => {
                frame.result = Some(r.callback_context(frame.get(args[0])?, uid)?);
            }
            (
                1 | 4,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.application) => {
                frame.result = Some(r.app_context(frame.get(args[0])?, uid)?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.factory) => {
                let context = r.app_context(frame.get(args[0])?, uid)?;
                if r.looked_up || r.calls[2..].iter().any(|&n| n != 0) {
                    return Err(Bad);
                }
                r.helper.prepare(link)?;
                self.provider_frame(state, start, link.slot + 2, &[])?;
                if let Err(error) = self.provider_frame(state, start, link.slot + 3, &[context]) {
                    // A failed event retains neither an owned monitor nor
                    // a partially constructed initializer in the class path.
                    state.discovery.as_mut().ok_or(Bad)?.helper.cancel();
                    return Err(error);
                }
                let r = state.discovery.as_mut().ok_or(Bad)?;
                let value = r.helper.take_result()?;
                r.looked_up = true;
                frame.result = Some(value);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.start)
                && r.looked_up
                && frame.get(args[0])? == HELPER
                && r.helper.bound(link)? =>
            {
                // The caller is suspended at the actual virtual invoke.
                // No continuation to a boolean return without this body.
                if link.trace.is_some() {
                    self.provider_frame(state, start, link.slot + 5, &[HELPER])?;
                    let r = state.discovery.as_ref().ok_or(Bad)?;
                    if r.waiting.is_none() {
                        return r.trace.finished().then_some(false).ok_or(Bad);
                    }
                    return Ok(true);
                }
                r.waiting = Some(link.start);
                return Ok(true);
            }
            (1, Op::Return(Some(src)))
                if r.trace.finished()
                    && r.bundle.finished
                    && r.waiting.is_none()
                    && r.boxed.is_some() =>
            {
                r.instance.created(frame.get(src)?)?;
                return Ok(true);
            }
            (9.., _) if slot < Discovery::MAX_METHODS => {
                return self.initialize_service(state, start, slot, op, frame);
            }
            (8, _) => return self.bundle_service(state, start, op, frame),
            (5..=7, _) => return self.lookup_service(state, start, slot, op, frame),
            (2..=4, _) => return self.helper_service(state, start, slot, op, frame),
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl State {
    pub(super) fn report_discovery(
        &self,
        start: &ProviderStart,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let Some(link) = &start.discovery else {
            return self.discovery.is_none().then_some(()).ok_or(Bad);
        };
        let r = self.discovery.as_ref().ok_or(Bad)?;
        let authority = r
            .instance
            .private_authority(self.attachment.as_ref().ok_or(Bad)?.uid)?;
        if !r.looked_up
            || self.completed() != link.index + usize::from(r.completed())
            || (!r.completed() && r.waiting != Some(r.pending_method(link)?))
            || r.calls[..5].contains(&0)
            || !r.helper.connected(link)?
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider metadata_owner={}/{} init={} calls={} steps={} uid={} authority={} metadata={} inherited_attach=true",
            link.file,link.ty,link.init,r.calls[0],r.steps[0],r.uid,authority.escape_default(),r.metadata).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider onCreate={} calls={} steps={} getContext={} getApplicationContext={} invoking={}/{}",
            link.create,r.calls[1],r.steps[1],link.context,link.application,link.file,link.factory).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider class={}/{} clinit={} calls={} steps={} lock={} factory={} calls={} steps={} instance={} monitor_held=false",
            link.file,link.helper,link.clinit,r.calls[2],r.steps[2],link.lock,link.factory,r.calls[3],r.steps[3],link.instance).map_err(|_|Bad)?;
        let action = if r.completed() {
            "returned"
        } else if link.trace.is_some() {
            "invoking"
        } else {
            "waiting"
        };
        writeln!(out,"APK prologue provider constructor={} calls={} steps={} context={} set={} map={} {action}={}/{} {}->{}()V",
            link.constructor,r.calls[4],r.steps[4],link.context_field,link.collections[0].2,link.collections[1].2,
            link.file,link.start,link.target.escape_default(),link.name.escape_default()).map_err(|_|Bad)?;
        r.report_lookup(link, out)?;
        if r.completed() {
            let cache = r.helper.resolved.as_ref().ok_or(Bad)?;
            r.probe
                .exhausted(r.helper.discovered.as_ref().ok_or(Bad)?, cache)?;
            let sites = &link
                .trace
                .as_ref()
                .and_then(|t| t.bundle.as_ref())
                .and_then(|b| b.initialize.as_ref())
                .ok_or(Bad)?
                .launch;
            writeln!(out,"APK prologue provider returned={}/{} result={} cache_get={} hits={} cached={} visiting={} startup_ended_step={}",link.file,link.create,r.instance.result()?,sites.get,r.probe.hits(),cache.len(),r.bundle.visiting.as_ref().ok_or(Bad)?.len(),r.trace.ended()?).map_err(|_|Bad)?;
        }
        Ok(())
    }
}
