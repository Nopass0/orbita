//! Validate the complete signed registry insertion method, including
//! reentrant registration, weak owner loss, upward dispatch and errors.
use super::*;
#[path = "discovery_map.rs"]
mod append;
#[path = "discovery_calculate.rs"]
mod calculate;
#[path = "discovery_dispatch.rs"]
mod dispatch;
#[path = "discovery_pop.rs"]
mod pop;
#[path = "discovery_push.rs"]
mod push;
#[path = "discovery_wrap.rs"]
mod wrap;

const BUILDER: &str = "Ljava/lang/StringBuilder;";
const ILLEGAL: &str = "Ljava/lang/IllegalStateException;";

pub(crate) struct Registration {
    method: Option<Method>,
    classes: [Local; 2],
    pub slot: usize,
    pub allowance: usize,
    pub label: u16,
    pub pop: u16,
    pub pop_name: String,
    pub removal: Option<pop::Draft>,
    pub cleanup: Option<pop::Cleanup>,
    pub wrapper: u16,
    pub constructor: u16,
    pub owner: String,
    pub signature: String,
    pub wrap: Option<wrap::Wrap>,
    pub append: Option<append::Append>,
    pub target: Option<calculate::Target>,
    pub ascending: Option<push::Draft>,
    pub push: Option<push::Binding>,
    pub dispatch: Option<dispatch::Dispatch>,
}

fn reg(actual: u8, expected: u8) -> Result<()> {
    if actual != expected {
        return Err(Bad);
    }
    Ok(())
}

fn read(c: &mut Cursor<'_>, opcode: u8, dst: u8, receiver: u8, field: u16) -> Result<()> {
    if c.member(opcode, receiver)? != (dst, field) {
        return Err(Bad);
    }
    Ok(())
}

fn store_counter(c: &mut Cursor<'_>, operation: u8, field: u16) -> Result<()> {
    if !matches!(operation, 0 | 1)
        || c.take(0xb0 + operation)? != 7 | (5 << 4)
        || c.take(0x59)? != 7 | (c.this << 4)
        || c.next()? != field
    {
        return Err(Bad);
    }
    c.ops.push(Op::Math {
        operation,
        dst: 7,
        left: 7,
        right: 5,
    });
    c.ops.push(Op::Field {
        store: true,
        register: 7,
        actor: c.this,
        field,
    });
    Ok(())
}

fn present(c: &mut Cursor<'_>) -> Result<(usize, usize)> {
    let pc = c.pc;
    if c.take(0x33)? != 0x10 {
        return Err(Bad);
    }
    let offset = c.next()? as i16;
    if offset <= 0 {
        return Err(Bad);
    }
    c.ops.push(Op::If {
        condition: 1,
        left: 0,
        right: Some(1),
        target: 0,
    });
    Ok((c.ops.len() - 1, pc + offset as usize))
}

fn cast(c: &mut Cursor<'_>, object: u8, interface: u16) -> Result<()> {
    if c.take(0x1f)? != object || c.next()? != interface {
        return Err(Bad);
    }
    c.ops
        .push(Op::Startup(StartupOp::Cast { object, interface }));
    Ok(())
}

fn done(c: &mut Cursor<'_>) -> Result<()> {
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok(())
}

fn private(c: &mut Cursor<'_>, owner: &DexClass, args: &[u8], signature: &str) -> Result<u16> {
    let id = c.invoke(0x70, args)?;
    let m = declared(owner, id, &[2])?;
    if !m.direct || m.signature != signature || !valid_identifier(&m.name) {
        return Err(Bad);
    }
    Ok(id)
}

fn public(owner: &DexClass, id: u16, signature: &str) -> Result<()> {
    let m = declared(owner, id, &[1, 0x11])?;
    if m.direct || m.signature != signature || !valid_identifier(&m.name) {
        return Err(Bad);
    }
    Ok(())
}

fn failure(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, field: u16) -> Result<()> {
    let (error, kind) = allocation(c)?;
    let (builder, ty) = allocation(c)?;
    if error != 5
        || builder != 8
        || s.ty(kind as usize)? != ILLEGAL
        || s.ty(ty as usize)? != BUILDER
    {
        return Err(Bad);
    }
    c.public_call(s, 0x70, &[builder], BUILDER, "<init>", "()V")?;
    let literal = c.local(0x1a)?;
    let label = c.next()?;
    if literal != 9 || s.symbol(label as usize)?.len() > 256 {
        return Err(Bad);
    }
    c.ops.push(Op::Label(literal, label));
    c.public_call(
        s,
        0x6e,
        &[builder, literal],
        BUILDER,
        "append",
        "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
    )?;
    read(c, 0x54, 9, 1, field)?;
    c.public_call(
        s,
        0x6e,
        &[builder, 9],
        BUILDER,
        "append",
        "(Ljava/lang/Object;)Ljava/lang/StringBuilder;",
    )?;
    c.public_call(
        s,
        0x6e,
        &[builder],
        BUILDER,
        "toString",
        "()Ljava/lang/String;",
    )?;
    reg(c.result()?, 8)?;
    c.public_call(
        s,
        0x70,
        &[error, 8],
        ILLEGAL,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    c.throw(error)
}

impl Registration {
    pub(crate) fn pending(&self) -> u16 {
        self.wrap.as_ref().map_or(self.constructor, |w| {
            self.append.as_ref().map_or(w.put, |a| {
                self.target.as_ref().map_or(a.calculate, |t| {
                    self.push.as_ref().map_or(t.push, |p| {
                        self.dispatch.as_ref().map_or(p.dispatch, |d| {
                            d.callback.as_ref().map_or(d.target, |c| {
                                if c.forward.is_some() {
                                    self.cleanup.as_ref().map_or(self.pop, |p| {
                                        p.scan.as_ref().map_or(p.sync, |s| s.boxed)
                                    })
                                } else {
                                    c.target
                                }
                            })
                        })
                    })
                })
            })
        })
    }
    pub(crate) fn owns(&self, slot: usize) -> bool {
        self.slot == slot
            || self.cleanup.as_ref().is_some_and(|p| {
                p.slot == slot
                    || p.scan
                        .as_ref()
                        .is_some_and(|s| (s.slot..s.slot + 3).contains(&slot))
            })
            || (self.push.is_some()
                && self.dispatch.as_ref().is_some_and(|d| {
                    d.slot == slot || d.callback.as_ref().is_some_and(|c| c.owns(slot))
                }))
            || self
                .push
                .as_ref()
                .is_some_and(|p| (p.slot..p.slot + 2).contains(&slot))
            || self
                .target
                .as_ref()
                .is_some_and(|t| (t.slot..t.slot + 4).contains(&slot))
            || self
                .append
                .as_ref()
                .is_some_and(|a| (a.slot..a.slot + 4).contains(&slot))
            || self
                .wrap
                .as_ref()
                .is_some_and(|w| (w.slot..w.slot + 4).contains(&slot))
    }
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        owner: &DexClass,
        m: &DexMethod,
        action: &activation::Binding,
        listener: &str,
        source: &DexClass,
        types: &[Local],
        identity: bool,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let guard = action.guard.as_ref().ok_or(Bad)?;
        let movement = guard.transition.as_ref().ok_or(Bad)?;
        let sync = movement.observers.as_ref().ok_or(Bad)?;
        let mut c = Cursor::straight(s.d, owner, m, 2, 3, 141)?;
        if c.this != 10
            || guard
                .pool
                .as_ref()
                .and_then(|p| p.affinity.as_ref())
                .is_none()
        {
            return Err(Bad);
        }
        reg(c.local(0x1a)?, 0)?;
        let label = c.next()?;
        if !valid_identifier(&s.symbol(label as usize)?) || c.invoke(0x70, &[10, 0])? != guard.check
        {
            return Err(Bad);
        }
        c.ops.insert(0, Op::Label(0, label));
        read(&mut c, 0x54, 0, 10, movement.state)?;
        reg(c.read_shared(movement.destroyed)?, 1)?;
        let alive = present(&mut c)?;
        reg(c.read_shared(movement.destroyed)?, 0)?;
        let prepared = c.short_jump()?;
        c.target(alive)?;
        reg(c.read_shared(movement.initial)?, 0)?;
        c.target(prepared)?;
        let (dst, wrapper) = allocation(&mut c)?;
        reg(dst, 1)?;
        let constructor = c.invoke(0x70, &[1, 11, 0])?;
        let (def, wrapper_local, class) = open(s, owner, constructor, true, locate)?;
        let init = declared(&class, constructor, &[0x10000, 0x10001, 0x10004])?;
        let row = Table::read(s.d, 80, 8)?.at(movement.state as usize)?;
        let state_id = u16::try_from(s.d.u16(row + 2)?).map_err(|_| Bad)?;
        let state = s.ty(usize::from(state_id))?;
        if wrapper_local.ty != wrapper
            || !class.interfaces.is_empty()
            || class.static_fields != 0
            || class.methods.iter().any(|m| m.name == "<clinit>")
            || !callable(init, &class, owner, &alloc::format!("({listener}{state})V"))
        {
            return Err(Bad);
        }
        read(&mut c, 0x54, 2, 10, movement.observer_map)?;
        let put = c.invoke(0x6e, &[2, 11, 1])?;
        let (map_def, map_local, map) = open(s, owner, put, false, locate)?;
        if map_local.ty != movement.map {
            return Err(Bad);
        }
        public(
            &map,
            put,
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        )?;
        reg(c.result()?, 2)?;
        cast(&mut c, 2, wrapper)?;
        let inserted = c.branch(0x38, 2)?;
        done(&mut c)?;
        c.target(inserted)?;
        read(&mut c, 0x54, 3, 10, sync.weak)?;
        if c.invoke(0x6e, &[3])? != sync.get {
            return Err(Bad);
        }
        reg(c.result()?, 3)?;
        cast(&mut c, 3, sync.interface)?;
        let live = c.branch(0x39, 3)?;
        done(&mut c)?;
        c.target(live)?;
        read(&mut c, 0x52, 4, 10, movement.counter)?;
        reg(c.local_number(1)?, 5)?;
        let nested = c.branch(0x39, 4)?;
        read(&mut c, 0x55, 4, 10, movement.handling)?;
        let normal = c.branch(0x38, 4)?;
        let handling = c.short_jump()?;
        c.target(normal)?;
        reg(c.local_number(0)?, 4)?;
        let proceed = c.short_jump()?;
        c.target(nested)?;
        c.target(handling)?;
        reg(c.local_number(1)?, 4)?;
        c.target(proceed)?;
        let target = private(
            &mut c,
            owner,
            &[10, 11],
            &alloc::format!("({listener}){state}"),
        )?;
        reg(c.result()?, 6)?;
        read(&mut c, 0x52, 7, 10, movement.counter)?;
        store_counter(&mut c, 0, movement.counter)?;
        let head = (c.ops.len(), c.pc);
        let (dst, field) = c.member(0x54, 1)?;
        reg(dst, 7)?;
        instance::Fields::read(s, &class, def)?.take(s, field, 0, &state)?;
        let compare =
            c.public_call(s, 0x6e, &[7, 6], &state, "compareTo", "(Ljava/lang/Enum;)I")?;
        reg(c.local(0xa)?, 7)?;
        c.ops.push(Op::Result(7));
        let reached = c.branch(0x3b, 7)?;
        read(&mut c, 0x54, 7, 10, movement.observer_map)?;
        let has = c.invoke(0x6e, &[7, 11])?;
        public(&map, has, "(Ljava/lang/Object;)Z")?;
        reg(c.local(0xa)?, 7)?;
        c.ops.push(Op::Result(7));
        let removed = c.branch(0x38, 7)?;
        read(&mut c, 0x54, 7, 1, field)?;
        let push = private(&mut c, owner, &[10, 7], &alloc::format!("({state})V"))?;
        read(&mut c, 0x54, 7, 1, field)?;
        let up = c.invoke(0x71, &[7])?;
        let (name, signature) = s.signature(s.methods.at(up as usize)?)?;
        if body::owner(s, up)? != action.event_class
            || !valid_identifier(&name)
            || signature.descriptor != alloc::format!("({state}){}", action.event_class)
        {
            return Err(Bad);
        }
        reg(c.result()?, 7)?;
        let missing = c.branch(0x38, 7)?;
        let dispatch = c.invoke(0x6e, &[1, 3, 7])?;
        let callback = declared(&class, dispatch, &[0, 1, 0x10, 0x11])?;
        if callback.direct
            || !valid_identifier(&callback.name)
            || callback.signature
                != alloc::format!(
                    "({}{})V",
                    s.ty(sync.interface as usize)?,
                    action.event_class
                )
            || callback.access & 1 == 0 && !same_package(&owner.descriptor, &class.descriptor)
        {
            return Err(Bad);
        }
        let pop = private(&mut c, owner, &[10], "()V")?;
        let pop_name = declared(owner, pop, &[2])?.name.clone();
        if c.invoke(0x70, &[10, 11])? != target {
            return Err(Bad);
        }
        reg(c.result()?, 6)?;
        c.back(head)?;
        c.target(missing)?;
        failure(&mut c, s, field)?;
        c.target(reached)?;
        c.target(removed)?;
        let skip = c.branch(0x39, 4)?;
        if c.invoke(0x70, &[10])? != movement.sync {
            return Err(Bad);
        }
        c.target(skip)?;
        read(&mut c, 0x52, 7, 10, movement.counter)?;
        store_counter(&mut c, 1, movement.counter)?;
        done(&mut c)?;
        let wrap = wrap::Wrap::capture(
            s, &class, def, init, &state, field, listener, types, &map, put, locate,
        )
        .ok();
        let append = wrap.as_ref().filter(|_| identity).and_then(|w| {
            append::Append::capture(
                s,
                &map,
                map_def,
                put,
                sync.field,
                sync.endpoints,
                w.parent,
                owner,
                target,
                locate,
            )
            .ok()
        });
        let target = append.as_ref().and_then(|a| {
            calculate::Target::capture(
                s,
                owner,
                &map,
                a,
                [
                    movement.state,
                    movement.observer_map,
                    state_id,
                    compare,
                    has,
                    push,
                ],
                wrapper,
                field,
                &state,
                locate,
            )
            .ok()
        });
        let ascending = target.as_ref().and_then(|t| {
            push::Draft::capture(s, owner, t, up, name, signature.descriptor, callback).ok()
        });
        let removal = target
            .as_ref()
            .and_then(|t| pop::Draft::capture(s, owner, pop, t.parents, movement.sync).ok());
        let dispatch = wrap.as_ref().zip(target.as_ref()).and_then(|(w, t)| {
            dispatch::Dispatch::capture(
                s,
                &class,
                callback,
                guard.getter,
                w,
                t.lower,
                source,
                &action.event_class,
                locate,
            )
            .ok()
        });
        Ok(Self {
            wrap,
            append,
            target,
            ascending,
            dispatch,
            push: None,
            method: Some(c.finish(2)?),
            classes: [wrapper_local, map_local],
            slot: 0,
            allowance: 0,
            label,
            pop,
            pop_name,
            cleanup: None,
            removal,
            wrapper,
            constructor,
            owner: class.descriptor.clone(),
            signature: init.signature.clone(),
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot >= Discovery::MAX_METHODS
            || [ILLEGAL, BUILDER, WEAK, ENUM]
                .iter()
                .any(|name| lookup(name).is_some())
            || self.classes.iter().any(|item| {
                !lookup(&item.owner).is_some_and(|(file, id, flags)| {
                    usize::from(file) == item.file && id == item.ty && flags as usize == item.access
                })
            })
        {
            return None;
        }
        let method = self.method.take()?;
        edges.trace(slot, &method.ops, None).ok()?;
        self.slot = slot;
        self.allowance = method.ops.len();
        start.methods.push(Some(method));
        if let Some(mut wrap) = self.wrap.take()
            && wrap.install(start, slot + 1, edges, lookup).is_some()
        {
            self.wrap = Some(wrap);
        }
        if let Some(mut append) = self.append.take()
            && let Some(w) = self.wrap.as_ref()
            && append.install(start, w.slot + 4, edges, lookup).is_some()
        {
            self.append = Some(append);
        }
        if let Some(mut target) = self.target.take()
            && let Some(a) = self.append.as_ref()
            && target.install(start, a.slot + 4, edges, lookup).is_some()
        {
            self.target = Some(target);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_counter_update_must_use_the_counter_one_and_the_same_field() {
        let verify = |words: [u16; 3]| {
            let words = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 12,
                outs: 3,
                this: 10,
            };
            store_counter(&mut c, 0, 99)
        };
        let original = [0x57b0, 0xa759, 99];
        assert_eq!(verify(original), Ok(()));
        for (n, v) in [
            (0, 0x57b1),
            (0, 0x47b0),
            (0, 0x75b0),
            (1, 0xb759),
            (1, 0xa75b),
            (2, 98),
        ] {
            let mut words = original;
            words[n] = v;
            assert!(verify(words).is_err());
        }
    }
}
