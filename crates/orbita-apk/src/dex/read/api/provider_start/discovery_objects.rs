//! Link one bounded allocation graph. A `<clinit>` is executable only after
//! every constructor, parent, field and class-initialization edge is resolved.
//! Work is queued by DEX method ID, never driven by an APK instruction pointer.
use super::*;
use alloc::rc::Rc;
#[path = "discovery_activation.rs"]
pub(super) mod activation;
#[path = "discovery_constants.rs"]
mod constants;
#[path = "discovery_constructors.rs"]
mod constructors;
#[path = "discovery_deferred.rs"]
pub(in super::super) mod deferred;
#[path = "discovery_members.rs"]
mod members;
use members::Class;

const ENUM: &str = "Ljava/lang/Enum;";
const RUNNABLE: &str = "Ljava/lang/Runnable;";
const ITERABLE: &str = "Ljava/lang/Iterable;";
const EXECUTOR: &str = "Ljava/util/concurrent/Executor;";
const THREAD_FACTORY: &str = "Ljava/util/concurrent/ThreadFactory;";
const THREAD: &str = "Ljava/lang/Thread;";
const EXECUTORS: &str = "Ljava/util/concurrent/Executors;";
const EXECUTOR_SERVICE: &str = "Ljava/util/concurrent/ExecutorService;";
const ATOMIC_INT: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const WEAK: &str = "Ljava/lang/ref/WeakReference;";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicReference;";
const ARRAY_LIST: &str = "Ljava/util/ArrayList;";
const WEAK_MAP: &str = "Ljava/util/WeakHashMap;";
const PLATFORM: [&str; 16] = [
    OBJECT,
    ENUM,
    RUNNABLE,
    ITERABLE,
    EXECUTOR,
    STRING,
    WEAK,
    ATOMIC,
    ARRAY_LIST,
    MAP,
    WEAK_MAP,
    THREAD_FACTORY,
    THREAD,
    EXECUTORS,
    EXECUTOR_SERVICE,
    ATOMIC_INT,
];

#[derive(Default)]
pub(crate) struct Binding {
    pub slot: usize,
    pub ids: Vec<u16>,
    pub singleton: u16,
    pub owner: u16,
    pub imports: Vec<(u16, u16, &'static str)>,
    pub constants: Vec<(u16, i64)>,
    pub labels: Vec<(u16, String)>,
    // Static enum field and the initializer that must run before a read.
    pub readers: Vec<(u16, u16)>,
    pub pool: Option<PoolSite>,
}

pub(crate) struct PoolSite {
    pub method: u16,
    pub service: u16,
    pub factory: u16,
    pub create: u16,
    pub field: u16,
    pub label: u16,
    pub name: String,
}

pub(super) struct Draft {
    link: Binding,
    methods: Vec<Method>,
    classes: Vec<Rc<Class>>,
}

// Incoming classes belong to the exact same signed DEX. Keep each decoded
// declaration only during linking, not in the plan used by the event.
struct Graph<'a> {
    draft: Draft,
    jobs: Vec<Rc<Class>>,
    locate: &'a dyn Fn(&str) -> Option<usize>,
    file: usize,
    pool: bool,
}

impl Graph<'_> {
    fn schedule(&mut self, class: &Rc<Class>, id: u16) -> Result<()> {
        let ids = &mut self.draft.link.ids;
        if let Some(i) = ids.iter().position(|&x| x == id) {
            if self.jobs[i].ty != class.ty {
                return Err(Bad);
            }
            return Ok(());
        }
        if ids.len() >= 24 {
            return Err(Error::Limit);
        }
        ids.push(id);
        self.jobs.push(class.clone());
        Ok(())
    }

    fn singleton(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        owner: &Rc<Class>,
        method: &DexMethod,
    ) -> Result<Method> {
        let mut c = Cursor::straight(symbols.d, &owner.class, method, 0, 1, 8)?;
        let dst = c.local(0x22)?;
        if c.next()? != owner.ty {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Allocate {
            dst,
            kind: owner.ty,
        }));
        let id = c.invoke(0x70, &[dst])?;
        let init = owner.constructor(id, &owner.class.descriptor)?;
        if init.signature != "()V" || c.take(0x69)? != dst {
            return Err(Bad);
        }
        self.schedule(owner, id)?;
        let field = c.next()?;
        let item = owner.field(field)?;
        if item.access != 0x1a
            || item.ty != owner.ty
            || owner.class.static_fields != owner.constants.len() + 1
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        self.draft.link.singleton = field;
        self.draft.link.constants.clone_from(&owner.constants);
        c.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field,
            opcode: 0x69,
        }));
        c.ops.push(Op::Return(None));
        c.finish(0)
    }
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        entry: &Local,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let mut graph = Graph {
            draft: Self {
                link: Binding {
                    owner: entry.ty,
                    ..Binding::default()
                },
                methods: Vec::new(),
                classes: Vec::new(),
            },
            jobs: Vec::new(),
            locate,
            file: entry.file,
            pool: false,
        };
        let class = graph.class(symbols, &entry.owner, &entry.owner)?;
        if class.ty != entry.ty || class.class.access != entry.access {
            return Err(Bad);
        }
        graph.schedule(&class, class.initializer()?.id)?;
        while graph.draft.methods.len() < graph.jobs.len() {
            let i = graph.draft.methods.len();
            let owner = graph.jobs[i].clone();
            let id = graph.draft.link.ids[i];
            let m = owner.class.methods.iter().find(|m| m.id == id).ok_or(Bad)?;
            let body = if i == 0 {
                graph.singleton(symbols, &owner, m)?
            } else if m.name == "<clinit>" {
                graph.enumeration(symbols, &owner, m)?
            } else {
                graph.construct(symbols, &owner, m)?
            };
            graph.draft.methods.push(body);
        }
        let draft = graph.draft;
        draft.depth(0, 0, &mut 64)?;
        Ok(draft)
    }

    // The object receiver can also be passed through this(...) or super(...).
    // Count calls (including repeats) rather than just unique method IDs.
    fn depth(&self, i: usize, depth: usize, fuel: &mut usize) -> Result<()> {
        *fuel = fuel.checked_sub(1).ok_or(Error::Limit)?;
        if depth >= 10 {
            return Err(Error::Limit);
        }
        for op in &self.methods[i].ops {
            let id = match op {
                Op::Invoke {
                    target: Call::Local(id),
                    ..
                } => *id as u16,
                Op::Startup(StartupOp::ReadStatic { field, .. }) => {
                    self.link
                        .readers
                        .iter()
                        .find(|(f, _)| f == field)
                        .ok_or(Bad)?
                        .1
                }
                _ => continue,
            };
            if let Some(j) = self.link.ids.iter().position(|&n| n == id) {
                self.depth(j, depth + 1, fuel)?;
            } else if !self.link.imports.iter().any(|(m, _, _)| *m == id) {
                return Err(Bad);
            }
        }
        Ok(())
    }

    pub(super) fn finish(
        mut self,
        edges: &mut early::Edges,
        start: &mut ProviderStart,
        slot: usize,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<Binding> {
        if slot + self.methods.len() > Discovery::MAX_METHODS
            || PLATFORM.iter().any(|s| lookup(s).is_some())
            || self.classes.iter().any(|c| {
                !lookup(&c.class.descriptor).is_some_and(|(f, t, v)| {
                    usize::from(f) == c.class.file && t == c.ty && v as usize == c.class.access
                })
            })
        {
            return None;
        }
        for (i, m) in self.methods.iter().enumerate() {
            edges.trace(slot + i, &m.ops, None).ok()?;
        }
        self.link.slot = slot;
        start.methods.extend(self.methods.into_iter().map(Some));
        Some(self.link)
    }
}
