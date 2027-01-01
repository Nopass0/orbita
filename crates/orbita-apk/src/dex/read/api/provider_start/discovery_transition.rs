//! Verify the registry transition before exposing any state writes. Both
//! early returns, destruction, reentrancy and the invalid downward path are
//! signed branches. The observer synchronizer has its own private method.
use super::*;
#[path = "discovery_sync.rs"]
mod sync;

pub(crate) struct Binding {
    method: Option<Method>,
    pub slot: usize,
    pub allowance: usize,
    pub state: u16,
    pub initial: u16,
    pub destroyed: u16,
    pub handling: u16,
    pub counter: u16,
    pub pending: u16,
    pub observer_map: u16,
    pub map: u16,
    pub sync: u16,
    pub sync_name: String,
    pub observers: Option<sync::Sync>,
}

fn branch(c: &mut Cursor<'_>, opcode: u8, left: u8, right: u8) -> Result<(usize, usize)> {
    let pc = c.pc;
    if !matches!(opcode, 0x32 | 0x33) || left == right || c.take(opcode)? != left | (right << 4) {
        return Err(Bad);
    }
    let offset = c.next()? as i16;
    if offset <= 0 {
        return Err(Bad);
    }
    let index = c.ops.len();
    c.ops.push(Op::If {
        condition: opcode - 0x32,
        left,
        right: Some(right),
        target: 0,
    });
    Ok((index, pc + offset as usize))
}

fn constant(c: &mut Cursor<'_>, state: &Class) -> Result<(u8, u16)> {
    let dst = c.local(0x62)?;
    let id = c.next()?;
    let field = state.field(id)?;
    if field.ty != state.ty || field.access != 0x4019 {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst,
        field: id,
        opcode: 0x62,
    }));
    Ok((dst, id))
}

fn store(c: &mut Cursor<'_>, opcode: u8, src: u8) -> Result<u16> {
    if c.take(opcode)? != src | (c.this << 4) {
        return Err(Bad);
    }
    let field = c.next()?;
    c.ops.push(Op::Field {
        store: true,
        register: src,
        actor: c.this,
        field,
    });
    Ok(field)
}

fn flag(c: &mut Cursor<'_>, value: u8) -> Result<u8> {
    let pair = c.take(0x12)?;
    let dst = pair & 15;
    if pair >> 4 != value || dst >= c.this {
        return Err(Bad);
    }
    c.ops.push(Op::Const(dst, value.into()));
    Ok(dst)
}

fn empty(c: &mut Cursor<'_>) -> Result<()> {
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok(())
}

fn failure(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>, state: u16) -> Result<()> {
    let error = allocate(s, c, ILLEGAL_STATE)?;
    let builder = allocate(s, c, BUILDER)?;
    iteration::spare(builder, &[error])?;
    c.public_call(s, 0x70, &[builder], BUILDER, "<init>", "()V")?;
    let prefix = literal(s, c, &[error, builder])?;
    c.public_call(s, 0x6e, &[builder, prefix], BUILDER, "append", APPEND)?;
    let (prior, field) = c.member(0x54, c.this)?;
    if field != state {
        return Err(Bad);
    }
    iteration::spare(prior, &[error, builder])?;
    c.public_call(
        s,
        0x6e,
        &[builder, prior],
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
    let message = c.result()?;
    iteration::spare(message, &[error])?;
    c.public_call(
        s,
        0x70,
        &[error, message],
        ILLEGAL_STATE,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    c.throw(error)
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    classes: &[Rc<Class>],
    owner: &Class,
    state: &Class,
    method: &DexMethod,
    application: u16,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Binding> {
    let mut c = Cursor::straight(s.d, &owner.class, method, 2, 2, 80)?;
    let this = c.this;
    let next = this + 1;
    let (prior, field) = c.member(0x54, this)?;
    let member = owner.field(field)?;
    if member.access != 2 || member.ty != state.ty {
        return Err(Bad);
    }
    let change = branch(&mut c, 0x33, prior, next)?;
    empty(&mut c)?;
    c.target(change)?;
    let (first, initial) = constant(&mut c, state)?;
    let ordinary = branch(&mut c, 0x33, prior, first)?;
    let (blocked, destroyed) = constant(&mut c, state)?;
    if destroyed == initial {
        return Err(Bad);
    }
    let invalid = branch(&mut c, 0x32, next, blocked)?;
    let allow = c.short_jump()?;
    c.target(invalid)?;
    failure(s, &mut c, field)?;
    c.target(ordinary)?;
    c.target(allow)?;
    if store(&mut c, 0x5b, next)? != field {
        return Err(Bad);
    }
    let (busy, handling) = c.member(0x55, this)?;
    let yes = flag(&mut c, 1)?;
    iteration::spare(yes, &[busy])?;
    let postpone = c.branch(0x39, busy)?;
    let (count, counter) = c.member(0x52, this)?;
    iteration::spare(count, &[yes])?;
    let begin = c.branch(0x38, count)?;
    let defer = c.short_jump()?;
    c.target(begin)?;
    if store(&mut c, 0x5c, yes)? != handling {
        return Err(Bad);
    }
    let sync = c.invoke(0x70, &[this])?;
    let callee = declared(&owner.class, sync, &[2])?;
    if !callee.direct || callee.signature != "()V" || !valid_identifier(&callee.name) {
        return Err(Bad);
    }
    let no = flag(&mut c, 0)?;
    if store(&mut c, 0x5c, no)? != handling {
        return Err(Bad);
    }
    let (current, after) = c.member(0x54, this)?;
    let end = c.read_shared(destroyed)?;
    if after != field {
        return Err(Bad);
    }
    let done = branch(&mut c, 0x33, current, end)?;
    let dst = c.local(0x22)?;
    let map = c.next()?;
    let class = classes.iter().find(|k| k.ty == map).ok_or(Bad)?;
    if !matches!(class.class.access, 1 | 0x11) {
        return Err(Bad);
    }
    c.ops
        .push(Op::Startup(StartupOp::Allocate { dst, kind: map }));
    let ctor = c.invoke(0x70, &[dst])?;
    let new = class.constructor(ctor, &owner.class.descriptor)?;
    let observer_map = store(&mut c, 0x5b, dst)?;
    let observer = owner.field(observer_map)?;
    if new.signature != "()V" || observer.access != 2 || observer.ty != map {
        return Err(Bad);
    }
    c.target(done)?;
    empty(&mut c)?;
    c.target(postpone)?;
    c.target(defer)?;
    let pending = store(&mut c, 0x5c, yes)?;
    if pending == handling {
        return Err(Bad);
    }
    for (id, ty) in [(handling, "Z"), (counter, "I"), (pending, "Z")] {
        let item = owner.field(id)?;
        if item.access != 2 || s.ty(item.ty as usize)? != ty {
            return Err(Bad);
        }
    }
    empty(&mut c)?;
    let mut binding = Binding {
        allowance: c.ops.len(),
        method: Some(c.finish(2)?),
        slot: 0,
        state: field,
        initial,
        destroyed,
        handling,
        counter,
        pending,
        observer_map,
        map,
        sync,
        sync_name: callee.name.clone(),
        observers: None,
    };
    binding.observers = sync::capture(s, classes, owner, state, &binding, application, locate).ok();
    Ok(binding)
}

impl Binding {
    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot >= Discovery::MAX_METHODS {
            return None;
        }
        let method = self.method.take()?;
        edges.trace(slot, &method.ops, None).ok()?;
        self.slot = slot;
        start.methods.push(Some(method));
        if let Some(mut sync) = self.observers.take()
            && let Some(extra) = sync.finish(start, slot + 1, edges, lookup)
        {
            self.allowance += extra;
            self.observers = Some(sync);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_state_pair_branches_keep_both_receivers_and_real_target() {
        let check = |pair: u16, offset: u16| {
            let bytes = [pair, offset].map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &bytes,
                pc: 0,
                ops: Vec::new(),
                registers: 5,
                outs: 2,
                this: 3,
            };
            branch(&mut c, 0x33, 0, 4)
        };
        assert_eq!(check(0x4033, 3), Ok((0, 3)));
        for (pair, off) in [
            (0x4032, 3),
            (0x0033, 3),
            (0x0433, 3),
            (0x4033, 0),
            (0x4033, 0xfff0),
        ] {
            assert!(check(pair, off).is_err());
        }
    }
}
