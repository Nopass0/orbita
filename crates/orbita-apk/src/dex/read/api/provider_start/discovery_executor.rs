//! Verify a class that installs a pair of executor wrappers before entering
//! the static factory. Each wrapper must implement the platform's Executor.
use super::*;

pub(super) struct ExecutorDraft {
    pub methods: Vec<Method>,
    pub locals: Vec<Local>,
    pub link: super::super::super::Binding,
    pub fields: [u16; 2],
    pub target: String,
    pub name: String,
    pub pool: Option<pool::Binding>,
}

fn wrappers(
    graph: &mut Graph<'_>,
    s: &mut Symbols<'_, '_>,
    class: &Rc<Class>,
    m: &DexMethod,
) -> Result<(Method, [u16; 2])> {
    let mut c = Cursor::straight(s.d, &class.class, m, 0, 1, 15)?;
    let mut fields = [0; 2];
    for member in &mut fields {
        let dst = c.local(0x22)?;
        let kind = c.next()?;
        let name = s.ty(kind as usize)?;
        let implementation = graph.class(s, &name, &class.class.descriptor)?;
        let child = &implementation.class;
        let run = child
            .method("execute", "(Ljava/lang/Runnable;)V")
            .ok_or(Bad)?;
        if implementation.ty != kind
            || child.parent.as_deref() != Some(OBJECT)
            || child.interfaces.len() != 1
            || child.interfaces[0] != EXECUTOR
            || child.instance_fields != 0
            || !matches!(child.access, 0 | 1 | 0x10 | 0x11)
            || run.direct
            || !matches!(run.access, 1 | 0x11)
            || run.code_offset.is_none()
        {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Allocate { dst, kind }));
        let id = c.invoke(0x70, &[dst])?;
        let init = implementation.constructor(id, &class.class.descriptor)?;
        if init.signature != "()V" || init.code_units != 4 || c.take(0x69)? != dst {
            return Err(Bad);
        }
        graph.schedule(&implementation, id)?;
        let field = c.next()?;
        let item = class.field(field)?;
        if item.access != 0x1a || s.ty(item.ty as usize)? != EXECUTOR {
            return Err(Bad);
        }
        *member = field;
        c.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field,
            opcode: 0x69,
        }));
    }
    if fields[0] == fields[1] || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok((c.finish(0)?, fields))
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    caller: &DexClass,
    get: u16,
    check: u16,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<ExecutorDraft> {
    let row = s.methods.at(usize::from(get))?;
    let ty = s.d.u16(row)? as u16;
    let target = s.ty(ty as usize)?;
    let mut graph = Graph {
        draft: Draft {
            link: super::super::super::Binding {
                owner: ty,
                ..Default::default()
            },
            methods: Vec::new(),
            classes: Vec::new(),
        },
        jobs: Vec::new(),
        locate,
        file: caller.file,
        pool: false,
    };
    let class = graph.class(s, &target, &caller.descriptor)?;
    let owner = &class.class;
    let entry = declared(owner, get, &[9, 0x19])?;
    let predicate = declared(owner, check, &[1, 0x11])?;
    if class.ty != ty
        || !matches!(owner.access, 1 | 0x11)
        || owner.static_fields != 3
        || !owner.interfaces.is_empty()
        || !class.constants.is_empty()
        || !entry.direct
        || !valid_identifier(&entry.name)
        || entry.signature != alloc::format!("(){target}")
        || predicate.direct
        || !valid_identifier(&predicate.name)
        || predicate.signature != "()Z"
        || !class.fields.iter().any(|f| f.ty == ty && f.access == 0x4a)
    {
        return Err(Bad);
    }
    let parent = graph.class(s, owner.parent.as_deref().ok_or(Bad)?, &target)?;
    let base = &parent.class;
    if base.parent.as_deref() != Some(OBJECT)
        || !base.interfaces.is_empty()
        || base.access != 0x401
        || !base
            .method(&predicate.name, "()Z")
            .is_some_and(|m| m.access == 0x401 && !m.direct)
    {
        return Err(Bad);
    }
    let init = class.initializer()?;
    graph.schedule(&class, init.id)?;
    let (body, fields) = wrappers(&mut graph, s, &class, init)?;
    if graph.jobs.len() != 3 {
        return Err(Bad);
    }
    graph.draft.methods.push(body);
    for i in 1..=2 {
        let sub = graph.jobs[i].clone();
        let method = sub.constructor(graph.draft.link.ids[i], &target)?;
        let body = graph.construct(s, &sub, method)?;
        graph.draft.methods.push(body);
    }
    if graph.jobs.len() != 3 {
        return Err(Bad);
    }
    let draft = graph.draft;
    draft.depth(0, 0, &mut 8)?;
    let pool = pool::capture(s, &draft, &class, entry, predicate, locate).ok();
    let locals = draft
        .classes
        .iter()
        .map(|c| Local {
            file: caller.file,
            ty: c.ty,
            access: c.class.access,
            owner: c.class.descriptor.clone(),
        })
        .collect();
    Ok(ExecutorDraft {
        pool,
        methods: draft.methods,
        locals,
        link: draft.link,
        fields,
        target,
        name: entry.name.clone(),
    })
}
