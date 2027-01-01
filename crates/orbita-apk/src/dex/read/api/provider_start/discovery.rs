//! A provider obtains its installed context before dispatching to a
//! package-local lazy initializer. All DEX references remain member-local.
use super::*;
#[path = "discovery_body.rs"]
mod body;
#[path = "discovery_fields.rs"]
mod fields;
#[path = "discovery_trace.rs"]
mod trace;

const OBJECT: &str = "Ljava/lang/Object;";
const HASH_SET: &str = "Ljava/util/HashSet;";
const SET: &str = "Ljava/util/Set;";
const TABLE: &str = "Ljava/util/Map;";
const RUNTIME: &str = "Ljava/lang/RuntimeException;";

pub(crate) struct Discovery {
    pub index: usize,
    pub slot: usize,
    pub file: usize,
    pub ty: usize,
    owner: String,
    pub init: u16,
    pub create: u16,
    pub context: u16,
    pub application: u16,
    pub target: String,
    pub helper: u16,
    pub factory: u16,
    pub start: u16,
    pub name: String,
    pub clinit: u16,
    pub constructor: u16,
    pub section: (u16, String),
    pub instance: u16,
    pub lock: u16,
    pub context_field: u16,
    pub collections: [(u16, u16, u16); 2],
    pub lock_ty: u16,
    pub object_init: u16,
    pub trace: Option<trace::Trace>,
    edges: early::Edges,
    // Optional method groups publish their service edges only as a whole.
    extensions: Vec<(usize, early::Edges)>,
}

impl Discovery {
    // One shared bound for linked bodies and their runtime counters.
    pub(crate) const MAX_METHODS: usize = 128;
    pub(crate) fn check_class(&self, class: ClassLocation<'_>) -> Result<()> {
        if class.file != self.file
            || class.type_id != self.ty
            || class.descriptor != self.owner
            || class.parent != PROVIDER
            || class.parent_definition.is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(crate) fn allows(
        &self,
        index: usize,
        from: usize,
        to: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        index.checked_sub(self.slot).is_some_and(|key| {
            if let Some((_, edges)) = self
                .extensions
                .iter()
                .rev()
                .find(|(first, _)| key >= *first)
            {
                edges.allows(key, from, to, cost, changed)
            } else if key < 5 {
                self.edges.allows(key, from, to, cost, changed)
            } else {
                self.trace
                    .as_ref()
                    .is_some_and(|t| t.edges.allows(key, from, to, cost, changed))
            }
        })
    }
}

pub(crate) struct DiscoveryDraft {
    link: Discovery,
    methods: [Method; 5],
    trace: Option<trace::Draft>,
}

fn local(
    symbols: &mut Symbols<'_, '_>,
    d: &File<'_>,
    file: usize,
    owner: &str,
    parent: &str,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(usize, DexClass)> {
    let row = locate(owner).ok_or(Bad)?;
    if row >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * row;
    let class = next::local_class(symbols, file, def, owner, parent)?;
    if !class.interfaces.is_empty() {
        return Err(Error::Framework);
    }
    Ok((def, class))
}

fn declared<'a>(class: &'a DexClass, id: u16, access: &[usize]) -> Result<&'a DexMethod> {
    let method = class.methods.iter().find(|m| m.id == id).ok_or(Bad)?;
    if !access.contains(&method.access) || method.code_offset.is_none() || method.code_units == 0 {
        return Err(Bad);
    }
    Ok(method)
}

impl DiscoveryDraft {
    pub(crate) fn capture(
        bytes: &[u8],
        file: usize,
        ordinal: usize,
        owner: &str,
        index: usize,
        names: &[&str],
        locate: impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = File(bytes);
        if !(1..=32).contains(&file) || ordinal >= d.word(96)? || !(2..16).contains(&index) {
            return Err(Bad);
        }
        let def = d.word(100)? + 32 * ordinal;
        let mut work = 128 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let ty = d.word(def)?;
        let class = next::local_class(&mut symbols, file, def, owner, PROVIDER)?;
        if !class.interfaces.is_empty()
            || class.static_fields != 0
            || class.instance_fields != 0
            || d.word(def + 28)? != 0
            || class.methods.iter().any(|m| m.name == "<clinit>")
            || class.method("attachInfo", ATTACH).is_some()
            || class
                .method("getContext", "()Landroid/content/Context;")
                .is_some()
        {
            return Err(Error::Framework);
        }
        let init = class.method("<init>", "()V").ok_or(Bad)?;
        let create = class.method("onCreate", "()Z").ok_or(Bad)?;
        if !init.direct
            || init.access != 0x10001
            || create.direct
            || !matches!(create.access, 1 | 0x11)
            || init.code_units != 4
        {
            return Err(Bad);
        }
        isolated(
            &class,
            init,
            init.code_offset.ok_or(Bad)? + 16 + 2 * init.code_units,
        )?;
        let mut scope = Scope::fields(&mut symbols, def, &class)?;
        let constructor = lower::compile(&mut symbols, &mut scope, init)?;
        if scope
            .external
            .get(&u16::try_from(d.word(def + 8)?).map_err(|_| Bad)?)
            != Some(&Service::Base)
            || scope.constructors.len() != 1
            || !matches!(
                &constructor.ops[..],
                [
                    Op::Invoke {
                        target: Call::ProviderInit,
                        argc: 1,
                        ..
                    },
                    Op::Return(None)
                ]
            )
        {
            return Err(Bad);
        }
        let mut c = Cursor::straight(&d, &class, create, 1, 2, 64)?;
        let sites = c.discovery_callback(&mut symbols, &mut scope, owner)?;
        let callback = c.finish(1)?;
        // The null and deferred branches are type-checked. They cannot be
        // turned into success by omitting their logging or exception calls.
        let (_, error) = local(&mut symbols, &d, file, &sites.error, RUNTIME, &locate)?;
        declared(&error, sites.error_init, &[0x10001])?;
        let (_, logger) = local(&mut symbols, &d, file, &sites.logger, OBJECT, &locate)?;
        declared(&logger, sites.warning, &[9, 0x19])?;
        let (base, helper) = local(&mut symbols, &d, file, &sites.target, OBJECT, &locate)?;
        let layout = fields::Layout::read(&mut symbols, base, &helper)?;
        let factory = declared(&helper, sites.factory, &[9, 0x19])?;
        let run = declared(&helper, sites.start, &[0, 1, 0x10, 0x11])?;
        let clinit = helper.method("<clinit>", "()V").ok_or(Bad)?;
        let ctor = helper
            .method("<init>", "(Landroid/content/Context;)V")
            .ok_or(Bad)?;
        if !factory.direct
            || run.direct
            || !clinit.direct
            || clinit.access != 0x10008
            || !ctor.direct
            || !matches!(ctor.access, 0x10000 | 0x10001 | 0x10002)
        {
            return Err(Bad);
        }
        let mut c = Cursor::straight(&d, &helper, clinit, 0, 1, 16)?;
        let (lock_ty, object_init) = c.shared_lock(&mut symbols, layout.lock)?;
        let shared = c.finish(0)?;
        let mut c = Cursor::straight(&d, &helper, ctor, 2, 1, 48)?;
        let collections =
            c.initializer_members(&mut symbols, &layout, sites.application, object_init)?;
        let members = c.finish(2)?;
        let helper_ty = u16::try_from(d.word(base)?).map_err(|_| Bad)?;
        let (get, handler) = body::factory(&d, &helper, factory, helper_ty, &layout, ctor.id)?;
        let trace = trace::Draft::capture(
            &mut symbols,
            file,
            &helper,
            run,
            &layout,
            ty,
            &error,
            names,
            &locate,
        )
        .ok();
        let methods = [constructor, callback, shared, get, members];
        let mut edges = early::Edges::default();
        for (i, m) in methods.iter().enumerate() {
            edges.trace(i, &m.ops, (i == 3).then_some(handler))?;
        }
        Ok(Self {
            link: Discovery {
                index,
                slot: 0,
                file,
                ty,
                owner: owner.into(),
                init: init.id,
                create: create.id,
                context: sites.context,
                application: sites.application,
                target: sites.target,
                helper: helper_ty,
                factory: factory.id,
                start: run.id,
                name: run.name.clone(),
                clinit: clinit.id,
                constructor: ctor.id,
                section: layout.section,
                instance: layout.instance,
                lock: layout.lock,
                context_field: layout.context,
                collections,
                lock_ty,
                object_init,
                trace: None,
                edges,
                extensions: Vec::new(),
            },
            methods,
            trace,
        })
    }

    pub(crate) fn finish(
        mut self,
        start: &mut ProviderStart,
        primary: &DexIndex<'_>,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if start.discovery.is_some()
            || self.link.index != 2 + start.plain.len()
            || start.process_methods().len() != METHOD_SLOTS + 2 * start.plain.len()
            || start.methods.iter().any(Option::is_none)
            || [
                PROVIDER, CONTEXT, OBJECT, HASH_SET, MAP, SET, TABLE, RUNTIME, STRING,
            ]
            .iter()
            .any(|s| lookup(s).is_some())
        {
            return;
        }
        for (name, ty) in [
            (&self.link.owner, self.link.ty),
            (&self.link.target, usize::from(self.link.helper)),
        ] {
            if !lookup(name).is_some_and(|(file, id, flags)| {
                usize::from(file) == self.link.file
                    && usize::from(id) == ty
                    && matches!(flags, 1 | 0x11)
            }) {
                return;
            }
        }
        self.link.slot = start.methods.len();
        start.methods.extend(self.methods.map(Some));
        if let Some(draft) = self.trace {
            draft.finish(&mut self.link, start, &lookup);
        }
        self.link.finish_activation(start, primary, &lookup);
        start.discovery = Some(self.link);
    }
}
