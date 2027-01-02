//! Resolve a static formatter's active-use chain. A secondary definition
//! can be observed before its caller. Keep only checked declarations and
//! decoded, non-executable instructions until the signed catalog is sealed.
use super::*;
use crate::dex::StartupOp;

#[path = "create_cache_ctor.rs"]
mod cache;
#[path = "create_control.rs"]
mod control;
#[path = "create_formatter.rs"]
mod formatter;
#[path = "create_map_init.rs"]
mod map_init;
const FORMAT: &str = "Ljava/text/Format;";
const MAP: &str = "Ljava/util/concurrent/ConcurrentMap;";
const ABSTRACT_MAP: &str = "Ljava/util/AbstractMap;";
const OBJECT: &str = "Ljava/lang/Object;";
const LIMIT: usize = 8;
type Definition = (u16, u16, u16);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub definition: Definition,
    pub allocation: u16,
    pub constructor: u16,
    pub field: u16,
    pub defaults: BTreeMap<u16, StaticValue>,
    owner: String,
    allocated: String,
    field_type: String,
    code: Shape,
}
#[derive(Clone, PartialEq, Eq)]
struct Shape {
    registers: u8,
    object: u8,
    capacity: Option<(u8, i32)>,
}

impl Entry {
    pub(crate) fn capacity(&self) -> Option<i32> {
        self.code.capacity.map(|(_, n)| n)
    }
    pub(crate) fn key(&self) -> usize {
        (usize::from(self.definition.0) << 16) | usize::from(self.definition.2)
    }
    fn method(&self) -> Method {
        let dst = self.code.object;
        let mut ops = vec![Op::Startup(StartupOp::Allocate {
            dst,
            kind: self.allocation,
        })];
        let mut args = [dst, 0, 0, 0, 0];
        if let Some((register, value)) = self.code.capacity {
            args[1] = register;
            ops.push(Op::Const(register, value));
        }
        ops.push(Op::Invoke {
            target: Call::Local(usize::from(self.constructor)),
            argc: 1 + u8::from(self.code.capacity.is_some()),
            args,
        });
        ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field: self.field,
            opcode: 0x69,
        }));
        ops.push(Op::Return(None));
        Method {
            registers: self.code.registers,
            params: 0,
            pairs: 0,
            ops,
            guard: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Body {
    pub id: u16,
    handler: Option<usize>,
    registers: u8,
    params: u8,
    ops: Vec<Op>,
}
impl Body {
    fn key(&self, file: u16) -> usize {
        (usize::from(file) << 16) | usize::from(self.id)
    }
    fn append(
        &self,
        file: u16,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        edges.trace(self.key(file), &self.ops, self.handler)?;
        methods.push(Some(Method {
            registers: self.registers,
            params: self.params,
            pairs: 0,
            ops: self.ops.clone(),
            guard: None,
        }));
        Ok(())
    }
}

#[derive(Clone)]
struct Factory {
    cache: Option<cache::Constructors>,
    dispatch: Option<formatter::Dispatch>,
    methods: Vec<u16>,
    entries: [Entry; 2],
}
#[derive(Clone)]
pub(crate) struct Map {
    pub init: Option<map_init::Link>,
    pub definition: Definition,
    pub constructor: u16,
    owner: String,
}
impl Map {
    pub(crate) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.init
            .iter()
            .map(|_| self.key())
            .chain(
                self.init
                    .iter()
                    .filter_map(|m| m.accessor.as_ref())
                    .flat_map(|a| a.keys()),
            )
            .chain(
                self.init
                    .iter()
                    .filter_map(|m| m.build.as_ref())
                    .flat_map(|b| b.keys()),
            )
    }
    pub(crate) fn key(&self) -> usize {
        (usize::from(self.definition.0) << 16) | usize::from(self.definition.2)
    }
}
pub(crate) struct Plan {
    pub entries: [Entry; 2],
    pub map: Map,
    pub cache: Option<cache::Constructors>,
    pub dispatch: Option<formatter::Dispatch>,
    pub source: Definition,
}
impl Plan {
    pub(crate) fn parsing(&self) -> Option<&formatter::Parsing> {
        self.creation()?.parsing.as_deref()
    }
    pub(crate) fn pattern(&self) -> Option<&formatter::Pattern> {
        self.printing()?.pattern.as_deref()
    }
    pub(super) fn append_pattern(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
        parser_edges: &mut early::Edges,
    ) -> Result<()> {
        if let Some(p) = self.pattern() {
            p.method.append(p.file, methods, edges)?;
            if let Some(scan) = &p.scanner {
                scan.method.append(p.file, methods, edges)?;
            }
            if let Some(numbers) = &p.numbers {
                for body in numbers.bodies() {
                    body.append(p.file, methods, edges)?;
                }
            }
            if let Some(rules) = &p.text_rules {
                for rule in rules.iter() {
                    rule.constructor.append(p.file, methods, edges)?;
                }
            }
            if let Some(months) = &p.month_rules {
                for rule in months.iter() {
                    rule.initializer.append(p.file, methods, edges)?;
                    rule.constructor.append(p.file, methods, edges)?;
                }
            }
            if let Some(estimates) = &p.estimates {
                for rule in estimates.iter() {
                    rule.method.append(p.file, methods, edges)?;
                }
            }
        }
        if let Some(parser) = self.parsing() {
            for body in parser.bodies() {
                body.append(parser.file, methods, parser_edges)?;
            }
        }
        Ok(())
    }
    pub(crate) fn printing(&self) -> Option<&formatter::Printing> {
        self.creation()?.printing.as_deref()
    }
    pub(crate) fn insertion(&self) -> Option<(usize, usize)> {
        self.parsing()?.emit.as_ref()?;
        let search = self.search()?;
        let delegate = search.insertion.as_ref()?;
        Some((delegate.method.key(search.file), delegate.target))
    }
    pub(crate) fn write(&self) -> Option<&map_init::Write> {
        self.insertion()?;
        self.map.init.as_ref()?.write.as_deref()
    }
    pub(crate) fn equality(&self) -> Option<usize> {
        self.write()?;
        self.key_hash()?.equality_key()
    }
    pub(super) fn append_write(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        if let Some(plan) = self.write() {
            for body in plan.bodies() {
                edges.trace_map(body.key(plan.file), &body.ops, body.handler)?;
                methods.push(Some(Method {
                    registers: body.registers,
                    params: body.params,
                    pairs: if body.id == plan.count.id { 2 } else { 0 },
                    ops: body.ops.clone(),
                    guard: None,
                }));
            }
            if let Some(hash) = self.key_hash()
                && let Some(equal) = &hash.equal
            {
                equal.method.append(hash.file, methods, edges)?;
            }
        }
        Ok(())
    }
    pub(super) fn append_insert(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        if self.insertion().is_some() {
            let search = self.search().ok_or(Bad)?;
            let delegate = search.insertion.as_ref().ok_or(Bad)?;
            delegate.method.append(search.file, methods, edges)?;
        }
        Ok(())
    }
    pub(crate) fn creation(&self) -> Option<&formatter::Creation> {
        self.spread_key()?;
        self.dispatch.as_ref()?.creation.as_deref()
    }
    pub(crate) fn spread_key(&self) -> Option<usize> {
        self.key_hash()?;
        let search = self.search()?;
        Some(search.helper.as_ref()?.key(search.file))
    }
    pub(crate) fn key_hash(&self) -> Option<&formatter::HashMethod> {
        self.search()?;
        self.dispatch.as_ref()?.hash.as_ref()
    }
    pub(crate) fn search(&self) -> Option<&map_init::Lookup> {
        self.dispatch.as_ref()?;
        self.map.init.as_ref()?.search.as_ref()
    }
    pub(crate) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries
            .iter()
            .map(|e| e.key())
            .chain(self.map.keys())
            .chain(self.cache.iter().flat_map(|c| c.keys()))
            .chain(self.dispatch.iter().flat_map(|m| m.keys()))
            .chain(self.search().map(|m| m.key()))
            .chain(self.key_hash().map(|m| m.key()))
            .chain(self.spread_key())
            .chain(self.creation().into_iter().flat_map(|c| c.keys()))
            .chain(self.printing().into_iter().flat_map(|p| p.keys()))
            .chain(self.pattern().into_iter().flat_map(|p| p.keys()))
            .chain(self.parsing().into_iter().flat_map(|p| p.keys()))
            .chain(self.insertion().map(|(key, _)| key))
            .chain(self.write().into_iter().flat_map(|w| w.keys()))
            .chain(self.equality())
    }
    pub(super) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        for init in &self.entries {
            let method = init.method();
            edges.trace(init.key(), &method.ops, None)?;
            methods.push(Some(method));
        }
        if let Some(init) = &self.map.init {
            let method = init.method();
            edges.trace(self.map.key(), &method.ops, Some(init.handler))?;
            methods.push(Some(method));
            if let Some(access) = &init.accessor {
                access.append(methods, edges)?
            }
            if let Some(build) = &init.build {
                build.append(methods, edges)?
            }
        }
        if let Some(cache) = &self.cache {
            cache.append(methods, edges)?
        }
        if let Some(dispatch) = &self.dispatch {
            dispatch.append(methods, edges)?
        }
        if let Some(search) = self.search() {
            search.method.append(search.file, methods, edges)?
        }
        if let Some(hash) = self.key_hash() {
            hash.method.append(hash.file, methods, edges)?;
            let search = self.search().ok_or(Bad)?;
            if let Some(helper) = &search.helper {
                helper.append(search.file, methods, edges)?;
            }
        }
        if let Some(creation) = self.creation() {
            creation.append(methods, edges)?
        }
        Ok(())
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, source: Definition) -> Result<()> {
        if let Some(cache) = &self.cache {
            cache.validate(&self.entries[0], &self.entries[1])?;
            if self.map.init.as_ref().is_none_or(|i| i.build.is_none()) {
                return Err(Bad);
            }
        }
        if let Some(init) = &self.map.init {
            init.validate(loader, self.map.definition, &self.map.owner)?;
            if init
                .build
                .as_ref()
                .is_some_and(|b| b.constructor.id != self.map.constructor)
            {
                return Err(Bad);
            }
        }
        if let Some(dispatch) = &self.dispatch {
            dispatch.validate(self, loader)?;
            if self.equality().is_some()
                && (!loader.external_definition("Ljava/util/Arrays;")
                    || dispatch
                        .hash
                        .as_ref()
                        .and_then(|h| h.equal.as_ref())
                        .is_none_or(|e| e.owner != dispatch.key))
            {
                return Err(Bad);
            }
        }
        let mut distinct = BTreeSet::new();
        if self.keys().any(|key| !distinct.insert(key)) {
            return Err(Bad);
        }
        if self.map.constructor == self.map.definition.2
            || (self.entries[1].definition.0 == self.map.definition.0
                && self.entries[1].constructor != self.map.constructor)
            || self.source != source
            || self.entries[0].definition.0 != source.0
            || self.entries[0].definition.1 != source.1
            || [FORMAT, MAP, ABSTRACT_MAP, OBJECT]
                .iter()
                .any(|name| !loader.external_definition(name))
        {
            return Err(Bad);
        }
        for (name, (file, ty, _)) in [
            (&self.entries[0].owner, self.entries[0].definition),
            (
                &self.entries[0].allocated,
                (source.0, self.entries[0].allocation, 0),
            ),
            (&self.entries[1].owner, self.entries[1].definition),
            (&self.map.owner, self.map.definition),
        ] {
            let path = name
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or(Bad)?;
            let entry = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
            if entry.descriptor != name
                || entry.file != usize::from(file)
                || entry.type_id != usize::from(ty)
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::dex::read::api::directory) struct Catalog {
    work: usize,
    attempts: usize,
    factories: Vec<Factory>,
    maps: Vec<Map>,
}
impl Catalog {
    pub(in crate::dex::read::api::directory) fn new() -> Self {
        Self {
            work: 512 * 1024,
            ..Self::default()
        }
    }
    pub(in crate::dex::read::api::directory) fn observe_map(
        &mut self,
        d: &File<'_>,
        def: usize,
        owner: &str,
        parent: &str,
        file: usize,
    ) {
        if parent != ABSTRACT_MAP
            || self.work == 0
            || self.maps.len() >= LIMIT
            || self.attempts >= LIMIT * 4
        {
            return;
        }
        self.attempts += 1;
        if let Ok(map) = map(d, def, owner, file, &mut self.work) {
            self.maps.push(map)
        }
    }
    pub(in crate::dex::read::api::directory) fn observe_factory(
        &mut self,
        d: &File<'_>,
        def: usize,
        class: &DexClass,
    ) {
        if class.parent.as_deref() != Some(FORMAT)
            || self.work == 0
            || self.factories.len() >= LIMIT
            || self.attempts >= LIMIT * 4
        {
            return;
        }
        self.attempts += 1;
        if let Ok(f) = factory(d, def, class, &mut self.work) {
            self.factories.push(f)
        }
    }
    pub(in crate::dex::read::api::directory) fn bind(
        &self,
        loader: &SignedClassPath,
        source: Definition,
    ) -> Result<Plan> {
        let factory = self
            .factories
            .iter()
            .find(|f| {
                let (file, ty, _) = f.entries[0].definition;
                (file, ty) == (source.0, source.1) && f.methods.contains(&source.2)
            })
            .ok_or(Bad)?;
        let map = self
            .maps
            .iter()
            .find(|m| m.owner == factory.entries[1].allocated)
            .ok_or(Bad)?;
        let plan = Plan {
            entries: factory.entries.clone(),
            cache: factory
                .cache
                .clone()
                .filter(|_| map.init.as_ref().is_some_and(|i| i.build.is_some())),
            dispatch: factory.dispatch.clone().filter(|d| {
                d.factory.id == source.2 && map.init.as_ref().is_some_and(|i| i.build.is_some())
            }),
            map: map.clone(),
            source,
        };
        plan.validate(loader, source)?;
        Ok(plan)
    }
}

fn declared(s: &mut Symbols<'_, '_>, def: usize, file: usize) -> Result<DexClass> {
    let d = s.d;
    let mut class = DexClass {
        file,
        descriptor: s.ty(d.word(def)?)?,
        parent: Some(s.ty(d.word(def + 8)?)?),
        access: d.word(def + 4)?,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    s.members(def, &mut class)?;
    Ok(class)
}
fn lookup(s: &mut Symbols<'_, '_>, file: usize, ty: u16) -> Result<(usize, DexClass)> {
    let d = s.d;
    for row in d.section(96, 32, CLASSES)? {
        if d.word(row)? == usize::from(ty) {
            return Ok((row, declared(s, row, file)?));
        }
    }
    Err(Bad)
}
fn clinit(class: &DexClass) -> Result<&DexMethod> {
    let init = class.method("<clinit>", "()V").ok_or(Bad)?;
    if !init.direct || init.access != 0x10008 || init.code_offset.is_none() || init.code_units == 0
    {
        return Err(Bad);
    }
    Ok(init)
}
fn map(d: &File<'_>, def: usize, owner: &str, file: usize, work: &mut usize) -> Result<Map> {
    let mut symbols = Symbols::checked(d, work)?;
    let class = declared(&mut symbols, def, file)?;
    let init = clinit(&class)?;
    let ctor = class.method("<init>", "(I)V").ok_or(Bad)?;
    if !matches!(class.access, 1 | 0x11)
        || class.descriptor != owner
        || class.parent.as_deref() != Some(ABSTRACT_MAP)
        || !class.interfaces.iter().any(|i| i == MAP)
        || !ctor.direct
        || ctor.access != 0x10001
        || ctor.code_offset.is_none()
        || ctor.code_units == 0
    {
        return Err(Bad);
    }
    let init_body = map_init::link(d, def, &class, &mut symbols).ok();
    Ok(Map {
        init: init_body,
        definition: (
            u16::try_from(file).map_err(|_| Bad)?,
            u16::try_from(d.word(def)?).map_err(|_| Bad)?,
            init.id,
        ),
        constructor: ctor.id,
        owner: owner.into(),
    })
}

fn factory(d: &File<'_>, def: usize, class: &DexClass, work: &mut usize) -> Result<Factory> {
    let mut s = Symbols::checked(d, work)?;
    let signature = alloc::format!("(Ljava/lang/String;Ljava/util/Locale;){}", class.descriptor);
    let methods = class
        .methods
        .iter()
        .filter(|m| {
            m.signature == signature
                && m.direct
                && matches!(m.access, 9 | 0x19)
                && m.code_offset.is_some()
                && m.code_units != 0
        })
        .map(|m| m.id)
        .collect::<Vec<_>>();
    if methods.is_empty() {
        return Err(Bad);
    }
    let (outer, super_ty) = decode(&mut s, def, class, false)?;
    let (_, child) = lookup(&mut s, class.file, outer.allocation)?;
    let (base_at, base) = lookup(&mut s, class.file, super_ty)?;
    let constructor = child.method("<init>", "()V").ok_or(Bad)?;
    fn package(name: &str) -> Option<&str> {
        name.rsplit_once('/').map(|v| v.0)
    }
    if child.descriptor != outer.allocated
        || child.parent.as_ref() != Some(&base.descriptor)
        || base.descriptor != outer.field_type
        || base.parent.as_deref() != Some(OBJECT)
        || !matches!(child.access, 0 | 1 | 0x10 | 0x11)
        || !matches!(base.access, 0x400 | 0x401)
        || !child.interfaces.is_empty()
        || !base.interfaces.is_empty()
        || child.method("<clinit>", "()V").is_some()
        || constructor.id != outer.constructor
        || !constructor.direct
        || !matches!(constructor.access, 0x10000 | 0x10001)
        || constructor.code_offset.is_none()
        || constructor.code_units == 0
        || package(&child.descriptor) != package(&class.descriptor)
        || package(&base.descriptor) != package(&class.descriptor)
    {
        return Err(Bad);
    }
    let (inner, _) = decode(&mut s, base_at, &base, true)?;
    if inner.field_type != MAP
        || outer.definition == inner.definition
        || outer.definition.2 == inner.definition.2
    {
        return Err(Bad);
    }
    let cache = cache::link(&mut s, &child, &base, base_at, &outer, &inner).ok();
    let dispatch = match (&cache, methods.as_slice()) {
        (Some(cache), [id]) => {
            formatter::link(&mut s, def, class, &child, &base, &outer, cache, *id).ok()
        }
        _ => None,
    };
    Ok(Factory {
        dispatch,
        cache,
        methods,
        entries: [outer, inner],
    })
}

fn decode(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    with_size: bool,
) -> Result<(Entry, u16)> {
    let d = s.d;
    let init = clinit(class)?;
    let start = init.code_offset.ok_or(Bad)?;
    let registers = d.u16(start)?;
    let units = 8 + usize::from(with_size);
    let end = start + 16 + units * 2;
    if !(1..=16).contains(&registers)
        || d.u16(start + 2)? != 0
        || d.u16(start + 4)? != 1 + usize::from(with_size)
        || d.u16(start + 6)? != 0
        || init.code_units != units
        || d.word(start + 12)? != units
        || class.methods.iter().any(|m| {
            m.id != init.id
                && m.code_offset
                    .is_some_and(|p| p < end && start < p + 16 + 2 * m.code_units)
        })
    {
        return Err(Bad);
    }
    let at = start + 16;
    let dst = d.u16(at)?;
    let object = dst >> 8;
    let allocation = d.u16(at + 2)?;
    let allocated = s.ty(allocation)?;
    if dst & 255 != 0x22 || object >= registers || !valid_class(&allocated) {
        return Err(Bad);
    }
    let mut p = at + 4;
    let capacity = if with_size {
        let value = d.u16(p)?;
        let reg = (value >> 8) & 15;
        if value & 255 != 0x12
            || reg == object
            || reg >= registers
            || !(1..=7).contains(&(value >> 12))
        {
            return Err(Bad);
        }
        p += 2;
        Some((reg as u8, (value >> 12) as i32))
    } else {
        None
    };
    let constructor = d.u16(p + 2)?;
    let method = s.methods.at(constructor)?;
    let (name, proto) = s.signature(method)?;
    let packed = object | (capacity.map_or(0, |v| usize::from(v.0)) << 4);
    if d.u16(p)? != if with_size { 0x2070 } else { 0x1070 }
        || d.u16(p + 4)? != packed
        || d.u16(method)? != allocation
        || name != "<init>"
        || proto.descriptor != if with_size { "(I)V" } else { "()V" }
        || d.u16(p + 6)? != 0x69 | (object << 8)
        || d.u16(p + 10)? != 0x000e
    {
        return Err(Bad);
    }
    let field = d.u16(p + 8)? as u16;
    let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
    let mut fields = static_values(s, def, class, ty, (start, end), false)?;
    let kind = fields.remove(&field).ok_or(Bad)?;
    if kind.1 != 0x1a || kind.2 != StaticValue::Null {
        return Err(Bad);
    }
    let mut defaults = fields
        .into_iter()
        .map(|(id, (_, _, value))| (id, value))
        .collect::<BTreeMap<_, _>>();
    defaults.insert(field, kind.2);
    let field_type = s.ty(usize::from(kind.0))?;
    Ok((
        Entry {
            definition: (class.file as u16, ty, init.id),
            allocation: allocation as u16,
            constructor: constructor as u16,
            field,
            defaults,
            owner: class.descriptor.clone(),
            allocated,
            field_type,
            code: Shape {
                registers: registers as u8,
                object: object as u8,
                capacity,
            },
        },
        kind.0,
    ))
}

fn static_values(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    owner: u16,
    code: (usize, usize),
    arithmetic: bool,
) -> Result<BTreeMap<u16, (u16, usize, StaticValue)>> {
    let d = s.d;
    let table = Table::read(d, 80, 8)?;
    let mut pos = d.data(d.word(def + 24)?, 1)?;
    let count = d.leb(&mut pos)?;
    if count != class.static_fields
        || !(1..=32).contains(&count)
        || d.leb(&mut pos)? != class.instance_fields
    {
        return Err(Bad);
    }
    d.leb(&mut pos)?;
    d.leb(&mut pos)?;
    let encoded = d.word(def + 28)?;
    let mut p = encoded;
    let left = if encoded == 0 {
        0
    } else {
        d.data(encoded, 1)?;
        d.leb(&mut p)?
    };
    if left > count {
        return Err(Bad);
    }
    let mut value_id = 0;
    let mut fields = BTreeMap::new();
    for i in 0..count {
        value_id = next_id(d, &mut pos, value_id, i)?;
        let access = d.leb(&mut pos)?;
        let row = table.at(value_id)?;
        if d.u16(row)? != usize::from(owner)
            || !(matches!(access, 0x18 | 0x19 | 0x1a) || (arithmetic && access == 0x0a))
            || !valid_identifier(&s.symbol(d.word(row + 4)?)?)
        {
            return Err(Bad);
        }
        let kind = d.u16(row + 2)?;
        let desc = s.ty(kind)?;
        let explicit = i < left;
        let tag = if explicit {
            let t = d.at(p, 1)?[0];
            p += 1;
            Some(t)
        } else {
            None
        };
        let value = match desc.as_str() {
            "I" => StaticValue::Int(signed(d, &mut p, tag, 4, 4)? as i32),
            "J" => StaticValue::Long(signed(d, &mut p, tag, 6, 8)?),
            // Float constants retain their exact high-order IEEE bits. The
            // declared type ID remains attached to the slot during linking.
            "F" if arithmetic => {
                let mut bits = [0u8; 4];
                if let Some(t) = tag {
                    let n = usize::from(t >> 5) + 1;
                    if t & 31 != 0x10 || n > 4 {
                        return Err(Bad);
                    }
                    bits[4 - n..].copy_from_slice(d.at(p, n)?);
                    p += n;
                }
                StaticValue::Int(i32::from_le_bytes(bits))
            }
            name if (valid_class(name)
                || (arithmetic && name.strip_prefix('[').is_some_and(valid_class)))
                && matches!(tag, None | Some(0x1e)) =>
            {
                StaticValue::Null
            }
            _ => return Err(Bad),
        };
        fields.insert(
            u16::try_from(value_id).map_err(|_| Bad)?,
            (kind as u16, access, value),
        );
    }
    if encoded < code.1 && code.0 < p {
        return Err(Bad);
    }
    Ok(fields)
}

fn signed(d: &File<'_>, pos: &mut usize, tag: Option<u8>, kind: u8, max: usize) -> Result<i64> {
    let Some(tag) = tag else { return Ok(0) };
    let n = usize::from(tag >> 5) + 1;
    if tag & 31 != kind || n > max {
        return Err(Bad);
    }
    let mut bytes = [0; 8];
    bytes[8 - n..].copy_from_slice(d.at(*pos, n)?);
    *pos += n;
    Ok(i64::from_le_bytes(bytes) >> (8 * (8 - n)))
}

#[cfg(all(test, any(unix, windows)))]
#[path = "create_activation_tests.rs"]
mod originals;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn static_numbers_keep_sign_and_width_before_cross_file_initialization() {
        let data = File(&[0xff, 0x80, 0x01, 0x80, 0x00]);
        let mut p = 0;
        assert_eq!(signed(&data, &mut p, Some(4), 4, 4), Ok(-1));
        assert_eq!(signed(&data, &mut p, Some(0x26), 6, 8), Ok(384));
        assert_eq!(signed(&data, &mut p, Some(0x24), 4, 4), Ok(128));
        assert_eq!(signed(&data, &mut p, None, 4, 4), Ok(0));
        assert!(signed(&data, &mut p, Some(4), 4, 4).is_err());
        assert!(signed(&data, &mut 0, Some(0x84), 4, 4).is_err());
        assert!(signed(&data, &mut 0, Some(6), 4, 4).is_err());
    }
}
