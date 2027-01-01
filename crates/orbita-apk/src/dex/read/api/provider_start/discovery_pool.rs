//! Verify a volatile singleton with a class monitor, a second null check
//! inside the lock and a catch-all that releases the same monitor.
use super::*;
use crate::dex::ClassId;
#[path = "discovery_affinity.rs"]
mod affinity;

pub(crate) struct Binding {
    methods: Vec<Method>,
    classes: Vec<Local>,
    catch: usize,
    pub slot: usize,
    pub field: u16,
    pub graph: super::super::super::Binding,
    pub predicate: String,
    pub affinity: Option<affinity::Binding>,
}

fn returns(c: &mut Cursor<'_>, field: u16) -> Result<()> {
    let src = c.read_shared(field)?;
    if c.take(0x11)? != src {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(src)));
    Ok(())
}

fn singleton(
    c: &mut Cursor<'_>,
    ty: u16,
    field: u16,
) -> Result<(u16, usize, usize, usize, usize, usize)> {
    let current = c.read_shared(field)?;
    let absent = c.branch(0x38, current)?;
    returns(c, field)?;
    c.target(absent)?;
    let lock = c.local(0x1c)?;
    if c.next()? != ty {
        return Err(Bad);
    }
    c.ops.push(Op::Class(lock, ClassId::Defined(22)));
    c.monitor(lock, true)?;
    let first = c.pc;
    let cached = c.read_shared(field)?;
    iteration::spare(cached, &[lock])?;
    let release = c.branch(0x39, cached)?;
    let dst = c.local(0x22)?;
    iteration::spare(dst, &[lock])?;
    if c.next()? != ty {
        return Err(Bad);
    }
    c.ops
        .push(Op::Startup(StartupOp::Allocate { dst, kind: ty }));
    let ctor = c.invoke(0x70, &[dst])?;
    c.store_shared(dst, field)?;
    c.target(release)?;
    c.monitor(lock, false)?;
    let end = c.pc;
    returns(c, field)?;
    let handler = c.pc;
    let catch = c.ops.len();
    let error = c.local(0x0d)?;
    iteration::spare(error, &[lock])?;
    c.ops.push(Op::Startup(StartupOp::Catch(error)));
    c.monitor(lock, false)?;
    let exit = c.pc;
    c.throw(error)?;
    Ok((ctor, first, end, handler, catch, exit))
}

fn factory(
    d: &File<'_>,
    class: &Class,
    method: &DexMethod,
    field: u16,
) -> Result<(Method, usize, u16)> {
    let at = method.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    let n = method.code_units;
    if !(2..=16).contains(&registers)
        || n != 28
        || d.word(at + 12)? != n
        || d.u16(at + 2)? != 0
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 2
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 1,
        this: registers as u8,
    };
    let (ctor, first, end, handler, catch, exit) = singleton(&mut c, class.ty, field)?;
    let last = guarded(
        d,
        at + 16 + n * 2,
        [(first, end), (handler + 1, exit)],
        handler,
    )?;
    isolated(&class.class, method, last)?;
    Ok((c.finish(0)?, catch, ctor))
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    prior: &Draft,
    class: &Rc<Class>,
    entry: &DexMethod,
    predicate: &DexMethod,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Binding> {
    let field = class
        .fields
        .iter()
        .find(|f| f.access == 0x4a && f.ty == class.ty)
        .ok_or(Bad)?
        .id;
    let (body, catch, ctor) = factory(s.d, class, entry, field)?;
    let init = class.constructor(ctor, &class.class.descriptor)?;
    if init.access != 0x10002 || init.signature != "()V" {
        return Err(Bad);
    }
    let mut graph = Graph {
        draft: Draft {
            link: super::super::super::Binding {
                owner: class.ty,
                ..Default::default()
            },
            classes: prior.classes.clone(),
            methods: Vec::new(),
        },
        jobs: Vec::new(),
        locate,
        file: class.class.file,
        pool: true,
    };
    graph.schedule(class, ctor)?;
    while graph.draft.methods.len() < graph.jobs.len() {
        let i = graph.draft.methods.len();
        let owner = graph.jobs[i].clone();
        let id = graph.draft.link.ids[i];
        let method = owner.constructor(id, &owner.class.descriptor)?;
        let body = graph.construct(s, &owner, method)?;
        graph.draft.methods.push(body);
    }
    let draft = graph.draft;
    draft.depth(0, 0, &mut 32)?;
    let pool = draft.link.pool.as_ref().ok_or(Bad)?;
    if draft
        .classes
        .iter()
        .any(|c| c.text.is_some() && c.ty != pool.factory)
    {
        return Err(Bad);
    }
    let classes = draft
        .classes
        .iter()
        .skip(prior.classes.len())
        .map(|k| Local {
            file: k.class.file,
            ty: k.ty,
            access: k.class.access,
            owner: k.class.descriptor.clone(),
        })
        .collect();
    let linked = affinity::capture(s, &draft, class, predicate).ok();
    let mut methods = vec![body];
    methods.extend(draft.methods);
    let affinity = linked.map(|(a, bodies)| {
        methods.extend(bodies);
        a
    });
    Ok(Binding {
        methods,
        classes,
        catch,
        slot: 0,
        field,
        graph: draft.link,
        predicate: predicate.name.clone(),
        affinity,
    })
}

impl Binding {
    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        if slot + self.methods.len() > Discovery::MAX_METHODS
            || PLATFORM.iter().any(|p| lookup(p).is_some())
            || self.classes.iter().any(|c| {
                !lookup(&c.owner).is_some_and(|(f, t, v)| {
                    usize::from(f) == c.file && t == c.ty && v as usize == c.access
                })
            })
        {
            return None;
        }
        if self.affinity.is_some() && lookup(affinity::LOOPER).is_some() {
            self.affinity = None;
            self.methods.truncate(self.graph.ids.len() + 1);
        }
        if let Some(check) = &mut self.affinity {
            check.slot = slot + self.graph.ids.len() + 1;
        }
        for (i, m) in self.methods.iter().enumerate() {
            edges
                .trace(slot + i, &m.ops, (i == 0).then_some(self.catch))
                .ok()?;
        }
        let allowance = self.methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        self.graph.slot = slot + 1;
        start.methods.extend(self.methods.drain(..).map(Some));
        Some(allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_volatile_factory_preserves_both_reads_and_unlocks() {
        let words = [
            0x62, 11, 0x38, 5, 0x62, 11, 0x11, 0x1c, 4, 0x1d, 0x162, 11, 0x139, 9, 0x122, 4,
            0x1070, 17, 1, 0x169, 11, 0x1e, 0x62, 11, 0x11, 0x10d, 0x1e, 0x127,
        ];
        let checked = |words: [u16; 28]| {
            let bytes = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &bytes,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                outs: 1,
                this: 2,
            };
            singleton(&mut c, 4, 11)
        };
        assert_eq!(checked(words), Ok((17, 10, 22, 25, 14, 27)));
        for (i, bad) in [
            (5, 12),
            (8, 5),
            (11, 12),
            (13, 7),
            (18, 0),
            (20, 12),
            (21, 0x11e),
            (26, 0x11e),
            (27, 0x27),
        ] {
            let mut broken = words;
            broken[i] = bad;
            assert!(checked(broken).is_err());
        }
    }
}
