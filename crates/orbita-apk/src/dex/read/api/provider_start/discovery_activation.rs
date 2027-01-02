//! A static entry calls an instance method on the singleton just published.
//! Resolve its enum constant in the retained primary DEX by descriptor,
//! field name and type. The two members have disjoint numeric ID spaces.
use super::*;
#[path = "discovery_registration.rs"]
mod registration;
#[path = "discovery_thread.rs"]
mod thread;
pub(in crate::dex::read::api::directory::bootstrap) use thread::target::{
    TableLink as EventLinks, listener_table, packed_keys, packed_targets,
};
pub(crate) struct ListenerTable {
    pub owner: String,
    pub file: usize,
    pub ty: u16,
    pub init: u16,
    pub field: u16,
    pub call: u16,
    pub ordinal: u16,
    pub reads: Vec<(u16, u8, String)>,
}

const HANDLER: &str = "Landroid/os/Handler;";
const APPLICATION: &str = "Landroid/app/Application;";
const CONTEXT_VOID: &str = "(Landroid/content/Context;)V";

pub(crate) struct Rise {
    pub method: u16,
    pub selector: u16,
    pub ordinal: u16,
    pub cases: Vec<Option<u16>>,
}

pub(crate) struct Binding {
    methods: Vec<Method>,
    callback: Local,
    pub event_class: String,
    field_name: String,
    pub slot: usize,
    pub entry: u16,
    pub attach: u16,
    pub new_handler: u16,
    pub handler: u16,
    pub handler_field: u16,
    pub registry_field: u16,
    pub registry: u16,
    pub event_reference: u16,
    pub event_field: u16,
    pub event: Option<super::Binding>,
    pub dispatch: u16,
    pub context: u16,
    pub application: u16,
    pub listener_type: u16,
    pub listener: u16,
    pub listener_name: String,
    pub listener_signature: String,
    pub registration: Option<registration::Registration>,
    accessor: Option<Method>,
    pub getter_slot: Option<usize>,
    pub getter: u16,
    pub getter_name: String,
    pub getter_signature: String,
    pub guard: Option<thread::Binding>,
    pub target: String,
    pub name: String,
}

// The declaration, access and implemented result interface were verified
// at the caller. Here require the exact field published by this <clinit>.
fn return_singleton(mut c: Cursor<'_>, field: u16) -> Result<Method> {
    let object = c.read_shared(field)?;
    if c.take(0x11)? != object {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(object)));
    c.finish(0)
}

impl Draft {
    pub(in super::super) fn activation(
        &self,
        s: &mut Symbols<'_, '_>,
        entry: &DexMethod,
        getter: &DexMethod,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Binding> {
        let owner = self
            .classes
            .iter()
            .find(|c| c.ty == self.link.owner)
            .ok_or(Bad)?;
        let d = s.d;
        let class = &owner.class;
        let mut c = Cursor::straight(d, class, entry, 1, 2, 6)?;
        let receiver = c.local(0x62)?;
        if c.next()? != self.link.singleton {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: receiver,
            field: self.link.singleton,
            opcode: 0x62,
        }));
        let attach = c.invoke(0x6e, &[receiver, c.this])?;
        let method = declared(class, attach, &[0, 1, 0x10, 0x11])?;
        if method.direct
            || method.signature != CONTEXT_VOID
            || !valid_identifier(&method.name)
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let start = c.finish(1)?;
        let mut c = Cursor::straight(d, class, method, 2, 2, 32)?;
        let dst = c.local(0x22)?;
        let handler = c.next()?;
        if s.ty(handler as usize)? != HANDLER {
            return Err(Bad);
        }
        c.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind: handler }));
        let new_handler = c.public_call(s, 0x70, &[dst], HANDLER, "<init>", "()V")?;
        if c.take(0x5b)? != c.this << 4 | dst {
            return Err(Bad);
        }
        let handler_field = c.next()?;
        let item = owner.field(handler_field)?;
        if item.ty != handler || item.access != 2 {
            return Err(Bad);
        }
        c.ops.push(Op::Field {
            store: true,
            register: dst,
            actor: c.this,
            field: handler_field,
        });
        let (registry_reg, registry_field) = c.member(0x54, c.this)?;
        let field = owner.field(registry_field)?;
        let registry = field.ty;
        let target = self.classes.iter().find(|k| k.ty == registry).ok_or(Bad)?;
        if field.access != 0x12 || target.class.access & 0x600 != 0 {
            return Err(Bad);
        }
        let event = c.local(0x62)?;
        iteration::spare(event, &[registry_reg])?;
        let event_reference = c.next()?;
        let row = Table::read(d, 80, 8)?.at(event_reference as usize)?;
        let event_class = s.ty(d.u16(row)?)?;
        let field_name = s.symbol(d.word(row + 4)?)?;
        if !inheritance::valid_base(&event_class)
            || d.u16(row)? != d.u16(row + 2)?
            || !valid_identifier(&field_name)
            || locate(&event_class).is_some()
        {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: event,
            field: event_reference,
            opcode: 0x62,
        }));
        let dispatch = c.invoke(0x6e, &[registry_reg, event])?;
        let call = declared(&target.class, dispatch, &[1, 0x11])?;
        if call.direct
            || call.signature != alloc::format!("({event_class})V")
            || !valid_identifier(&call.name)
        {
            return Err(Bad);
        }
        // Check all instructions following dispatch as well. The listener
        // cannot be created until the dispatch method itself returns.
        let context = c.public_call(
            s,
            0x6e,
            &[c.this + 1],
            CONTEXT,
            "getApplicationContext",
            "()Landroid/content/Context;",
        )?;
        let app = c.result()?;
        if c.take(0x1f)? != app {
            return Err(Bad);
        }
        let interface = c.next()?;
        if s.ty(interface as usize)? != APPLICATION {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Cast {
            object: app,
            interface,
        }));
        let listener = c.local(0x22)?;
        iteration::spare(listener, &[app])?;
        let kind = c.next()?;
        c.ops.push(Op::Startup(StartupOp::Allocate {
            dst: listener,
            kind,
        }));
        let ctor = c.invoke(0x70, &[listener, c.this])?;
        let (def, callback, child) = open(s, class, ctor, false, locate)?;
        let init = declared(&child, ctor, &[0x10000, 0x10001])?;
        if callback.ty != kind
            || init.name != "<init>"
            || !init.direct
            || d.word(def + 28)? != 0
            || init.signature != alloc::format!("({})V", class.descriptor)
            || !members::accessible_to(init.access, &child.descriptor, &class.descriptor)
            || child.static_fields != 0
            || child.methods.iter().any(|m| m.name == "<clinit>")
        {
            return Err(Bad);
        }
        let register = c.public_call(
            s,
            0x6e,
            &[app, listener],
            APPLICATION,
            "registerActivityLifecycleCallbacks",
            "(Landroid/app/Application$ActivityLifecycleCallbacks;)V",
        )?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let registration =
            registration::capture(s, &child, def, init, self.link.owner, register, locate).ok();
        let guard = thread::capture(
            s,
            &self.classes,
            target,
            call,
            &event_class,
            self.link.owner,
            locate,
        )
        .ok();
        Ok(Binding {
            guard,
            methods: vec![start, c.finish(2)?],
            callback,
            event_class,
            field_name,
            slot: 0,
            entry: entry.id,
            attach,
            new_handler,
            handler,
            handler_field,
            registry_field,
            registry,
            event_reference,
            event_field: 0,
            event: None,
            dispatch,
            context,
            application: interface,
            listener_type: kind,
            listener: ctor,
            listener_name: child.descriptor.clone(),
            listener_signature: init.signature.clone(),
            registration,
            accessor: Cursor::straight(d, class, getter, 0, 0, 3)
                .and_then(|c| return_singleton(c, self.link.singleton))
                .ok(),
            getter_slot: None,
            getter: getter.id,
            getter_name: getter.name.clone(),
            getter_signature: getter.signature.clone(),
            target: target.class.descriptor.clone(),
            name: call.name.clone(),
        })
    }
}

fn resolve_field(fields: &[members::Member], ty: u16, name: &str) -> Result<u16> {
    fields
        .iter()
        .find(|f| f.name == name && f.ty == ty && f.access == 0x4019)
        .map(|f| f.id)
        .ok_or(Bad)
}

impl Binding {
    fn resolve(
        &mut self,
        primary: &DexIndex<'_>,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Result<Draft> {
        let callback = &self.callback;
        if !lookup(&callback.owner).is_some_and(|(f, t, v)| {
            usize::from(f) == callback.file && t == callback.ty && v as usize == callback.access
        }) || lookup(HANDLER).is_some()
            || primary.parts.len() != 1
        {
            return Err(Bad);
        }
        let (1, ty, 0x4011) = lookup(&self.event_class).ok_or(Bad)? else {
            return Err(Bad);
        };
        let d = File(&primary.parts[0]);
        let mut work = 32 * 1024;
        let mut s = Symbols::checked(&d, &mut work)?;
        let locate = |name: &str| {
            primary
                .find(name)
                .filter(|r| r.file == 0)
                .map(|r| r.ordinal as usize)
        };
        let mut graph = Graph {
            draft: Draft {
                link: super::Binding {
                    owner: ty,
                    ..Default::default()
                },
                methods: Vec::new(),
                classes: Vec::new(),
            },
            jobs: Vec::new(),
            locate: &locate,
            file: 1,
            pool: false,
        };
        let class = graph.class(&mut s, &self.event_class, &self.target)?;
        if class.ty != ty {
            return Err(Bad);
        }
        let field = resolve_field(&class.fields, ty, &self.field_name)?;
        let m = class.initializer()?;
        graph.schedule(&class, m.id)?;
        let body = graph.enumeration(&mut s, &class, m)?;
        if graph.jobs.len() != 2 || graph.jobs[1].ty != ty {
            return Err(Bad);
        }
        let constructor = class.constructor(graph.draft.link.ids[1], &self.event_class)?;
        let init = graph.construct(&mut s, &class, constructor)?;
        if graph.jobs.len() != 2 {
            return Err(Bad);
        }
        graph.draft.methods.extend([body, init]);
        graph.draft.depth(0, 0, &mut 16)?;
        self.event_field = field;
        if let Some(guard) = &mut self.guard {
            guard.resolve_target(&mut s, &class);
        }
        Ok(graph.draft)
    }

    fn install(
        &mut self,
        start: &mut ProviderStart,
        primary: &DexIndex<'_>,
        edges: &mut early::Edges,
        slot: usize,
        hooks: Option<&hooks::Binding>,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        let event = self.resolve(primary, lookup).ok()?;
        self.slot = slot + event.methods.len();
        if self.slot + self.methods.len() > Discovery::MAX_METHODS {
            return None;
        }
        for (i, m) in self.methods.iter().enumerate() {
            edges.trace(self.slot + i, &m.ops, None).ok()?;
        }
        self.event = Some(event.finish(edges, start, slot, lookup)?);
        let after = self.slot + self.methods.len();
        start.methods.extend(self.methods.drain(..).map(Some));
        if let Some(mut guard) = self.guard.take()
            && guard
                .finish(start, primary, &self.event_class, after, edges, lookup)
                .is_some()
        {
            self.guard = Some(guard);
        }
        if let Some(mut registration) = self.registration.take()
            && let Some(first) = hooks
            && let Some(guard) = self.guard.as_mut()
            && let Some(sync) = guard.transition.as_ref().and_then(|t| t.observers.as_ref())
            && guard.allowance <= 251
            && registration
                .finish(start, sync.slot + 3, edges, first, lookup)
                .is_some()
        {
            // Three instructions for this constructor, two for the reused parent.
            guard.allowance += 5;
            let slot = registration.slot + 1;
            self.registration = Some(registration);
            if let Some(body) = self.accessor.take()
                && slot < Discovery::MAX_METHODS
                && guard.allowance + body.ops.len() <= 256
                && edges.trace(slot, &body.ops, None).is_ok()
            {
                guard.allowance += body.ops.len();
                self.getter_slot = Some(slot);
                start.methods.push(Some(body));
            }
        }
        Some(())
    }
}

impl Discovery {
    pub(crate) fn finish_activation(
        &mut self,
        start: &mut ProviderStart,
        primary: &DexIndex<'_>,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        let Some(trace) = self.trace.as_mut() else {
            return;
        };
        let Some(init) = trace.bundle.as_mut().and_then(|b| b.initialize.as_mut()) else {
            return;
        };
        for entry in &mut init.eager {
            let slot = start.methods.len() - self.slot;
            let mut edges = early::Edges::default();
            if let Some(mut action) = entry.activation.take()
                && entry.objects.is_some()
                && action
                    .install(
                        start,
                        primary,
                        &mut edges,
                        slot,
                        entry.hooks.as_ref(),
                        lookup,
                    )
                    .is_some()
            {
                self.extensions.push((slot, edges));
                entry.activation = Some(action);
            }
        }
        let slot = start.methods.len() - self.slot;
        if init.eager.iter().any(|e| {
            e.activation
                .as_ref()
                .is_some_and(|a| a.getter_slot.is_some())
        }) && let Some(closing) = trace.begin.closing.as_mut()
            && let Some(edges) = closing.install(start, slot)
        {
            self.extensions.push((slot, edges));
            if let Some(bridges) = init.bridges.as_mut() {
                for result in bridges {
                    let slot = start.methods.len() - self.slot;
                    if let Some(mut config) = result.deferred.take()
                        && let Some(mut edges) =
                            config.install(start, slot, trace.begin.sdk, lookup)
                    {
                        // As with the eager initializer, isolate this optional
                        // extension's control-flow proofs. Keep the same limits
                        // and publish no partial paths on failed validation.
                        let mut listener_edges = None;
                        if let Some(resume) = config.resume.as_mut()
                            && let Some(registration) = resume
                                .observer
                                .as_mut()
                                .and_then(|o| o.registration.as_mut())
                            && let Some(ascending) = registration.ascending.take()
                            && let Some(t) = registration.target.as_ref()
                            && start.methods.len() == self.slot + t.slot + 4
                            && let Some(action) = init
                                .eager
                                .iter()
                                .find(|e| e.index == resume.child)
                                .and_then(|e| e.activation.as_ref())
                            && let Some(selection) =
                                action.guard.as_ref().and_then(|g| g.selection.as_ref())
                            && let Ok(rise) = selection.rising(
                                primary,
                                &action.event_class,
                                &ascending.name,
                                &ascending.signature,
                            )
                        {
                            registration.push =
                                ascending.install(start, t.slot + 4, &mut edges, rise);
                            if let Some(mut dispatch) = registration.dispatch.take()
                                && registration.push.is_some()
                                && dispatch
                                    .install(
                                        start,
                                        t.slot + 6,
                                        &mut edges,
                                        [selection.slot, t.slot + 3],
                                    )
                                    .is_some()
                            {
                                let mut proofs = early::Edges::default();
                                if let Some(mut callback) = dispatch.callback.take()
                                    && callback
                                        .install(
                                            start,
                                            dispatch.slot + 1,
                                            &mut proofs,
                                            &selection.tables[0],
                                            action.event_field,
                                            selection.slot + 2,
                                            lookup,
                                        )
                                        .is_some()
                                {
                                    if let Some(f) = callback.forward.as_ref()
                                        && let Some(draft) = registration.removal.take()
                                    {
                                        registration.cleanup =
                                            draft.install(start, f.slot + 2, &mut proofs);
                                        if let Some(cleanup) = registration.cleanup.as_mut()
                                            && let Some(sync) = action
                                                .guard
                                                .as_ref()
                                                .and_then(|g| g.transition.as_ref())
                                                .and_then(|t| t.observers.as_ref())
                                            && let Some(draft) = registration
                                                .append
                                                .as_mut()
                                                .and_then(|a| a.readers.take())
                                        {
                                            cleanup.scan = draft.install(
                                                start,
                                                cleanup.slot + 1,
                                                &mut proofs,
                                                sync.slot,
                                                config.boxed,
                                            );
                                        }
                                    }
                                    listener_edges = Some((callback.slot, proofs));
                                    dispatch.callback = Some(callback);
                                }
                                registration.dispatch = Some(dispatch);
                            }
                        }
                        self.extensions.push((slot, edges));
                        self.extensions.extend(listener_edges);
                        result.deferred = Some(config);
                    }
                }
            }
        } else if let Some(bridges) = init.bridges.as_mut() {
            for result in bridges {
                result.deferred = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_owner_getter_returns_only_the_published_static() {
        let verify = |words: [u16; 3]| {
            let words = words.map(u16::to_le_bytes);
            let cursor = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                this: 2,
                outs: 0,
            };
            return_singleton(cursor, 17).is_ok()
        };
        assert!(verify([0x162, 17, 0x111]));
        for words in [
            [0x162, 17, 0x11],
            [0x262, 17, 0x211],
            [0x162, 18, 0x111],
            [0x160, 17, 0x111],
            [0x162, 17, 0x10],
        ] {
            assert!(!verify(words));
        }
    }
    #[test]
    fn provider_initialization_foreign_enum_link_uses_signed_member_not_local_id() {
        let field = |id, name: &str, ty, access| members::Member {
            id,
            name: name.into(),
            ty,
            access,
        };
        let fields = [
            field(77, "OTHER", 4, 0x4019),
            field(9, "START", 8, 0x4019),
            field(10, "START", 4, 0x4018),
            field(12, "START", 4, 0x4019),
        ];
        assert_eq!(resolve_field(&fields, 4, "START"), Ok(12));
        assert!(resolve_field(&fields[..3], 4, "START").is_err());
        assert!(resolve_field(&fields, 4, "start").is_err());
        assert!(resolve_field(&fields, 7, "START").is_err());
    }
}
