//! Resolve an inherited map size getter and the registry's observer tests.
//! All control-flow edges, including the back edge and weak-owner failure,
//! must be valid before a synchronization call can be admitted.
use super::*;
#[path = "discovery_observers.rs"]
mod observers;
const ENTRY: &str = "Ljava/util/Map$Entry;";

pub(crate) struct Sync {
    methods: Vec<Method>,
    observer: Local,
    pub slot: usize,
    pub weak: u16,
    pub get: u16,
    pub interface: u16,
    pub check: u16,
    pub size: u16,
    pub declaration: u16,
    pub field: u16,
    pub endpoints: [u16; 3],
}

struct Map<'a> {
    child: &'a Class,
    base: &'a Class,
    owner: &'a Class,
    state: &'a Class,
    movement: &'a Binding,
}

impl Map<'_> {
    fn inherited(&self, s: &mut Symbols<'_, '_>, id: u16, sig: &str) -> Result<&DexMethod> {
        let (name, proto) = s.signature(s.methods.at(id as usize)?)?;
        if !valid_identifier(&name)
            || body::owner(s, id)? != self.child.class.descriptor
            || proto.descriptor != sig
            || self.child.class.method(&name, sig).is_some()
        {
            return Err(Bad);
        }
        let declared = self.base.class.method(&name, sig).ok_or(Bad)?;
        if declared.direct || !matches!(declared.access, 1 | 0x11) || declared.code_offset.is_none()
        {
            return Err(Bad);
        }
        Ok(declared)
    }
    fn load(&self, c: &mut Cursor<'_>, field: u16) -> Result<u8> {
        let (dst, id) = c.member(0x54, c.this)?;
        if field != id {
            return Err(Bad);
        }
        Ok(dst)
    }
    fn size(&self, s: &mut Symbols<'_, '_>, id: u16) -> Result<(Method, u16, u16)> {
        let method = self.inherited(s, id, "()I")?;
        let mut c = Cursor::straight(s.d, &self.base.class, method, 1, 0, 3)?;
        let (value, field) = c.member(0x52, c.this)?;
        let item = self.base.field(field)?;
        if item.access != 2 || s.ty(item.ty as usize)? != "I" || c.take(0xf)? != value {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(value)));
        Ok((c.finish(1)?, method.id, field))
    }
}

fn backward(c: &mut Cursor<'_>, (pc, ip): (usize, usize)) -> Result<()> {
    let from = c.pc;
    let delta = c.take(0x28)? as i8;
    if delta >= 0 || from.checked_add_signed(delta as isize) != Some(pc) || ip >= c.ops.len() {
        return Err(Bad);
    }
    c.ops.push(Op::Goto(u16::try_from(ip).map_err(|_| Bad)?));
    Ok(())
}

fn missing(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>) -> Result<()> {
    let error = allocate(s, c, ILLEGAL_STATE)?;
    let text = literal(s, c, &[error])?;
    c.public_call(
        s,
        0x70,
        &[error, text],
        ILLEGAL_STATE,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    let skip = c.short_jump()?;
    let handler = (c.pc, c.ops.len());
    c.throw(error)?;
    c.target(skip)?;
    backward(c, handler)
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    classes: &[Rc<Class>],
    owner: &Class,
    state: &Class,
    movement: &Binding,
    application: u16,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Sync> {
    let child = classes.iter().find(|k| k.ty == movement.map).ok_or(Bad)?;
    let parent = child.class.parent.as_deref().ok_or(Bad)?;
    let base = classes
        .iter()
        .find(|k| k.class.descriptor == parent)
        .ok_or(Bad)?;
    let process = classes.iter().find(|k| k.ty == application).ok_or(Bad)?;
    if !matches!(base.class.access, 1 | 0x401) {
        return Err(Bad);
    }
    let map = Map {
        child,
        base,
        owner,
        state,
        movement,
    };
    let m = declared(&owner.class, movement.sync, &[2])?;
    let mut c = Cursor::straight(s.d, &owner.class, m, 1, 2, 96)?;
    let (reference, weak) = c.member(0x54, c.this)?;
    let item = owner.field(weak)?;
    if item.access != 0x12 || s.ty(item.ty as usize)? != WEAK {
        return Err(Bad);
    }
    let get = c.public_call(s, 0x6e, &[reference], WEAK, "get", "()Ljava/lang/Object;")?;
    let target = c.result()?;
    if c.take(0x1f)? != target {
        return Err(Bad);
    }
    let interface = c.next()?;
    let name = s.ty(interface as usize)?;
    if !process.class.interfaces.contains(&name)
        || !classes
            .iter()
            .any(|k| k.ty == interface && k.class.access & 0x200 != 0)
    {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Cast {
        object: target,
        interface,
    }));
    let absent = c.branch(0x38, target)?;
    let again = (c.pc, c.ops.len());
    let check = c.invoke(0x70, &[c.this])?;
    let predicate = declared(&owner.class, check, &[2])?;
    if !predicate.direct || !valid_identifier(&predicate.name) || predicate.signature != "()Z" {
        return Err(Bad);
    }
    let synced = c.int_result()?;
    let zero = flag(&mut c, 0)?;
    iteration::spare(synced, &[target])?;
    iteration::spare(zero, &[synced, target])?;
    let done = c.branch(0x39, synced)?;
    if store(&mut c, 0x5c, zero)? != movement.pending {
        return Err(Bad);
    }
    let (test, size, observer, endpoints) = observers::check(s, &map, predicate, classes, locate)?;
    observers::passes(s, &map, &observer, &mut c, target, &name)?;
    backward(&mut c, again)?;
    c.target(done)?;
    if store(&mut c, 0x5c, zero)? != movement.pending {
        return Err(Bad);
    }
    empty(&mut c)?;
    c.target(absent)?;
    missing(s, &mut c)?;
    let (length, declaration, field) = map.size(s, size)?;
    let observer = Local {
        file: owner.class.file,
        ty: observer.ty,
        owner: observer.class.descriptor.clone(),
        access: observer.class.access,
    };
    Ok(Sync {
        methods: vec![c.finish(1)?, test, length],
        observer,
        slot: 0,
        weak,
        get,
        interface,
        check,
        size,
        declaration,
        field,
        endpoints,
    })
}

impl Sync {
    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        let o = &self.observer;
        if slot + 3 > Discovery::MAX_METHODS
            || self.methods.len() != 3
            || lookup(ENTRY).is_some()
            || !lookup(&o.owner).is_some_and(|(f, t, v)| {
                f as usize == o.file && t == o.ty && v as usize == o.access
            })
        {
            return None;
        }
        for (i, m) in self.methods.iter().enumerate() {
            edges.trace(slot + i, &m.ops, None).ok()?;
        }
        let allowance = self.methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        start.methods.extend(self.methods.drain(..).map(Some));
        Some(allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_observer_loop_must_land_on_the_checked_site() {
        let checked = |word: u16, pc, ip| {
            let bytes = [0u16, 0, 0, word].map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &bytes,
                pc: 3,
                ops: vec![Op::Nop, Op::Nop],
                registers: 2,
                outs: 1,
                this: 1,
            };
            backward(&mut c, (pc, ip))
        };
        assert_eq!(checked(0xfe28, 1, 0), Ok(()));
        for (word, pc, ip) in [
            (0xff28, 1, 0),
            (0xfe28, 1, 2),
            (0x128, 4, 0),
            (0xfc28, 0, 0),
            (0xfe29, 1, 0),
        ] {
            assert!(checked(word, pc, ip).is_err());
        }
    }
}
