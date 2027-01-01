//! Link the next declared, private provider with inherited attachInfo.
//! Method numbers in this member and the primary DEX must never alias.
//! A verified declaration alone is a suspension point, not a callable.
use super::*;

use alloc::boxed::Box;
#[path = "next_body.rs"]
mod body;
#[path = "counter.rs"]
mod counter;

const SET: &str = "Ljava/util/HashSet;";
const OBJECT: &str = "Ljava/lang/Object;";

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum FollowKind {
    Object,
    Set,
    Map,
}

pub(crate) struct Member {
    pub ty: u16,
    pub constructor: u16,
    pub field: u16,
    pub kind: FollowKind,
}

pub(crate) struct Following {
    pub file: usize,
    pub ty: usize,
    owner: String,
    pub init: u16,
    pub create: u16,
    pub members: Vec<Member>,
    pub reference: u16,
    pub target: u16,
    pub class: String,
    pub name: String,
    pub counter: Option<Box<counter::Counter>>,
    edges: early::Edges,
}

impl Following {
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
        constructor: bool,
        from: usize,
        trap: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        let id = if constructor { self.init } else { self.create };
        self.edges
            .allows(usize::from(id), from, trap, cost, changed)
    }
}

// No secondary bytes, class tables or pointers survive this projection.
pub(crate) struct FollowDraft {
    link: Following,
    methods: [Method; 2],
    counter: Option<Box<counter::Draft>>,
    interface: String,
    implementations: Vec<(String, String)>,
}

impl FollowDraft {
    pub(crate) fn capture(
        bytes: &[u8],
        file: usize,
        ordinal: usize,
        owner: &str,
        locate: impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = File(bytes);
        if !(1..=32).contains(&file) || ordinal >= d.word(96)? {
            return Err(Bad);
        }
        let mut work = 128 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let def = d.word(100)? + 32 * ordinal;
        let ty = d.word(def)?;
        let class = local_class(&mut symbols, file, def, owner, PROVIDER)?;
        if d.word(def + 28)? != 0
            || class.interfaces.len() != 1
            || !(1..=8).contains(&class.instance_fields)
            || class.methods.iter().any(|m| m.name == "<clinit>")
            || class.method("attachInfo", ATTACH).is_some()
        {
            return Err(Error::Framework);
        }
        let scope = Scope::fields(&mut symbols, def, &class)?;
        if scope.fields.values().any(|f| f.value != Initial::Null) {
            return Err(Error::Framework);
        }
        let init = class.method("<init>", "()V").ok_or(Bad)?;
        let create = class.method("onCreate", "()Z").ok_or(Bad)?;
        if init.access != 0x10001
            || !init.direct
            || !matches!(create.access, 1 | 0x11)
            || create.direct
        {
            return Err(Bad);
        }
        let mut c = Cursor::straight(&d, &class, init, 1, 1, 64)?;
        let members = c.field_constructors(&mut symbols, &scope, class.instance_fields)?;
        let ctor = c.finish(1)?;
        let mut c = Cursor::straight(&d, &class, create, 1, 3, 32)?;
        let sites = c.observer_loop()?;
        let callback = c.finish(1)?;
        sites.check_observer(&mut symbols, &class, locate)?;
        let row = symbols.methods.at(usize::from(sites.count))?;
        let target = symbols.ty(d.u16(row)?)?;
        let (name, proto) = symbols.signature(row)?;
        if !valid_class(&target) || !valid_identifier(&name) || proto.descriptor != "()I" {
            return Err(Bad);
        }
        let mut edges = early::Edges::default();
        edges.trace(usize::from(init.id), &ctor.ops, None)?;
        edges.trace(usize::from(create.id), &callback.ops, None)?;
        let implementations = class
            .methods
            .iter()
            .filter(|m| !m.direct && matches!(m.access, 1 | 0x11 | 0x81 | 0x91) && m.code_units > 0)
            .map(|m| (m.name.clone(), m.signature.clone()))
            .collect();
        Ok(Self {
            link: Following {
                file,
                ty,
                owner: owner.into(),
                init: init.id,
                create: create.id,
                members,
                reference: sites.count,
                target: 0,
                class: target,
                name,
                counter: None,
                edges,
            },
            methods: [ctor, callback],
            counter: None,
            interface: class.interfaces[0].clone(),
            implementations,
        })
    }

    fn resolve(
        &self,
        primary: &DexIndex<'_>,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Result<u16> {
        let link = &self.link;
        let (file, ty, flags) = lookup(&link.owner).ok_or(Bad)?;
        if usize::from(file) != link.file
            || usize::from(ty) != link.ty
            || !matches!(flags, 1 | 0x11)
            || [SET, OBJECT, MAP, PROVIDER]
                .iter()
                .any(|s| lookup(s).is_some())
            || !matches!(lookup(&self.interface), Some((1, _, 0x601)))
            || !matches!(lookup(&link.class), Some((1, _, 1 | 0x11)))
        {
            return Err(Error::Framework);
        }
        // An interface with default methods, constants or its own parent
        // chain requires separate initialization before the provider.
        let interface = primary.class(&self.interface)?.ok_or(Bad)?;
        if interface.file != 1
            || interface.parent.as_deref() != Some(OBJECT)
            || !interface.interfaces.is_empty()
            || interface.static_fields != 0
            || interface.instance_fields != 0
            || interface.methods.is_empty()
            || interface.methods.iter().any(|m| {
                m.direct
                    || !matches!(m.access, 0x401 | 0x481)
                    || m.code_offset.is_some()
                    || !self
                        .implementations
                        .iter()
                        .any(|(name, sig)| name == &m.name && sig == &m.signature)
            })
        {
            return Err(Error::Framework);
        }
        let class = primary.class(&link.class)?.ok_or(Bad)?;
        let getter = class.method(&link.name, "()I").ok_or(Bad)?;
        if class.file != 1
            || !getter.direct
            || !matches!(getter.access, 9 | 0x19)
            || getter.code_offset.is_none()
            || getter.code_units == 0
        {
            return Err(Error::Framework);
        }
        Ok(getter.id)
    }

    pub(crate) fn finish(
        mut self,
        start: &mut ProviderStart,
        primary: &DexIndex<'_>,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if start.process_methods().len() != 10 {
            return;
        }
        let Ok(id) = self.resolve(primary, &lookup) else {
            return;
        };
        self.link.target = id;
        let [ctor, callback] = self.methods;
        start.methods[10] = Some(ctor);
        start.methods[11] = Some(callback);
        if let Some(draft) = self.counter {
            draft.finish(start, &mut self.link, lookup);
        }
        start.following = Some(self.link);
    }
}

pub(super) fn local_class(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    def: usize,
    owner: &str,
    parent: &str,
) -> Result<DexClass> {
    let d = symbols.d;
    let access = d.word(def + 4)?;
    if !matches!(access, 1 | 0x11)
        || symbols.ty(d.word(def)?)? != owner
        || symbols.parent(def, owner)?.as_deref() != Some(parent)
    {
        return Err(Error::Framework);
    }
    let mut class = DexClass {
        file,
        descriptor: owner.into(),
        parent: Some(parent.into()),
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    symbols.members(def, &mut class)?;
    Ok(class)
}

#[cfg(test)]
impl Following {
    pub(crate) fn fixture() -> Self {
        Self {
            file: 2,
            ty: 15,
            owner: "Lapp/Other;".into(),
            init: 20,
            create: 22,
            members: vec![
                Member {
                    ty: 1,
                    constructor: 2,
                    field: 3,
                    kind: FollowKind::Map,
                },
                Member {
                    ty: 4,
                    constructor: 5,
                    field: 6,
                    kind: FollowKind::Object,
                },
                Member {
                    ty: 7,
                    constructor: 8,
                    field: 9,
                    kind: FollowKind::Set,
                },
            ],
            reference: 41,
            target: 12,
            class: "Lapp/Count;".into(),
            name: "length".into(),
            counter: None,
            edges: early::Edges::default(),
        }
    }
}
