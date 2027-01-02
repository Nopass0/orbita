//! Verify the complete static initializer of a desugared concurrent map.
//! Resolve the declared Java fields and the protected reflection path before
//! allocating the first record. No native address enters the decoded image.
use super::*;
use crate::dex::{ClassId, Long};

#[path = "create_map_access.rs"]
mod accessor;
#[path = "create_map_ctor.rs"]
mod ctor;
#[path = "create_map_layout.rs"]
mod layout;
#[path = "create_map_lookup.rs"]
mod search;
pub(crate) use search::Lookup;
#[path = "create_map_write.rs"]
mod write;
pub(crate) use write::Write;
const RUNTIME: &str = "Ljava/lang/Runtime;";
const STREAM: &str = "Ljava/io/ObjectStreamField;";
const SERIES: &str = "[Ljava/io/ObjectStreamField;";
const INTEGER: &str = "Ljava/lang/Integer;";
const CLASS: &str = "Ljava/lang/Class;";
const REFLECT: &str = "Ljava/lang/reflect/Field;";
const ACCESS: &str = "Lsun/misc/Unsafe;";
const ERROR: &str = "Ljava/lang/Error;";
const EXCEPTION: &str = "Ljava/lang/Exception;";
const THROWABLE: &str = "Ljava/lang/Throwable;";
const SEGMENTS: ClassId = ClassId::Defined(24);
const PRIMITIVE: ClassId = ClassId::Defined(25);
const SELF: ClassId = ClassId::Defined(26);
const CELL: ClassId = ClassId::Defined(27);
const NODES: ClassId = ClassId::Defined(28);

#[derive(Clone)]
pub(crate) struct Link {
    pub handler: usize,
    pub runtime: usize,
    pub processors: usize,
    pub cpu_field: u16,
    pub array_field: u16,
    pub constructor: usize,
    pub primitive: u16,
    pub stream: u16,
    pub pending: usize,
    pub accessor: Option<accessor::Plan>,
    pub local_access: u16,
    pub layout: layout::Layout,
    pub build: Option<ctor::Plan>,
    pub search: Option<Lookup>,
    pub write: Option<alloc::boxed::Box<Write>>,
    pub labels: BTreeMap<u16, String>,
    pub initial: BTreeMap<u16, StaticValue>,
    owners: BTreeMap<u16, String>,
    ops: Vec<Op>,
}
impl Link {
    pub(super) fn validate(
        &self,
        loader: &SignedClassPath,
        definition: Definition,
        owner: &str,
    ) -> Result<()> {
        if [
            RUNTIME, STREAM, INTEGER, CLASS, REFLECT, ACCESS, ERROR, EXCEPTION, THROWABLE,
        ]
        .iter()
        .any(|s| !loader.external_definition(s))
            || self.runtime == self.processors
            || self.initial.get(&self.array_field) != Some(&StaticValue::Null)
            || !matches!(self.initial.get(&self.cpu_field), Some(StaticValue::Int(_)))
        {
            return Err(Bad);
        }
        if let Some(access) = &self.accessor {
            access.validate(loader, self, definition.0)?
        }
        self.layout.validate(self)?;
        if let Some(search) = &self.search {
            search.validate(self, definition.0)?;
        }
        if let Some(write) = &self.write {
            write.validate(loader, self)?;
        }
        if let Some(plan) = &self.build {
            plan.validate(loader, definition.0, self)?
        }
        // The array descriptors and their component classes use different
        // type indices. Resolve the component definitions independently.
        let prefix = owner
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .ok_or(Bad)?;
        for suffix in ["$Segment", "$Node"] {
            let component = alloc::format!("{prefix}{suffix}");
            let location = loader.lookup(&component.replace('/', "."))?.ok_or(Bad)?;
            if location.file != usize::from(definition.0)
                || location.descriptor != alloc::format!("L{component};")
            {
                return Err(Bad);
            }
        }
        for (&ty, owner) in &self.owners {
            let path = owner
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or(Bad)?;
            let loc = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
            if loc.file != usize::from(definition.0)
                || loc.type_id != usize::from(ty)
                || loc.descriptor != owner
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(crate) fn owner_kind(&self) -> ClassId {
        SELF
    }
    pub(crate) fn serialized_kind(&self, index: usize) -> Result<ClassId> {
        match index {
            0 => Ok(SEGMENTS),
            1 | 2 => Ok(PRIMITIVE),
            _ => Err(Bad),
        }
    }
    pub(super) fn method(&self) -> Method {
        Method {
            registers: 6,
            params: 0,
            pairs: 0,
            ops: self.ops.clone(),
            guard: None,
        }
    }
}

pub(super) struct Decoder<'a, 'b, 'c> {
    symbols: &'a mut Symbols<'b, 'c>,
    code: &'a [u8],
    pub(super) pc: usize,
    pub(super) ops: Vec<Op>,
    fields: BTreeMap<u16, (u16, usize, StaticValue)>,
    stores: BTreeSet<u16>,
    pub(super) labels: BTreeMap<u16, String>,
    owners: BTreeMap<u16, String>,
}
impl<'a, 'b: 'a, 'c> Decoder<'a, 'b, 'c> {
    pub(super) fn plain(
        symbols: &'a mut Symbols<'b, 'c>,
        class: &DexClass,
        method: &DexMethod,
        shape: (usize, usize, usize, usize),
    ) -> Result<Self> {
        Self::stream(symbols, class, method, shape, 0, 0)
    }
    fn stream(
        symbols: &'a mut Symbols<'b, 'c>,
        class: &DexClass,
        method: &DexMethod,
        shape: (usize, usize, usize, usize),
        handlers: usize,
        trailer: usize,
    ) -> Result<Self> {
        let (registers, params, outs, units) = shape;
        let d = symbols.d;
        let at = method.code_offset.ok_or(Bad)?;
        let end = at + 16 + 2 * units + trailer;
        if at % 4 != 0
            || method.code_units != units
            || d.word(at + 12)? != units
            || d.u16(at)? != registers
            || d.u16(at + 2)? != params
            || d.u16(at + 4)? != outs
            || d.u16(at + 6)? != handlers
            || class.methods.iter().any(|m| {
                m.id != method.id
                    && m.code_offset
                        .is_some_and(|p| p < end && at < p + 16 + 2 * m.code_units)
            })
        {
            return Err(Bad);
        }
        Ok(Self {
            code: d.at(at + 16, 2 * units)?,
            symbols,
            pc: 0,
            ops: Vec::new(),
            fields: BTreeMap::new(),
            stores: BTreeSet::new(),
            labels: BTreeMap::new(),
            owners: BTreeMap::new(),
        })
    }
    pub(super) fn finish(self, method: &DexMethod) -> Result<Body> {
        let at = method.code_offset.ok_or(Bad)?;
        let d = self.symbols.d;
        if self.pc != method.code_units
            || self.pc * 2 != self.code.len()
            || self.code != d.at(at + 16, self.pc * 2)?
        {
            return Err(Bad);
        }
        Ok(Body {
            id: method.id,
            handler: None,
            registers: d.u16(at)? as u8,
            params: d.u16(at + 2)? as u8,
            ops: self.ops,
        })
    }
}
impl Decoder<'_, '_, '_> {
    pub(super) fn emit(&mut self, op: Op) {
        self.ops.push(op)
    }
    pub(super) fn word(&mut self) -> Result<u16> {
        let w = File(self.code).u16(2 * self.pc)?;
        self.pc += 1;
        Ok(w as u16)
    }
    pub(super) fn require(&mut self, word: u16) -> Result<()> {
        if self.word()? != word {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn fixed(&mut self, word: u16, op: Op) -> Result<()> {
        self.require(word)?;
        self.ops.push(op);
        Ok(())
    }
    pub(super) fn next_signature(&mut self) -> Result<(String, String)> {
        let row = self
            .symbols
            .methods
            .at(File(self.code).u16(2 * self.pc + 2)?)?;
        let (name, proto) = self.symbols.signature(row)?;
        Ok((name, proto.descriptor))
    }
    pub(super) fn type_word(&mut self) -> Result<String> {
        let index = self.word()?;
        self.symbols.ty(usize::from(index))
    }
    pub(super) fn cast(&mut self, reg: u8, expected: &str) -> Result<u16> {
        self.require(u16::from_le_bytes([0x1f, reg]))?;
        let interface = self.word()?;
        if self.symbols.ty(usize::from(interface))? != expected {
            return Err(Bad);
        }
        self.emit(Op::Startup(StartupOp::Cast {
            object: reg,
            interface,
        }));
        Ok(interface)
    }
    pub(super) fn label(&mut self, dst: u8) -> Result<u16> {
        self.require(u16::from_le_bytes([0x1a, dst]))?;
        let key = self.word()?;
        let label = self.symbols.symbol(usize::from(key))?;
        if label.is_empty() || label.len() > 128 || label.chars().any(char::is_control) {
            return Err(Bad);
        }
        self.labels.insert(key, label);
        self.ops.push(Op::Label(dst, key));
        Ok(key)
    }
    // A DEX const-string/jumbo may be above 65535. Only the index into
    // this link's bounded literal table is narrowed to an Op::Label.
    pub(super) fn constant(
        &mut self,
        dst: u8,
        wide: bool,
        labels: &mut Vec<(u32, String)>,
    ) -> Result<()> {
        self.require(u16::from_le_bytes([if wide { 0x1b } else { 0x1a }, dst]))?;
        let mut id = u32::from(self.word()?);
        if wide {
            id |= u32::from(self.word()?) << 16;
        }
        let handle = if let Some(i) = labels.iter().position(|entry| entry.0 == id) {
            i
        } else {
            let label = self.symbols.symbol(id as usize)?;
            if labels.len() >= 32
                || label.is_empty()
                || label.len() > 128
                || label.chars().any(char::is_control)
            {
                return Err(Bad);
            }
            let i = labels.len();
            labels.push((id, label));
            i
        };
        self.emit(Op::Label(dst, u16::try_from(handle).map_err(|_| Bad)?));
        Ok(())
    }
    fn store(&mut self, src: u8, opcode: u8, kind: &str, access: usize) -> Result<u16> {
        self.require(u16::from_le_bytes([opcode, src]))?;
        let field = self.word()?;
        let (ty, flags, _) = *self.fields.get(&field).ok_or(Bad)?;
        if flags != access
            || self.symbols.ty(usize::from(ty))? != kind
            || !self.stores.insert(field)
        {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Store { src, field, opcode }));
        Ok(field)
    }
    pub(super) fn invoke(
        &mut self,
        opcode: u8,
        args: &[u8],
        owner: &str,
        name: &str,
        signature: &str,
    ) -> Result<usize> {
        // DEX 35c packs the fifth register into the low nibble of
        // the count byte, leaving four registers in the trailing word.
        if args.len() > 5 || args.iter().any(|&r| r >= 16) {
            return Err(Bad);
        }
        let fifth = args.get(4).copied().unwrap_or(0);
        self.require(u16::from_le_bytes([
            opcode,
            ((args.len() as u8) << 4) | fifth,
        ]))?;
        let id = usize::from(self.word()?);
        let mut slots = [0u8; 5];
        let mut packed = 0u16;
        slots[..args.len()].copy_from_slice(args);
        for (i, &arg) in args.iter().take(4).enumerate() {
            packed |= u16::from(arg) << (4 * i)
        }
        self.require(packed)?;
        let s = &mut self.symbols;
        let at = s.methods.at(id)?;
        let (member, proto) = s.signature(at)?;
        if member != name || proto.descriptor != signature || s.ty(s.d.u16(at)?)? != owner {
            return Err(Bad);
        }
        self.ops.push(Op::Invoke {
            target: Call::Local(id),
            argc: args.len() as u8,
            args: slots,
        });
        Ok(id)
    }
    pub(super) fn allocate(&mut self, dst: u8, owner: &str) -> Result<u16> {
        self.require(u16::from_le_bytes([0x22, dst]))?;
        let kind = self.word()?;
        if self.symbols.ty(usize::from(kind))? != owner {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        Ok(kind)
    }
    fn class(&mut self, dst: u8, token: ClassId, name: &str) -> Result<()> {
        self.require(u16::from_le_bytes([0x1c, dst]))?;
        let ty = self.word()?;
        if self.symbols.ty(usize::from(ty))? != name {
            return Err(Bad);
        }
        self.ops.push(Op::Class(dst, token));
        Ok(())
    }
    fn primitive(&mut self) -> Result<u16> {
        self.require(0x0262)?;
        let field = self.word()?;
        let s = &mut self.symbols;
        let d = s.d;
        let row = Table::read(d, 80, 8)?.at(usize::from(field))?;
        if s.ty(d.u16(row)?)? != INTEGER
            || s.ty(d.u16(row + 2)?)? != CLASS
            || s.symbol(d.word(row + 4)?)? != "TYPE"
        {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: 2,
            field,
            opcode: 0x62,
        }));
        Ok(field)
    }
}

pub(super) fn link(
    d: &File<'_>,
    def: usize,
    class: &DexClass,
    s: &mut Symbols<'_, '_>,
) -> Result<Link> {
    let init = clinit(class)?;
    let at = init.code_offset.ok_or(Bad)?;
    let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
    if d.u16(at)? != 6
        || d.u16(at + 2)? != 0
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 1
        || d.word(at + 12)? != 175
        || init.code_units != 175
    {
        return Err(Bad);
    }
    let end_code = at + 16 + 350;
    if d.u16(end_code)? != 0 {
        return Err(Bad);
    }
    let table = end_code + 2;
    if d.word(table)? != 62
        || d.u16(table + 4)? != 106
        || d.u16(table + 6)? != 1
        || d.at(table + 8, 2)? != [1, 1]
    {
        return Err(Bad);
    }
    let mut end = table + 10;
    if s.ty(d.leb(&mut end)?)? != EXCEPTION
        || d.leb(&mut end)? != 168
        || class.methods.iter().any(|m| {
            m.id != init.id
                && m.code_offset
                    .is_some_and(|p| p < end && at < p + 16 + 2 * m.code_units)
        })
    {
        return Err(Bad);
    }
    let fields = static_values(s, def, class, ty, (at, end), true)?;
    let mut c = Decoder {
        symbols: s,
        code: d.at(at + 16, 350)?,
        pc: 0,
        ops: Vec::new(),
        fields,
        stores: BTreeSet::new(),
        labels: BTreeMap::new(),
        owners: BTreeMap::new(),
    };
    c.require(0x0013)?;
    let bits = c.word()? as i16;
    c.ops.push(Op::Const(0, i32::from(bits)));
    c.store(0, 0x67, "I", 0x0a)?;
    c.require(0x0114)?;
    let lo = c.word()?;
    let hi = c.word()?;
    c.ops
        .push(Op::Const(1, i32::from(lo) | (i32::from(hi) << 16)));
    c.store(1, 0x67, "I", 0x1a)?;
    c.store(0, 0x67, "I", 0x1a)?;
    let runtime = c.invoke(0x71, &[], RUNTIME, "getRuntime", "()Ljava/lang/Runtime;")?;
    c.fixed(0x000c, Op::Result(0))?;
    let processors = c.invoke(0x6e, &[0], RUNTIME, "availableProcessors", "()I")?;
    c.fixed(0x000a, Op::Result(0))?;
    let cpu_field = c.store(0, 0x67, "I", 0x18)?;
    c.fixed(0x3012, Op::Const(0, 3))?;
    c.fixed(0x0023, Op::NewArray(0, 0))?;
    let array = usize::from(c.word()?);
    if c.symbols.ty(array)? != SERIES {
        return Err(Bad);
    }
    let owner = class.descriptor.strip_suffix(';').ok_or(Bad)?;
    let segments = alloc::format!("[{owner}$Segment;");
    let mut primitive = None;
    let mut constructor = None;
    let mut stream = None;
    for i in 0..3 {
        let target = c.allocate(1, STREAM)?;
        if stream.replace(target).is_some_and(|t| t != target) {
            return Err(Bad);
        }
        if i == 0 {
            c.class(2, SEGMENTS, &segments)?;
        } else {
            let id = c.primitive()?;
            if primitive.replace(id).is_some_and(|f| f != id) {
                return Err(Bad);
            }
        }
        let key = c.label(3)?;
        if !valid_identifier(c.labels.get(&key).ok_or(Bad)?) {
            return Err(Bad);
        }
        let method = c.invoke(
            0x70,
            &[1, 3, 2],
            STREAM,
            "<init>",
            "(Ljava/lang/String;Ljava/lang/Class;)V",
        )?;
        if constructor.replace(method).is_some_and(|id| id != method) {
            return Err(Bad);
        }
        c.fixed(0x0212 | ((i as u16) << 12), Op::Const(2, i))?;
        c.fixed(0x014d, Op::PutObject(1, 0, 2))?;
        c.require(0x0200)?;
    }
    let array_field = c.store(0, 0x69, SERIES, 0x1a)?;
    if c.pc != 62 {
        return Err(Bad);
    }

    // The remaining protected path is decoded and checked in full. It
    // must not obtain a capability through parsing or a partial dispatch.
    let method = c.symbols.methods.at(File(c.code).u16(2 * c.pc + 2)?)?;
    let helper = c.symbols.d.u16(method)?;
    let (name, proto) = c.symbols.signature(method)?;
    let (helper_def, helper_class) = lookup(c.symbols, class.file, helper as u16)?;
    let target = helper_class.method(&name, &proto.descriptor).ok_or(Bad)?;
    if target.access != 9
        || !target.direct
        || target.code_offset.is_none()
        || !valid_identifier(&name)
        || helper_class.descriptor.rsplit_once('/').map(|x| x.0)
            != owner.rsplit_once('/').map(|x| x.0)
    {
        return Err(Bad);
    }
    let pending = c.invoke(
        0x71,
        &[],
        &helper_class.descriptor,
        &name,
        "()Lsun/misc/Unsafe;",
    )?;
    if pending != usize::from(target.id) {
        return Err(Bad);
    }
    let accessor = accessor::link(&mut c, helper_def, &helper_class, target, (at, end)).ok();
    c.owners.insert(helper as u16, helper_class.descriptor);
    c.fixed(0x000c, Op::Result(0))?;
    let local_access = c.store(0, 0x69, ACCESS, 0x1a)?;
    c.class(1, SELF, &class.descriptor)?;
    let map_record = layout::Record::read(c.symbols, def, class, SELF)?;
    let mut targets = Vec::new();
    for desc in ["I", "I", "J", "I"] {
        targets.push(c.reflected(&map_record, 2, desc)?)
    }
    let counter = alloc::format!("{owner}$CounterCell;");
    let cell = File(c.code).u16(2 * c.pc + 2)? as u16;
    c.class(2, CELL, &counter)?;
    c.owners.insert(cell, counter);
    let (counter_def, counter_class) = lookup(c.symbols, class.file, cell)?;
    if counter_class.parent.as_deref() != Some(OBJECT)
        || counter_class.descriptor != *c.owners.get(&cell).ok_or(Bad)?
    {
        return Err(Bad);
    }
    let counter_record = layout::Record::read(c.symbols, counter_def, &counter_class, CELL)?;
    targets.push(c.reflected(&counter_record, 3, "J")?);
    c.class(3, NODES, &alloc::format!("[{owner}$Node;"))?;
    let base = c.invoke(
        0x6e,
        &[0, 3],
        ACCESS,
        "arrayBaseOffset",
        "(Ljava/lang/Class;)I",
    )?;
    c.fixed(0x040a, Op::Result(4))?;
    c.fixed(0x4481, Op::Long(Long::FromInt(4, 4)))?;
    let base_field = c.store(4, 0x68, "J", 0x1a)?;
    let scale = c.invoke(
        0x6e,
        &[0, 3],
        ACCESS,
        "arrayIndexScale",
        "(Ljava/lang/Class;)I",
    )?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(
        0x04d8,
        Op::Literal {
            operation: 0,
            dst: 4,
            left: 0,
            right: -1,
        },
    )?;
    c.require(0xff00)?;
    c.fixed(
        0x04b5,
        Op::Math {
            operation: 5,
            dst: 4,
            left: 4,
            right: 0,
        },
    )?;
    let branch = c.ops.len();
    c.fixed(
        0x0439,
        Op::If {
            condition: 1,
            left: 4,
            right: None,
            target: 0,
        },
    )?;
    c.require(12)?;
    let leading = c.invoke(0x71, &[0], INTEGER, "numberOfLeadingZeros", "(I)I")?;
    c.fixed(0x040a, Op::Result(4))?;
    c.fixed(
        0x04d9,
        Op::Literal {
            operation: 1,
            dst: 4,
            left: 4,
            right: 31,
        },
    )?;
    c.require(0x1f04)?;
    let shift_field = c.store(4, 0x67, "I", 0x1a)?;
    c.fixed(0x0000, Op::Nop)?;
    c.fixed(0x000e, Op::Return(None))?;
    if c.pc != 160 {
        return Err(Bad);
    }
    let destination = c.ops.len() as u16;
    let Op::If { target, .. } = &mut c.ops[branch] else {
        return Err(Bad);
    };
    *target = destination;
    c.allocate(4, ERROR)?;
    c.label(5)?;
    c.invoke(0x70, &[4, 5], ERROR, "<init>", "(Ljava/lang/String;)V")?;
    c.fixed(0x0427, Op::Startup(StartupOp::Throw(4, 167)))?;
    if c.pc != 168 {
        return Err(Bad);
    }
    let handler = c.ops.len();
    c.fixed(0x000d, Op::Startup(StartupOp::Catch(0)))?;
    c.allocate(1, ERROR)?;
    c.invoke(0x70, &[1, 0], ERROR, "<init>", "(Ljava/lang/Throwable;)V")?;
    c.fixed(0x0127, Op::Startup(StartupOp::Throw(1, 174)))?;
    if c.pc != 175 {
        return Err(Bad);
    }
    let build = if accessor.is_some() {
        ctor::link(c.symbols, class, &targets).ok()
    } else {
        None
    };
    let search = if build.is_some() {
        search::link(c.symbols, class, &map_record)
            .ok()
            .map(|(search, descriptor)| {
                c.owners.insert(search.node, descriptor);
                search
            })
    } else {
        None
    };
    let mut link = Link {
        search,
        write: None,
        build,
        runtime,
        processors,
        cpu_field,
        array_field,
        handler,
        pending,
        accessor,
        local_access,
        layout: layout::Layout {
            targets,
            base,
            scale,
            leading,
            base_field,
            shift_field,
            map_fields: map_record.len(),
            counter_fields: counter_record.len(),
        },
        primitive: primitive.ok_or(Bad)?,
        constructor: constructor.ok_or(Bad)?,
        stream: stream.ok_or(Bad)?,
        ops: c.ops,
        owners: c.owners,
        labels: c.labels,
        initial: c
            .fields
            .into_iter()
            .map(|(id, (_, _, value))| (id, value))
            .collect(),
    };
    link.layout.validate(&link)?;
    if let Ok(write) = write::link(c.symbols, class, &map_record, &link) {
        link.owners.insert(write.tree.0, write.tree.1.clone());
        link.write = Some(alloc::boxed::Box::new(write));
    }
    Ok(link)
}
