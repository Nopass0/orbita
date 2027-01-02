//! Construct the exact class selected by the signed bytecode. Publication
//! requires both `Object.<init>` and the return of the real constructor.
//! Dispatch through the declared interface only after a checked cast.
use super::*;
use bundle::{VISITING, token};
#[path = "provider_discovery_publication.rs"]
mod publication;
pub(super) use publication::Passed;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Phase {
    #[default]
    Vacant,
    Allocated,
    Base,
    Published,
    Cast,
    Invoked,
    Returned,
}

#[derive(Default)]
pub(super) struct Receiver {
    owner: usize,
    phase: Phase,
    list: Option<Dependencies>,
    pub(super) publication: publication::Publication,
}

// The only constructors of these immutable lists are emptyList() and
// singletonList(). Keep iterator identity and progress local to each call.
struct Dependencies {
    list: Value,
    iterator: Value,
    child: Option<usize>,
    open: bool,
    read: bool,
    checked: bool,
    exhausted: bool,
}
impl Dependencies {
    fn new(owner: usize, child: Option<usize>, argument: Option<Value>) -> Result<Self> {
        if owner >= 16 || child.map(token).transpose()? != argument {
            return Err(Bad);
        }
        Ok(Self {
            list: Value::Object(usize::MAX - 112 - owner),
            iterator: Value::Object(usize::MAX - 128 - owner),
            child,
            open: false,
            read: false,
            checked: false,
            exhausted: false,
        })
    }
    fn is_empty(&self, object: Value) -> Result<bool> {
        (self.list == object)
            .then_some(self.child.is_none())
            .ok_or(Bad)
    }
    fn iterator(&mut self, object: Value) -> Result<Value> {
        if self.list != object || self.open {
            return Err(Bad);
        }
        self.open = true;
        Ok(self.iterator)
    }
    fn has_next(&mut self, object: Value) -> Result<bool> {
        if self.iterator != object || !self.open {
            return Err(Bad);
        }
        self.exhausted = self.read || self.child.is_none();
        Ok(!self.exhausted)
    }
    fn next(&mut self, object: Value) -> Result<Value> {
        if !self.has_next(object)? {
            return Err(Bad);
        }
        self.read = true;
        token(self.child.ok_or(Bad)?)
    }
    fn cast(&mut self, class: Value) -> Result<()> {
        if !self.read || self.checked || token(self.child.ok_or(Bad)?)? != class {
            return Err(Bad);
        }
        self.checked = true;
        Ok(())
    }
    fn ready(&self, map: &BTreeMap<usize, Value>) -> bool {
        self.child
            .is_none_or(|child| self.checked && self.exhausted && map.contains_key(&child))
    }
    fn selected(&self, class: Value) -> Result<usize> {
        let child = self.child.ok_or(Bad)?;
        if !self.checked || token(child)? != class {
            return Err(Bad);
        }
        Ok(child)
    }
}

impl Receiver {
    pub(super) fn started(&self) -> bool {
        self.phase != Phase::Vacant
    }
    pub(super) fn allocate(&mut self, owner: usize) -> Result<Value> {
        if self.started() || owner >= 16 {
            return Err(Bad);
        }
        self.owner = owner;
        self.phase = Phase::Allocated;
        Ok(self.object())
    }
    pub(super) fn object(&self) -> Value {
        Value::Object(usize::MAX - 96 - self.owner)
    }
    fn check(&self, owner: usize, phase: Phase) -> Result<()> {
        if self.owner != owner || self.phase != phase {
            return Err(Bad);
        }
        Ok(())
    }
    fn advance(&mut self, owner: usize, value: Value, from: Phase, to: Phase) -> Result<()> {
        self.check(owner, from)?;
        if value != self.object() {
            return Err(Bad);
        }
        self.phase = to;
        Ok(())
    }
    pub(super) fn captured(&self, owner: usize) -> Result<Value> {
        self.check(owner, Phase::Returned)?;
        Ok(self.object())
    }
    pub(super) fn published(&self, owner: usize) -> Result<Value> {
        self.check(owner, Phase::Published)?;
        Ok(self.object())
    }
    fn collection(
        &mut self,
        owner: usize,
        child: Option<usize>,
        parameter: Option<Value>,
    ) -> Result<Value> {
        self.check(owner, Phase::Invoked)?;
        if self.list.is_some() {
            return Err(Bad);
        }
        let list = Dependencies::new(owner, child, parameter)?;
        let id = list.list;
        self.list = Some(list);
        Ok(id)
    }
    fn finish(&mut self, owner: usize, value: Value) -> Result<()> {
        self.check(owner, Phase::Invoked)?;
        if self.list.as_ref().ok_or(Bad)?.list != value {
            return Err(Bad);
        }
        self.phase = Phase::Returned;
        Ok(())
    }
    fn returned(&mut self, owner: usize) -> Result<&mut Dependencies> {
        self.check(owner, Phase::Returned)?;
        self.list.as_mut().ok_or(Bad)
    }
}

impl Event<'_> {
    pub(super) fn delegate_body(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let init = bundle.initialize.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let binding = init
            .delegates
            .as_ref()
            .and_then(|b| b.get(current))
            .ok_or(Bad)?;
        if !r.bundle.visiting.as_ref().ok_or(Bad)?.contains(&current) {
            return Err(Bad);
        }
        let receiver = &mut r.probe.receiver;
        if slot == 12 + 2 * bundle.classes.len() + current {
            let bridge = init
                .bridges
                .as_ref()
                .and_then(|bridges| bridges.get(current))
                .ok_or(Bad)?;
            match op {
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    if value != receiver.publication.value(Passed::Typed)? {
                        return Err(Bad);
                    }
                    frame.put(dst, value);
                    return Ok(false);
                }
                Op::Return(Some(src)) => {
                    receiver
                        .publication
                        .returned(frame.get(src)?, Passed::Typed)?;
                    return Ok(true);
                }
                _ => {}
            }
            let Op::Invoke {
                target: Call::Local(target),
                argc: 2,
                args,
            } = op
            else {
                return Err(Bad);
            };
            receiver.check(current, Phase::Returned)?;
            if frame.ip != 1
                || target != usize::from(bridge.target)
                || frame.get(args[0])? != receiver.object()
                || frame.get(args[1])? != Value::Application
                || !receiver
                    .returned(current)?
                    .ready(r.helper.resolved.as_ref().ok_or(Bad)?)
                || r.calls[slot] != 1
            {
                return Err(Bad);
            }
            if let Some(next) = init.eager.iter().find(|b| b.index == current) {
                let object = receiver.object();
                r.probe.eager.start(current, object)?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + next.slot,
                    &[object, Value::Application],
                )?;
                let r = state.discovery.as_ref().ok_or(Bad)?;
                if r.waiting.is_none() {
                    frame.result = Some(r.probe.receiver.publication.value(Passed::Typed)?);
                    return Ok(false);
                }
            } else if let Some(deferred) = &bridge.deferred {
                let object = receiver.object();
                r.probe.deferred.begin(
                    current,
                    deferred.allowance,
                    &mut self.capacity,
                    &mut self.fuel,
                )?;
                self.provider_frame(
                    state,
                    start,
                    link.slot + deferred.slot,
                    &[object, Value::Application],
                )?;
                let r = state.discovery.as_ref().ok_or(Bad)?;
                if r.waiting.is_none() {
                    let value = r.probe.receiver.publication.value(Passed::Typed)?;
                    if r.boxed != Some((deferred.boxed, value)) {
                        return Err(Bad);
                    }
                    frame.result = Some(value);
                    return Ok(false);
                }
            } else {
                r.waiting = Some(bridge.target);
            }
            return Ok(true);
        }
        match (slot.checked_sub(12 + current * 2), op) {
            (
                Some(0),
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(binding.base) && binding.base == link.object_init => {
                receiver.advance(current, frame.get(args[0])?, Phase::Allocated, Phase::Base)?;
            }
            (Some(0), Op::Return(None)) => {
                receiver.advance(current, frame.get(0)?, Phase::Base, Phase::Published)?;
                return Ok(true);
            }
            (Some(1), Op::Class(dst, class)) => {
                receiver.check(current, Phase::Invoked)?;
                let index = binding.child.ok_or(Bad)?;
                let expected = token(index)?;
                if expected != Value::Class(class)
                    || !bundle.classes.get(index).is_some_and(|c| c.implements)
                {
                    return Err(Bad);
                }
                frame.put(dst, expected);
            }
            (
                Some(1),
                Op::Invoke {
                    target: Call::Local(id),
                    argc,
                    args,
                },
            ) if id == usize::from(binding.collection) => {
                let parameter = match argc {
                    0 => None,
                    1 => Some(frame.get(args[0])?),
                    _ => return Err(Bad),
                };
                frame.result = Some(receiver.collection(current, binding.child, parameter)?);
            }
            (Some(1), Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            (Some(1), Op::Return(Some(src))) => {
                receiver.finish(current, frame.get(src)?)?;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    pub(super) fn delegate_call(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let init = bundle.initialize.as_ref().ok_or(Bad)?;
        let sites = &init.launch;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let binding = init
            .delegates
            .as_ref()
            .and_then(|b| b.get(current))
            .ok_or(Bad)?;
        if r.probe.receiver.inserted() {
            let trace = link.trace.as_ref().ok_or(Bad)?;
            let object = r
                .probe
                .receiver
                .publication
                .confirm(r.helper.resolved.as_ref().ok_or(Bad)?, current)?;
            let depth = r.probe.parents.len() + 1;
            let label = r.probe.launch.label()?;
            return match op {
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                } if id == usize::from(trace.lookup.end) => {
                    if let Some(at) = trace.begin.closing.as_ref().and_then(|c| c.slot) {
                        r.trace.request_end(depth, label)?;
                        self.provider_frame(state, start, link.slot + at, &[])?;
                        Ok(false)
                    } else {
                        r.waiting = Some(trace.lookup.end);
                        Ok(true)
                    }
                }
                Op::Return(Some(src)) if frame.get(src)? == object => {
                    r.trace.closed_at(depth, label)?;
                    r.probe.resume(current, object)?;
                    Ok(true)
                }
                _ => Err(Bad),
            };
        }
        if r.probe.receiver.publishing() {
            return r.publish_service(link, op, frame, current);
        }
        let receiver = &mut r.probe.receiver;
        if !r.bundle.visiting.as_ref().ok_or(Bad)?.contains(&current) {
            return Err(Bad);
        }
        match op {
            Op::Startup(StartupOp::Cast { object, interface })
                if interface == bundle.sites.literal
                    && bundle.classes.get(current).is_some_and(|c| c.implements) =>
            {
                receiver.advance(current, frame.get(object)?, Phase::Published, Phase::Cast)?;
            }
            Op::Startup(StartupOp::Cast { object, interface })
                if interface == bundle.sites.cast_class =>
            {
                receiver.returned(current)?.cast(frame.get(object)?)?;
            }
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver: owner,
                field,
            }) if [link.context_field, link.collections[1].2].contains(&field)
                && frame.get(owner)? == HELPER =>
            {
                frame.put(dst, r.helper.read(field)?);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let id = u16::try_from(id).map_err(|_| Bad)?;
                let object = frame.get(args[0])?;
                if id == sites.dependencies && argc == 1 {
                    receiver.advance(current, object, Phase::Cast, Phase::Invoked)?;
                    self.provider_frame(state, start, link.slot + 13 + 2 * current, &[object])?;
                    let r = state.discovery.as_mut().ok_or(Bad)?;
                    frame.result = Some(r.probe.receiver.returned(current)?.list);
                    return Ok(false);
                }
                let instance = receiver.object();
                let list = receiver.returned(current)?;
                let value = match argc {
                    1 if id == sites.empty => Value::Int(i32::from(list.is_empty(object)?)),
                    1 if id == sites.iterator => list.iterator(object)?,
                    1 if id == bundle.sites.has_next => {
                        Value::Int(i32::from(list.has_next(object)?))
                    }
                    1 if id == bundle.sites.next => list.next(object)?,
                    2 if id == sites.has && object == MAP => {
                        let child = list.selected(frame.get(args[1])?)?;
                        Value::Int(i32::from(
                            r.helper.resolved.as_ref().ok_or(Bad)?.contains_key(&child),
                        ))
                    }
                    3 if id == bundle.sites.target
                        && object == HELPER
                        && frame.get(args[2])? == VISITING =>
                    {
                        let child = list.selected(frame.get(args[1])?)?;
                        if !bundle.classes.get(child).is_some_and(|c| c.implements)
                            || r.helper.resolved.as_ref().ok_or(Bad)?.contains_key(&child)
                        {
                            return Err(Bad);
                        }
                        // The metadata pass ran Class.forName for these
                        // classes. Stop at this invoke if a separate class
                        // initialization or cycle handler is still required.
                        if !r.helper.discovered.as_ref().ok_or(Bad)?.contains(&child)
                            || r.bundle.visiting.as_ref().ok_or(Bad)?.contains(&child)
                        {
                            r.waiting = Some(id);
                            return Ok(true);
                        }
                        r.probe.descend(current, child)?;
                        self.provider_frame(
                            state,
                            start,
                            link.slot + 9,
                            &[HELPER, token(child)?, VISITING],
                        )?;
                        let r = state.discovery.as_ref().ok_or(Bad)?;
                        if r.waiting.is_some() {
                            return Ok(true);
                        }
                        let done = r.probe.completed.last().ok_or(Bad)?;
                        if r.probe.current(r.bundle.selected.ok_or(Bad)?) != current
                            || done.index != child
                            || r.helper.resolved.as_ref().ok_or(Bad)?.get(&child)
                                != Some(&done.value)
                        {
                            return Err(Bad);
                        }
                        // This invoke has no move-result in its caller.
                        return Ok(false);
                    }
                    2 if id == sites.create
                        && object == instance
                        && frame.get(args[1])? == Value::Application
                        && list.ready(r.helper.resolved.as_ref().ok_or(Bad)?) =>
                    {
                        if init.bridges.is_some() {
                            self.provider_frame(
                                state,
                                start,
                                link.slot + 12 + 2 * bundle.classes.len() + current,
                                &[object, Value::Application],
                            )?;
                            let r = state.discovery.as_ref().ok_or(Bad)?;
                            if r.waiting.is_none() {
                                frame.result =
                                    Some(r.probe.receiver.publication.value(Passed::Bridge)?);
                                return Ok(false);
                            }
                        } else {
                            r.waiting = Some(binding.create);
                        }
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
// The bridge executes one service at entry. A completed bridge has
// also transferred the result and returned the same reference.
fn bridge_counts(
    calls: &[usize],
    steps: &[usize],
    resolved: &BTreeMap<usize, Value>,
    active: Option<usize>,
) -> Result<()> {
    if calls.len() != steps.len()
        || resolved.keys().any(|&index| index >= calls.len())
        || active.is_some_and(|index| index >= calls.len() || resolved.contains_key(&index))
    {
        return Err(Bad);
    }
    for (index, (&calls, &steps)) in calls.iter().zip(steps.iter()).enumerate() {
        let expected = if resolved.contains_key(&index) {
            3
        } else {
            usize::from(active == Some(index))
        };
        if calls != expected || steps != expected {
            return Err(Bad);
        }
    }
    Ok(())
}

impl Runtime {
    pub(in super::super) fn pending_method(&self, link: &Discovery) -> Result<u16> {
        let Some(trace) = link.trace.as_ref() else {
            return Ok(link.start);
        };
        let Some(bundle) = trace.bundle.as_ref() else {
            return Ok(trace.lookup.target);
        };
        let Some(init) = bundle.initialize.as_ref() else {
            return Ok(bundle.sites.target);
        };
        if init.reflect.is_none() {
            return Ok(init.wrapper.fallback);
        }
        let current = self.probe.current(self.bundle.selected.ok_or(Bad)?);
        let Some(bindings) = &init.delegates else {
            return bundle
                .classes
                .get(current)
                .and_then(|c| c.constructor)
                .ok_or(Bad);
        };
        let binding = bindings.get(current).ok_or(Bad)?;
        let receiver = &self.probe.receiver;
        receiver.check(current, Phase::Returned)?;
        let list = receiver.list.as_ref().ok_or(Bad)?;
        if list.child != binding.child {
            return Err(Bad);
        }
        if receiver.inserted() {
            receiver
                .publication
                .confirm(self.helper.resolved.as_ref().ok_or(Bad)?, current)?;
            return Ok(trace.lookup.end);
        }
        if let Some(child) = list.child {
            list.selected(token(child)?)?;
            if !list.ready(self.helper.resolved.as_ref().ok_or(Bad)?) {
                return Ok(bundle.sites.target);
            }
        }
        if let Some(bridges) = &init.bridges {
            if let Some(next) = init.eager.iter().find(|b| b.index == current) {
                self.probe.eager.ready(current)?;
                if let Some(hooks) = &next.hooks {
                    self.probe
                        .hooks
                        .completed(self.uid, hooks.callback, hooks.events)?;
                    if let Some(action) = &next.activation {
                        let target = self.probe.activation.pending(action.dispatch)?;
                        if let Some(g) = action.guard.as_ref() {
                            return self.probe.thread.pending(
                                g.factory,
                                g.getter,
                                g.predicate,
                                g.update,
                                self.probe.update.waiting,
                                self.probe.activation.listener_waiting(),
                            );
                        }
                        return Ok(target);
                    }
                    Ok(hooks.next)
                } else {
                    Ok(next.dispatch)
                }
            } else {
                let bridge = bridges.get(current).ok_or(Bad)?;
                if let Some(b) = &bridge.deferred {
                    if let Some(g) = b.setup.as_ref() {
                        if let Some(f) = b.factory.as_ref() {
                            return self.probe.deferred.pending_factory(
                                current,
                                g.initialize,
                                b.context,
                                f.constructor,
                                if let Some(a) = b.resume.as_ref() {
                                    self.probe.deferred.pending_delay()?;
                                    Some(a.pending())
                                } else {
                                    b.instance.as_ref().map(|i| i.pending())
                                },
                                b.instance.as_ref().is_some_and(|i| i.publishes()),
                            );
                        }
                        return self
                            .probe
                            .deferred
                            .configured(current, g.initialize, b.context);
                    }
                    return self.probe.deferred.waiting(
                        current,
                        b.constructor,
                        b.parent,
                        b.context,
                    );
                }
                Ok(bridge.target)
            }
        } else {
            Ok(binding.create)
        }
    }

    pub(super) fn report_delegates(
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
        let first = self.bundle.selected.ok_or(Bad)?;
        let visiting = self.bundle.visiting.as_ref().ok_or(Bad)?;
        if !self.probe.visiting(first, visiting) {
            return Err(Bad);
        }
        let bindings = init.delegates.as_ref().ok_or(Bad)?;
        let bridges = 12 + 2 * bindings.len();
        let resolved = self.helper.resolved.as_ref().ok_or(Bad)?;
        if resolved.keys().any(|k| visiting.contains(k)) {
            return Err(Bad);
        }
        if self
            .calls
            .get(12..bridges)
            .ok_or(Bad)?
            .iter()
            .enumerate()
            .any(|(n, &count)| {
                (visiting.contains(&(n / 2)) || resolved.contains_key(&(n / 2))) != (count != 0)
            })
        {
            return Err(Bad);
        }
        if let Some(targets) = &init.bridges {
            let receiver = &self.probe.receiver;
            let pending = (!receiver.inserted()
                && receiver.list.as_ref().is_some_and(|l| l.ready(resolved)))
            .then(|| self.probe.current(first));
            let slots = bridges..bridges + targets.len();
            bridge_counts(
                self.calls.get(slots.clone()).ok_or(Bad)?,
                self.steps.get(slots).ok_or(Bad)?,
                resolved,
                pending,
            )?;
        }
        for depth in 0..self.probe.records() {
            let (current, receiver, _) = self.probe.activation(first, depth)?;
            let binding = bindings.get(current).ok_or(Bad)?;
            let constructor = bundle
                .classes
                .get(current)
                .and_then(|c| c.constructor)
                .ok_or(Bad)?;
            let offset = 12 + 2 * current;
            receiver.check(current, Phase::Returned)?;
            let list = receiver.list.as_ref().ok_or(Bad)?;
            if list.child != binding.child {
                return Err(Bad);
            }
            writeln!(out,"APK prologue provider getDeclaredConstructor={} newInstance={} visiting={} constructor={}/{} calls={} steps={} base={} published=true",
                init.launch.constructor,init.launch.invoke,depth+1,link.file,constructor,self.calls[offset],self.steps[offset],binding.base).map_err(|_|Bad)?;
            writeln!(out,"APK prologue provider interface={} dependencies={}/{} calls={} steps={} collection={} size={}",
                init.launch.dependencies,link.file,binding.dependencies,self.calls[offset+1],self.steps[offset+1],binding.collection,usize::from(binding.child.is_some())).map_err(|_|Bad)?;
            if let Some(index) = binding.child {
                list.selected(token(index)?)?;
                let class = bundle.classes.get(index).ok_or(Bad)?;
                let action = if list.ready(resolved) {
                    if self.probe.activation(first, depth + 1)?.0 != index {
                        return Err(Bad);
                    }
                    "returned"
                } else if depth < self.probe.parents.len() {
                    if self.probe.parents.get(depth).ok_or(Bad)?.child != index {
                        return Err(Bad);
                    }
                    "invoking"
                } else {
                    "waiting"
                };
                writeln!(out,"APK prologue provider dependency={}/{} {} {action}={}/{} {}(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;",
                    link.file,class.ty,class.name.escape_default(),link.file,bundle.sites.target,bundle.sites.name.escape_default()).map_err(|_|Bad)?;
            }
        }
        for depth in (0..self.probe.records()).rev() {
            let (current, receiver, _) = self.probe.activation(first, depth)?;
            let binding = bindings.get(current).ok_or(Bad)?;
            if !receiver.list.as_ref().ok_or(Bad)?.ready(resolved) {
                continue;
            }
            if let Some(targets) = &init.bridges {
                let target = targets.get(current).ok_or(Bad)?;
                let slot = bridges + current;
                let eager = init.eager.iter().find(|b| b.index == current);
                let action = if receiver.inserted() {
                    receiver.publication.confirm(resolved, current)?;
                    "returned"
                } else if eager.is_some() || target.deferred.is_some() {
                    "invoking"
                } else {
                    "waiting"
                };
                writeln!(out,"APK prologue provider interface={} bridge={}/{} calls={} steps={} {action}={}/{} (Landroid/content/Context;){}",
                    init.launch.create,link.file,binding.create,self.calls[slot],self.steps[slot],link.file,target.target,target.result.escape_default()).map_err(|_|Bad)?;
                if target.deferred.is_some() {
                    self.report_deferred(link, current, out)?;
                }
                if let Some(next) = eager {
                    self.probe.eager.ready(current)?;
                    let slot = next.slot;
                    if self.calls.get(slot..slot + 2).ok_or(Bad)?.contains(&0) {
                        return Err(Bad);
                    }
                    writeln!(out,"APK prologue provider typed={} calls={} steps={} reused={} getClass={} membership={} calls={} steps={} discovered=true",
                        target.target,self.calls[slot],self.steps[slot],next.factory,next.class_of,next.check,self.calls[slot+1],self.steps[slot+1]).map_err(|_|Bad)?;
                    if next.hooks.is_some() {
                        self.report_hooks(link, current, out)?;
                        continue;
                    }
                    writeln!(
                        out,
                        "APK prologue provider waiting={}/{} {}->{}(Landroid/content/Context;)V",
                        link.file,
                        next.dispatch,
                        next.owner.escape_default(),
                        next.name.escape_default()
                    )
                    .map_err(|_| Bad)?;
                }
            } else {
                writeln!(out,"APK prologue provider interface={} waiting={}/{} (Landroid/content/Context;)Ljava/lang/Object;",
                    init.launch.create,link.file,self.pending_method(link)?).map_err(|_|Bad)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_listener_captures_only_the_completed_receiver_during_its_constructor()
     {
        let mut heap = heap::Heap::default();
        let mut receiver = Receiver {
            owner: 3,
            phase: Phase::Invoked,
            ..Receiver::default()
        };
        let listener = heap.allocate(16).unwrap();
        assert!(
            heap.capture_initializer(listener, 10, &receiver, 3)
                .is_err()
        );
        heap.enter(30, Some(listener)).unwrap();
        assert!(
            heap.capture_initializer(listener, 10, &receiver, 3)
                .is_err()
        );
        receiver.phase = Phase::Returned;
        assert!(
            heap.capture_initializer(listener, 10, &receiver, 4)
                .is_err()
        );
        heap.capture_initializer(listener, 10, &receiver, 3)
            .unwrap();
        assert!(
            heap.capture_initializer(listener, 11, &receiver, 3)
                .is_err()
        );
        assert!(heap.value(listener, 10).is_err());
        heap.platform(16, "Ljava/lang/Object;", &[listener])
            .unwrap();
        assert_eq!(heap.value(listener, 10), Ok(receiver.object()));
        assert!(
            heap.capture_initializer(listener, 11, &receiver, 3)
                .is_err()
        );
        heap.finish(30).unwrap();
        assert!(
            heap.capture_initializer(listener, 11, &receiver, 3)
                .is_err()
        );
    }

    #[test]
    fn provider_initialization_report_counts_all_bridge_returns_and_the_resumed_caller() {
        let mut map = BTreeMap::new();
        assert_eq!(bridge_counts(&[0, 1], &[0, 1], &map, Some(1)), Ok(()));
        assert!(bridge_counts(&[0, 3], &[0, 3], &map, Some(1)).is_err());
        map.insert(1, Value::Object(8));
        assert_eq!(bridge_counts(&[0, 3], &[0, 3], &map, None), Ok(()));
        assert_eq!(bridge_counts(&[1, 3], &[1, 3], &map, Some(0)), Ok(()));
        for calls in [[0, 1], [1, 1], [0, 3], [3, 1], [1, 2], [1, 4]] {
            assert!(bridge_counts(&calls, &[1, 3], &map, Some(0)).is_err());
            assert!(bridge_counts(&[1, 3], &calls, &map, Some(0)).is_err());
        }
        assert!(bridge_counts(&[0, 3], &[0, 3], &map, Some(1)).is_err());
        assert!(bridge_counts(&[1], &[1], &map, Some(0)).is_err());
    }

    #[test]
    fn provider_initialization_completed_dependency_needs_cast_cache_and_iterator_end() {
        let key = token(1).unwrap();
        let map = BTreeMap::from([(1, Value::Object(14))]);
        let mut list = Dependencies::new(0, Some(1), Some(key)).unwrap();
        let iter = list.iterator(list.list).unwrap();
        assert_eq!(list.next(iter), Ok(key));
        assert!(!list.ready(&map));
        list.cast(key).unwrap();
        assert!(!list.ready(&map));
        assert_eq!(list.has_next(iter), Ok(false));
        assert!(!list.ready(&BTreeMap::new()));
        assert!(list.ready(&map));
    }

    #[test]
    fn provider_initialization_publishes_after_the_selected_constructor_returns() {
        let mut receiver = Receiver::default();
        assert!(receiver.allocate(16).is_err());
        let object = receiver.allocate(1).unwrap();
        assert!(receiver.allocate(1).is_err());
        assert!(receiver.published(1).is_err());
        assert!(
            receiver
                .advance(0, object, Phase::Allocated, Phase::Base)
                .is_err()
        );
        assert!(
            receiver
                .advance(1, HELPER, Phase::Allocated, Phase::Base)
                .is_err()
        );
        assert!(
            receiver
                .advance(1, object, Phase::Base, Phase::Published)
                .is_err()
        );
        receiver
            .advance(1, object, Phase::Allocated, Phase::Base)
            .unwrap();
        assert!(receiver.published(1).is_err());
        receiver
            .advance(1, object, Phase::Base, Phase::Published)
            .unwrap();
        assert_eq!(receiver.published(1), Ok(object));
        assert!(receiver.published(2).is_err());
        assert!(
            receiver
                .advance(1, object, Phase::Cast, Phase::Invoked)
                .is_err()
        );
        receiver
            .advance(1, object, Phase::Published, Phase::Cast)
            .unwrap();
        receiver
            .advance(1, object, Phase::Cast, Phase::Invoked)
            .unwrap();
        assert!(receiver.collection(1, Some(2), Some(object)).is_err());
        let list = receiver
            .collection(1, Some(2), Some(token(2).unwrap()))
            .unwrap();
        assert!(
            receiver
                .collection(1, Some(2), Some(token(2).unwrap()))
                .is_err()
        );
        assert!(receiver.returned(1).is_err());
        assert!(receiver.finish(1, object).is_err());
        receiver.finish(1, list).unwrap();
        assert_eq!(receiver.returned(1).unwrap().list, list);
        assert!(receiver.returned(0).is_err());
        assert!(Receiver::default().published(1).is_err());
    }
    #[test]
    fn provider_initialization_dependency_iterator_checks_class_and_exhaustion() {
        let child = token(0).unwrap();
        let mut list = Dependencies::new(1, Some(0), Some(child)).unwrap();
        assert!(list.next(list.iterator).is_err());
        assert!(list.cast(child).is_err());
        assert_eq!(list.is_empty(list.list), Ok(false));
        let iter = list.iterator(list.list).unwrap();
        assert!(list.iterator(list.list).is_err());
        assert!(list.has_next(list.list).is_err());
        assert_eq!(list.has_next(iter), Ok(true));
        assert_eq!(list.next(iter), Ok(child));
        assert_eq!(list.has_next(iter), Ok(false));
        assert!(list.next(iter).is_err());
        assert!(list.selected(child).is_err());
        assert!(list.cast(token(1).unwrap()).is_err());
        list.cast(child).unwrap();
        assert_eq!(list.selected(child), Ok(0));
        assert!(list.selected(token(1).unwrap()).is_err());
    }
    #[test]
    fn provider_initialization_empty_list_has_no_injected_dependency() {
        assert!(Dependencies::new(2, None, Some(token(1).unwrap())).is_err());
        assert!(Dependencies::new(2, Some(1), None).is_err());
        let mut list = Dependencies::new(0, None, None).unwrap();
        assert_eq!(list.is_empty(list.list), Ok(true));
        let iter = list.iterator(list.list).unwrap();
        assert_eq!(list.has_next(iter), Ok(false));
        assert!(list.next(iter).is_err());
        assert!(list.selected(token(0).unwrap()).is_err());
    }
}
