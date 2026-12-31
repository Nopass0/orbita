//! Link an APK-local path parser and a concrete implementation of its
//! return interface. Resolve the second class from this verified member,
//! without opening another source or retaining the secondary DEX.
use super::*;
#[path = "parser_body.rs"]
mod body;
#[path = "builder.rs"]
mod builder;
#[path = "metadata.rs"]
mod metadata;
#[path = "root.rs"]
mod root;

const OBJECT_CLASS: &str = "Ljava/lang/Object;";
const PM: &str = "Landroid/content/pm/PackageManager;";
const XML_PARSER: &str = "Landroid/content/res/XmlResourceParser;";
const ENV: &str = "Landroid/os/Environment;";
const VERSION: &str = "Landroid/os/Build$VERSION;";
const META_PROTO: &str = "(Landroid/content/Context;Ljava/lang/String;Landroid/content/pm/ProviderInfo;I)Landroid/content/res/XmlResourceParser;";

// Resolved by method identity within this DEX only. An APK helper
// can be a suspension point, never an Android framework function.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum XmlApi {
    Next,
    Name,
    Attribute,
    Equals,
    ExternalStorage,
    BuildPath(String),
    AddRoot(String),
    Directory(bool),
}

pub(crate) struct Parser {
    edges: early::Edges,
    pub bindings: BTreeMap<usize, XmlApi>,
    pub ty: u16,
    owner: String,
    pub init: u16,
    pub root_field: u16,
    pub name_field: u16,
    pub super_init: u16,
    pub map_type: u16,
    pub map_init: u16,
    pub manager: u16,
    pub resolve: u16,
    pub metadata: u16,
    pub metadata_name: String,
    pub xml: Option<metadata::XmlCall>,
    pub builder: Option<builder::Builder>,
    pub root: Option<root::Root>,
}

impl Parser {
    pub(crate) fn allows(
        &self,
        method: u16,
        from: usize,
        trap: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        self.edges
            .allows(usize::from(method), from, trap, cost, changed)
    }

    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn admitted(
        &self,
        file: usize,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> bool {
        let Some((source, ty, flags)) = lookup(&self.owner) else {
            return false;
        };
        usize::from(source) == file
            && self.ty == ty
            && matches!(flags, 0 | 1 | 0x10 | 0x11)
            && [OBJECT_CLASS, PM, XML_PARSER, ENV, VERSION]
                .into_iter()
                .all(|s| lookup(s).is_none())
    }
}

impl<'a> Cursor<'a> {
    pub(super) fn straight(
        d: &File<'a>,
        class: &DexClass,
        method: &DexMethod,
        params: usize,
        outs: usize,
        max: usize,
    ) -> Result<Self> {
        let at = method.code_offset.ok_or(Bad)?;
        let n = method.code_units;
        let registers = d.u16(at)?;
        if !(1..=max).contains(&n)
            || !(params + 1..=16).contains(&registers)
            || d.u16(at + 2)? != params
            || d.u16(at + 4)? != outs
            || d.u16(at + 6)? != 0
            || d.word(at + 12)? != n
        {
            return Err(Bad);
        }
        isolated(class, method, at + 16 + n * 2)?;
        Ok(Self {
            words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
            pc: 0,
            ops: Vec::new(),
            registers,
            outs,
            this: (registers - params) as u8,
        })
    }

    pub(super) fn finish(self, params: u8) -> Result<Method> {
        if self.pc != self.words.len() {
            return Err(Bad);
        }
        Ok(Method {
            registers: self.registers as u8,
            params,
            pairs: 0,
            guard: None,
            ops: self.ops,
        })
    }

    pub(super) fn put(&mut self, scope: &Scope, src: u8, expected: &str) -> Result<u16> {
        if self.take(0x5b)? != src | (self.this << 4) {
            return Err(Bad);
        }
        let field = self.next()?;
        if !scope
            .fields
            .get(&field)
            .is_some_and(|f| !f.shared && f.kind == expected && f.value == Initial::Null)
        {
            return Err(Bad);
        }
        self.ops.push(Op::ProviderField {
            register: src,
            field,
            store: true,
        });
        Ok(field)
    }
}

// Require a concrete class in the same package, no superclass code or
// class initialization to skip, and one exact interface declaration.
fn implementation(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    cache: &Cache,
    ty: u16,
    ordinal: usize,
) -> Result<(DexClass, Scope)> {
    let d = symbols.d;
    if ordinal >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * ordinal;
    let owner = symbols.ty(ty as usize)?;
    let access = d.word(def + 4)?;
    if d.word(def)? != ty as usize
        || !matches!(access, 0 | 1 | 0x10 | 0x11)
        || owner == class.descriptor
        || owner.rsplit_once('/').map(|p| p.0) != class.descriptor.rsplit_once('/').map(|p| p.0)
        || symbols.parent(def, &owner)?.as_deref() != Some(OBJECT_CLASS)
        || d.word(def + 28)? != 0
    {
        return Err(Bad);
    }
    let mut concrete = DexClass {
        file: class.file,
        descriptor: owner,
        parent: Some(OBJECT_CLASS.into()),
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    symbols.members(def, &mut concrete)?;
    if concrete.interfaces.len() != 1
        || concrete.interfaces[0] != cache.interface
        || concrete.static_fields != 0
        || concrete.instance_fields != 2
        || concrete.methods.iter().any(|m| m.name == "<clinit>")
    {
        return Err(Bad);
    }
    let fields = Scope::fields(symbols, def, &concrete)?;
    Ok((concrete, fields))
}

pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn compile(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    class: &DexClass,
    cache: &Cache,
    ordinal: impl Fn(u16) -> Option<usize>,
) -> Result<(Method, Method, Parser, Option<(Method, root::Root)>)> {
    let method = class
        .methods
        .iter()
        .find(|m| m.id == cache.parse)
        .ok_or(Bad)?;
    let mut c = Cursor::straight(symbols.d, class, method, 3, 4, 256)?;
    let context = c.this;
    let name = context + 1;
    let instance = c.local(0x22)?;
    let ty = c.next()?;
    c.ops.push(Op::Startup(StartupOp::Allocate {
        dst: instance,
        kind: ty,
    }));
    let init = c.invoke(0x70, &[instance, name])?;
    let (concrete, fields) = implementation(symbols, class, cache, ty, ordinal(ty).ok_or(Bad)?)?;
    let ctor = concrete
        .method("<init>", "(Ljava/lang/String;)V")
        .ok_or(Bad)?;
    if ctor.id != init || !ctor.direct || !matches!(ctor.access, 0x10000 | 0x10001) {
        return Err(Bad);
    }
    let mut ic = Cursor::straight(symbols.d, &concrete, ctor, 2, 1, 32)?;
    let actor = ic.this;
    let super_init = ic.invoke(0x70, &[actor])?;
    import(symbols, super_init, OBJECT_CLASS, "<init>", "()V")?;
    let roots = ic.local(0x22)?;
    let map_type = ic.next()?;
    if scope.external_type(symbols, map_type)? != Service::Map {
        return Err(Bad);
    }
    ic.ops.push(Op::Startup(StartupOp::Allocate {
        dst: roots,
        kind: map_type,
    }));
    let map_init = ic.invoke(0x70, &[roots])?;
    if scope.constructor(symbols, map_init)? != Service::Map {
        return Err(Bad);
    }
    let root_field = ic.put(&fields, roots, MAP)?;
    let name_field = ic.put(&fields, actor + 1, STRING)?;
    if ic.next()? != 0x000e {
        return Err(Bad);
    }
    ic.ops.push(Op::Return(None));
    let init_body = ic.finish(2)?;

    let manager = c.invoke(0x6e, &[context])?;
    import(
        symbols,
        manager,
        CONTEXT,
        "getPackageManager",
        "()Landroid/content/pm/PackageManager;",
    )?;
    let pm = c.result()?;
    let flags = c.local(0x13)?;
    if pm == instance || [pm, instance].contains(&flags) || c.next()? != 0x80 {
        return Err(Bad);
    }
    c.ops.push(Op::Const(flags, 0x80));
    let resolve = c.invoke(0x6e, &[pm, name, flags])?;
    import(
        symbols,
        resolve,
        PM,
        "resolveContentProvider",
        "(Ljava/lang/String;I)Landroid/content/pm/ProviderInfo;",
    )?;
    let info = c.result()?;
    if info == instance {
        return Err(Bad);
    }
    let metadata = c.invoke(0x71, &[context, name, info, context + 2])?;
    let row = symbols.methods.at(metadata as usize)?;
    let (metadata_name, proto) = symbols.signature(row)?;
    let helper = class.method(&metadata_name, META_PROTO).ok_or(Bad)?;
    if metadata != helper.id
        || !helper.direct
        || !matches!(helper.access, 8 | 10)
        || helper.code_units == 0
        || helper.code_offset.is_none()
        || proto.descriptor != META_PROTO
        || symbols.ty(symbols.d.u16(row)?)? != class.descriptor
    {
        return Err(Bad);
    }
    let xml = c.result()?;
    if xml == instance {
        return Err(Bad);
    }
    let bindings = body::lower(symbols, scope, class, &concrete, &mut c, instance, xml)?;
    let parser = c.finish(3)?;
    let mut edges = early::Edges::default();
    edges.trace(usize::from(cache.parse), &parser.ops, None)?;
    let available = scope.strings.len();
    let root = root::compile(symbols, scope, &concrete, root_field, &bindings).ok();
    if root.is_none() {
        scope.strings.truncate(available);
    }
    let link = Parser {
        edges,
        bindings,
        ty,
        owner: concrete.descriptor,
        init,
        root_field,
        name_field,
        super_init,
        map_type,
        map_init,
        manager,
        resolve,
        metadata,
        metadata_name,
        xml: None,
        builder: None,
        root: None,
    };
    Ok((init_body, parser, link, root))
}

#[cfg(test)]
impl Parser {
    pub(crate) fn fixture() -> Self {
        Self {
            bindings: BTreeMap::new(),
            edges: early::Edges::default(),
            ty: 25,
            owner: "Lapp/Concrete;".into(),
            init: 26,
            root_field: 27,
            name_field: 28,
            super_init: 29,
            map_type: 30,
            map_init: 11,
            manager: 31,
            resolve: 32,
            metadata: 33,
            metadata_name: "metadata".into(),
            xml: None,
            builder: None,
            root: None,
        }
    }
}
