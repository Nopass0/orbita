//! Dispatch the signed registry event and enforce its own main-thread flag.
//! A method label cannot stand in for the actual guard or for the predicate.
use super::*;
#[path = "discovery_executor.rs"]
mod executor;
#[path = "discovery_pool.rs"]
mod pool;
#[path = "discovery_target.rs"]
pub(super) mod target;
#[path = "discovery_transition.rs"]
mod transition;
const BUILDER: &str = "Ljava/lang/StringBuilder;";
const APPEND: &str = "(Ljava/lang/String;)Ljava/lang/StringBuilder;";

pub(crate) struct Binding {
    methods: Vec<Method>,
    classes: Vec<Local>,
    pub getter_name: String,
    pub getter_signature: String,
    pub slot: usize,
    pub allowance: usize,
    pub label: u16,
    pub check: u16,
    pub flag: u16,
    pub factory: u16,
    pub predicate: u16,
    pub getter: u16,
    pub update: u16,
    pub update_name: String,
    pub update_signature: String,
    pub selection: Option<target::Binding>,
    pub transition: Option<transition::Binding>,
    pub executor: super::super::Binding,
    pub pool: Option<pool::Binding>,
    pub fields: [u16; 2],
    pub target: String,
    pub name: String,
}

fn allocate(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>, name: &str) -> Result<u8> {
    let dst = c.local(0x22)?;
    let kind = c.next()?;
    if s.ty(kind as usize)? != name {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Allocate { dst, kind }));
    Ok(dst)
}

fn literal(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>, live: &[u8]) -> Result<u8> {
    let dst = c.local(0x1a)?;
    iteration::spare(dst, live)?;
    let id = c.next()?;
    validate_message(&s.symbol(id as usize)?)?;
    c.ops.push(Op::Label(dst, id));
    Ok(dst)
}

fn failure(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>) -> Result<()> {
    let error = allocate(s, c, ILLEGAL_STATE)?;
    let builder = allocate(s, c, BUILDER)?;
    iteration::spare(builder, &[error])?;
    c.public_call(s, 0x70, &[builder], BUILDER, "<init>", "()V")?;
    let live = [error, builder];
    let prefix = literal(s, c, &live)?;
    for text in [prefix, c.this + 1] {
        c.public_call(s, 0x6e, &[builder, text], BUILDER, "append", APPEND)?;
    }
    let suffix = literal(s, c, &live)?;
    c.public_call(s, 0x6e, &[builder, suffix], BUILDER, "append", APPEND)?;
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

fn guard(s: &mut Symbols<'_, '_>, owner: &Class, m: &DexMethod) -> Result<(Method, u16, u16, u16)> {
    let mut c = Cursor::straight(s.d, &owner.class, m, 2, 2, 48)?;
    let (flag, field) = c.member(0x55, c.this)?;
    let item = owner.field(field)?;
    if item.access != 0x12 || s.ty(item.ty as usize)? != "Z" {
        return Err(Bad);
    }
    let disabled = c.branch(0x38, flag)?;
    let factory = c.end_call()?;
    let executor = c.result()?;
    let predicate = c.invoke(0x6e, &[executor])?;
    let invalid = c.boolean(&[])?;
    let accepted = c.short_jump()?;
    c.target(invalid)?;
    failure(s, &mut c)?;
    c.target(disabled)?;
    c.target(accepted)?;
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok((c.finish(2)?, field, factory, predicate))
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    classes: &[Rc<Class>],
    owner: &Class,
    method: &DexMethod,
    event: &str,
    application: u16,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Binding> {
    let mut c = Cursor::straight(s.d, &owner.class, method, 2, 2, 16)?;
    let text = c.local(0x1a)?;
    let label = c.next()?;
    if s.symbol(usize::from(label))? != method.name {
        return Err(Bad);
    }
    c.ops.push(Op::Label(text, label));
    let check = c.invoke(0x70, &[c.this, text])?;
    let checker = declared(&owner.class, check, &[2])?;
    if !checker.direct
        || !valid_identifier(&checker.name)
        || checker.signature != "(Ljava/lang/String;)V"
    {
        return Err(Bad);
    }
    let getter = c.invoke(0x6e, &[c.this + 1])?;
    let (getter_name, proto) = s.signature(s.methods.at(getter as usize)?)?;
    let state = proto.descriptor.strip_prefix("()").ok_or(Bad)?;
    if body::owner(s, getter)? != event
        || !valid_identifier(&getter_name)
        || !classes
            .iter()
            .any(|k| k.class.descriptor == state && k.class.access == 0x4011)
    {
        return Err(Bad);
    }
    let result = c.result()?;
    let update = c.invoke(0x70, &[c.this, result])?;
    let transition = declared(&owner.class, update, &[2])?;
    if !transition.direct
        || transition.signature != alloc::format!("({state})V")
        || !valid_identifier(&transition.name)
        || c.next()? != 0xe
    {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    let dispatch = c.finish(2)?;
    let (guard, flag, factory, predicate) = guard(s, owner, checker)?;
    let draft = executor::capture(s, &owner.class, factory, predicate, locate)?;
    let selection = classes
        .iter()
        .find(|k| k.class.descriptor == state)
        .and_then(|state| target::capture(s, state, event, locate).ok());
    let movement = classes
        .iter()
        .find(|k| k.class.descriptor == state)
        .and_then(|state| {
            transition::capture(s, classes, owner, state, transition, application, locate).ok()
        });
    let mut methods = vec![dispatch, guard];
    methods.extend(draft.methods);
    Ok(Binding {
        methods,
        classes: draft.locals,
        getter_name,
        getter_signature: proto.descriptor,
        slot: 0,
        allowance: 0,
        label,
        check,
        flag,
        factory,
        predicate,
        getter,
        update,
        update_name: transition.name.clone(),
        update_signature: transition.signature.clone(),
        selection,
        transition: movement,
        executor: draft.link,
        pool: draft.pool,
        fields: draft.fields,
        target: draft.target,
        name: draft.name,
    })
}

impl Binding {
    pub(super) fn resolve_target(&mut self, s: &mut Symbols<'_, '_>, event: &Class) {
        if let Some(mut binding) = self.selection.take()
            && binding
                .primary(s, event, &self.getter_name, &self.getter_signature)
                .is_ok()
        {
            self.selection = Some(binding);
        }
    }

    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        primary: &DexIndex<'_>,
        event: &str,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot + self.methods.len() > Discovery::MAX_METHODS
            || [ILLEGAL_STATE, BUILDER, EXECUTOR]
                .iter()
                .any(|c| lookup(c).is_some())
            || self.classes.iter().any(|c| {
                !lookup(&c.owner).is_some_and(|(file, ty, flags)| {
                    usize::from(file) == c.file && ty == c.ty && flags as usize == c.access
                })
            })
        {
            return None;
        }
        let owner = primary.class(event).ok()??;
        let getter = owner.method(&self.getter_name, &self.getter_signature)?;
        if getter.direct || !matches!(getter.access, 1 | 0x11) || getter.code_offset.is_none() {
            return None;
        }
        for (i, m) in self.methods.iter().enumerate() {
            edges.trace(slot + i, &m.ops, None).ok()?;
        }
        self.slot = slot;
        self.executor.slot = slot + 2;
        self.allowance = self.methods.iter().map(|m| m.ops.len()).sum();
        let after = slot + self.methods.len();
        start.methods.extend(self.methods.drain(..).map(Some));
        if let Some(mut pool) = self.pool.take()
            && let Some(extra) = pool.finish(start, after, edges, lookup)
        {
            self.allowance += extra;
            self.pool = Some(pool);
        }
        if let Some(mut binding) = self.selection.take()
            && let Some(site) = self.pool.as_ref().and_then(|p| p.affinity.as_ref())
            && let Some(extra) = binding.finish(start, site.slot + 2, edges, lookup)
        {
            self.allowance += extra;
            self.selection = Some(binding);
        }
        if let Some(mut movement) = self.transition.take()
            && let Some(site) = self.selection.as_ref()
            && movement
                .finish(start, site.slot + 4, edges, lookup)
                .is_some()
        {
            self.transition = Some(movement);
        }
        Some(())
    }
}
