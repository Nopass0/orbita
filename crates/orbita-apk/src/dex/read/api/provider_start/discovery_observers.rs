//! Check the complete nonempty-map path even though the first event reaches
//! this registry before observer registration.
use super::*;

fn item(
    s: &mut Symbols<'_, '_>,
    map: &Map<'_>,
    c: &mut Cursor<'_>,
    live: &[u8],
) -> Result<(u8, u16)> {
    let object = map.load(c, map.movement.observer_map)?;
    iteration::spare(object, live)?;
    let id = c.invoke(0x6e, &[object])?;
    map.inherited(s, id, "()Ljava/util/Map$Entry;")?;
    let entry = c.result()?;
    iteration::spare(entry, live)?;
    Ok((entry, id))
}

fn value(
    s: &mut Symbols<'_, '_>,
    c: &mut Cursor<'_>,
    entry: u8,
    live: &[u8],
) -> Result<(u8, u16, u16, u16)> {
    let get = c.public_call(s, 0x72, &[entry], ENTRY, "getValue", "()Ljava/lang/Object;")?;
    let object = c.result()?;
    iteration::spare(object, live)?;
    if c.take(0x1f)? != object {
        return Err(Bad);
    }
    let interface = c.next()?;
    c.ops
        .push(Op::Startup(StartupOp::Cast { object, interface }));
    let (dst, field) = c.member(0x54, object)?;
    iteration::spare(dst, live)?;
    Ok((dst, interface, field, get))
}

fn state(
    s: &mut Symbols<'_, '_>,
    map: &Map<'_>,
    observer: &Class,
    c: &mut Cursor<'_>,
    entry: u8,
    live: &[u8],
) -> Result<u8> {
    let (dst, ty, field, _) = value(s, c, entry, live)?;
    let member = observer.field(field)?;
    if ty != observer.ty
        || member.ty != map.state.ty
        || !members::accessible_to(
            member.access,
            &observer.class.descriptor,
            &map.owner.class.descriptor,
        )
        || member.access & 8 != 0
    {
        return Err(Bad);
    }
    Ok(dst)
}

pub(super) fn check(
    s: &mut Symbols<'_, '_>,
    map: &Map<'_>,
    m: &DexMethod,
    classes: &[Rc<Class>],
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(Method, u16, Rc<Class>, [u16; 3])> {
    let mut c = Cursor::straight(s.d, &map.owner.class, m, 1, 1, 50)?;
    let collection = map.load(&mut c, map.movement.observer_map)?;
    let size = c.invoke(0x6e, &[collection])?;
    let count = c.int_result()?;
    let yes = flag(&mut c, 1)?;
    iteration::spare(yes, &[count])?;
    let nonempty = c.branch(0x39, count)?;
    if c.take(0xf)? != yes {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(yes)));
    c.target(nonempty)?;
    let (first, eldest) = item(s, map, &mut c, &[yes])?;
    let (start, ty, field, get) = value(s, &mut c, first, &[yes])?;
    let mut graph = Graph {
        draft: Draft {
            link: Default::default(),
            methods: Vec::new(),
            classes: classes.to_vec(),
        },
        jobs: Vec::new(),
        locate,
        file: map.owner.class.file,
        pool: false,
    };
    let name = s.ty(ty as usize)?;
    let observer = graph.class(s, &name, &map.owner.class.descriptor)?;
    let member = observer.field(field)?;
    if observer.ty != ty
        || observer.class.parent.as_deref() != Some(OBJECT)
        || member.access != 0
        || member.ty != map.state.ty
        || !same_package(&name, &map.owner.class.descriptor)
    {
        return Err(Bad);
    }
    let (last, newest) = item(s, map, &mut c, &[yes, start])?;
    if newest == eldest {
        return Err(Bad);
    }
    let end = state(s, map, &observer, &mut c, last, &[yes, start])?;
    let different = branch(&mut c, 0x33, start, end)?;
    let registry = map.load(&mut c, map.movement.state)?;
    iteration::spare(registry, &[yes, end])?;
    let pending = branch(&mut c, 0x33, registry, end)?;
    let done = c.short_jump()?;
    c.target(different)?;
    c.target(pending)?;
    if flag(&mut c, 0)? != yes {
        return Err(Bad);
    }
    c.target(done)?;
    if c.take(0xf)? != yes {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(yes)));
    Ok((c.finish(1)?, size, observer, [eldest, newest, get]))
}

fn compare(
    s: &mut Symbols<'_, '_>,
    map: &Map<'_>,
    c: &mut Cursor<'_>,
    left: u8,
    right: u8,
    owner: u8,
) -> Result<u8> {
    c.public_call(
        s,
        0x6e,
        &[left, right],
        &map.state.class.descriptor,
        "compareTo",
        "(Ljava/lang/Enum;)I",
    )?;
    let result = c.int_result()?;
    iteration::spare(result, &[owner])?;
    Ok(result)
}

fn pass(map: &Map<'_>, c: &mut Cursor<'_>, owner: u8, interface: &str) -> Result<u16> {
    let id = c.invoke(0x70, &[c.this, owner])?;
    let body = declared(&map.owner.class, id, &[2])?;
    if !valid_identifier(&body.name)
        || !body.direct
        || body.signature != alloc::format!("({interface})V")
    {
        return Err(Bad);
    }
    Ok(id)
}

pub(super) fn passes(
    s: &mut Symbols<'_, '_>,
    map: &Map<'_>,
    observer: &Class,
    c: &mut Cursor<'_>,
    owner: u8,
    interface: &str,
) -> Result<()> {
    if map
        .state
        .class
        .method("compareTo", "(Ljava/lang/Enum;)I")
        .is_some()
    {
        return Err(Bad);
    }
    let current = map.load(c, map.movement.state)?;
    iteration::spare(current, &[owner])?;
    let (first, eldest) = item(s, map, c, &[owner, current])?;
    let start = state(s, map, observer, c, first, &[owner, current])?;
    let direction = compare(s, map, c, current, start, owner)?;
    let advance = c.branch(0x3b, direction)?;
    let backward = pass(map, c, owner, interface)?;
    c.target(advance)?;
    let (last, newest) = item(s, map, c, &[owner])?;
    let (flag, field) = c.member(0x55, c.this)?;
    iteration::spare(flag, &[owner, last])?;
    if newest == eldest || field != map.movement.pending {
        return Err(Bad);
    }
    let reentered = c.branch(0x39, flag)?;
    let empty = c.branch(0x38, last)?;
    let current = map.load(c, map.movement.state)?;
    iteration::spare(current, &[owner, last])?;
    let end = state(s, map, observer, c, last, &[owner, current])?;
    let direction = compare(s, map, c, current, end, owner)?;
    let idle = c.branch(0x3d, direction)?;
    if pass(map, c, owner, interface)? == backward {
        return Err(Bad);
    }
    c.target(reentered)?;
    c.target(empty)?;
    c.target(idle)
}
