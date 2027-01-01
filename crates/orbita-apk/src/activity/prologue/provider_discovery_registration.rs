//! A single object captures the owner, runs its parent, returns and only
//! then becomes visible to the Application's lifecycle registration list.
use super::*;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub(super) enum Phase {
    #[default]
    New,
    Captured,
    Parent,
    Base,
    Initialized,
    Returned,
    Registered,
}

impl Listener {
    pub(super) fn advance(&mut self, receiver: Value, before: Phase, after: Phase) -> Result<()> {
        if receiver != CHILD_LISTENER || self.phase != before || self.constructor.is_some() {
            return Err(Bad);
        }
        self.phase = after;
        Ok(())
    }

    fn capture(&mut self, actor: Value, field: u16, value: Value) -> Result<()> {
        if self.owner != value || self.outer.is_some() {
            return Err(Bad);
        }
        self.advance(actor, Phase::New, Phase::Captured)?;
        self.outer = Some((field, value));
        Ok(())
    }
}

impl Active {
    pub(in super::super) fn parent_call(&self) -> bool {
        self.listener
            .as_ref()
            .is_some_and(|l| matches!(l.phase, Phase::Parent | Phase::Base))
    }

    pub(in super::super) fn completed(&self, ty: u16, field: u16) -> Result<()> {
        let listener = self.listener.as_ref().ok_or(Bad)?;
        if !self.finished
            || !self.attached
            || listener.ty != ty
            || listener.phase != Phase::Registered
            || self.owner != Some(listener.owner)
            || listener.outer != Some((field, listener.owner))
        {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Event<'_> {
    pub(in super::super) fn owner_result(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let entry = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|init| init.eager.iter().find(|b| b.index == current))
            .ok_or(Bad)?;
        let action = entry.activation.as_ref().ok_or(Bad)?;
        let graph = entry.objects.as_ref().ok_or(Bad)?;
        let active = &r.probe.activation;
        let reg = action.registration.as_ref().ok_or(Bad)?;
        if active.getter != Some(action.getter) {
            return Err(Bad);
        }
        active.completed(action.listener_type, reg.field)?;
        r.probe
            .hooks
            .verify_second(r.uid, action.listener_type, reg.events)?;
        let pass = &mut r.probe.receiver.publication;
        match op {
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x62,
            }) if field == graph.singleton => {
                let id = *graph.ids.first().ok_or(Bad)?;
                let owner = r.probe.heap.read(id, field)?;
                if active.owner != Some(owner) {
                    return Err(Bad);
                }
                pass.begin(owner)?;
                frame.put(dst, owner);
                Ok(false)
            }
            Op::Return(Some(src)) => {
                pass.returned(frame.get(src)?, delegates::Passed::Loaded)?;
                Ok(true)
            }
            _ => Err(Error::Framework),
        }
    }

    pub(in super::super) fn registration_service(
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
        let entry = init.eager.iter().find(|b| b.index == current).ok_or(Bad)?;
        let hooks = entry.hooks.as_ref().ok_or(Bad)?;
        let action = entry.activation.as_ref().ok_or(Bad)?;
        let reg = action.registration.as_ref().ok_or(Bad)?;
        let active = &mut r.probe.activation;
        let listener = active.listener.as_mut().ok_or(Bad)?;
        let parent = entry.slot + 5;
        if listener.ty != action.listener_type
            || active.owner != Some(listener.owner)
            || active.attached
            || !r.probe.update.done
            || (slot != reg.slot && slot != parent)
        {
            return Err(Bad);
        }
        match (slot == parent, op) {
            (
                false,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if field == reg.field => {
                listener.capture(frame.get(actor)?, field, frame.get(register)?)?;
            }
            (
                false,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == reg.parent as usize && reg.parent == hooks.parent => {
                let actor = frame.get(args[0])?;
                listener.advance(actor, Phase::Captured, Phase::Parent)?;
                self.provider_frame(state, start, link.slot + parent, &[actor])?;
            }
            (
                true,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == hooks.base as usize && hooks.base == link.object_init => {
                listener.advance(frame.get(args[0])?, Phase::Parent, Phase::Base)?;
            }
            (true, Op::Return(None)) => {
                listener.advance(frame.get(0)?, Phase::Base, Phase::Initialized)?;
                return Ok(true);
            }
            (false, Op::Return(None)) => {
                listener.advance(frame.get(0)?, Phase::Initialized, Phase::Returned)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(in super::super) fn report_registration(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let entry = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|init| init.eager.iter().find(|b| b.index == current))
            .ok_or(Bad)?;
        let action = entry.activation.as_ref().ok_or(Bad)?;
        let hooks = entry.hooks.as_ref().ok_or(Bad)?;
        let reg = action.registration.as_ref().ok_or(Bad)?;
        self.probe
            .activation
            .completed(action.listener_type, reg.field)?;
        self.probe
            .hooks
            .verify_second(self.uid, action.listener_type, reg.events)?;
        writeln!(out,"APK prologue provider owner_listener={}/{} constructor={} calls={} steps={} captured={} parent={} register={} callbacks={} delivered=0",
            link.file,action.listener_type,action.listener,self.calls[reg.slot],self.steps[reg.slot],reg.field,reg.parent,reg.register,reg.events.len()).map_err(|_|Bad)?;
        if let Some(slot) = action.getter_slot {
            let trace = link.trace.as_ref().ok_or(Bad)?;
            let bundle = trace.bundle.as_ref().ok_or(Bad)?;
            let class = bundle.classes.get(current).ok_or(Bad)?;
            let calls = &bundle.initialize.as_ref().ok_or(Bad)?.launch;
            let graph = entry.objects.as_ref().ok_or(Bad)?;
            let map = self.helper.resolved.as_ref().ok_or(Bad)?;
            let active = self.bundle.visiting.as_ref().ok_or(Bad)?;
            let owner = self
                .probe
                .receiver_at(self.bundle.selected.ok_or(Bad)?, current)?
                .publication
                .confirm(map, current)?;
            if self.probe.activation.owner != Some(owner)
                || active.contains(&current)
                || self.calls[slot] != 2
                || self.steps[slot] != 2
            {
                return Err(Bad);
            }
            writeln!(out,"APK prologue provider accessor={}/{} calls={} steps={} singleton={} owner_type={} initializer={} remove={} visiting={} put={} cached={}",
                link.file,action.getter,self.calls[slot],self.steps[slot],graph.singleton,graph.owner,class.ty,calls.remove,active.len(),calls.put,map.len()).map_err(|_|Bad)?;
            if let Some(end) = trace.begin.closing.as_ref()
                && let Some(slot) = end.slot
            {
                let done = self
                    .probe
                    .completed
                    .iter()
                    .find(|d| d.index == current)
                    .ok_or(Bad)?;
                let name = done.launch.label()?;
                let step = self.trace.closed_at(done.depth + 1, name)?;
                if done.value != owner
                    || self
                        .calls
                        .get(slot..slot + 2)
                        .is_none_or(|v| v.contains(&0))
                {
                    return Err(Bad);
                }
                return writeln!(out,"APK prologue provider end={}/{} calls={} steps={} bridge={} calls={} steps={} service={} section={} ended_step={} returned={}/{}",
                    link.file,trace.lookup.end,self.calls[slot],self.steps[slot],end.api,self.calls[slot+1],self.steps[slot+1],
                    end.service,name.escape_default(),step,link.file,bundle.sites.target).map_err(|_|Bad);
            }
            return writeln!(
                out,
                "APK prologue provider waiting={}/{} {}->{}()V",
                link.file,
                trace.lookup.end,
                trace.lookup.trace.escape_default(),
                trace.begin.end_name.escape_default()
            )
            .map_err(|_| Bad);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            action.getter,
            hooks.owner.escape_default(),
            action.getter_name.escape_default(),
            action.getter_signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_captured_owner_requires_the_same_constructor_receiver() {
        let owner = Value::Object(7);
        let mut item = Listener {
            ty: 9,
            owner,
            constructor: None,
            phase: Phase::New,
            outer: None,
        };
        assert!(item.capture(owner, 4, owner).is_err());
        assert!(item.capture(CHILD_LISTENER, 4, Value::Object(8)).is_err());
        assert!(
            item.advance(CHILD_LISTENER, Phase::Captured, Phase::Parent)
                .is_err()
        );
        item.capture(CHILD_LISTENER, 4, owner).unwrap();
        assert!(item.capture(CHILD_LISTENER, 4, owner).is_err());
        assert_eq!(item.outer, Some((4, owner)));
    }
}
