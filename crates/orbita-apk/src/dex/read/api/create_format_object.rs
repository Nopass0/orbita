//! Resolve the covariant factory bridge and both constructors in the
//! formatter's own DEX. The printer and parser are separate active uses.
use super::*;
#[path = "create_control.rs"]
mod control;
#[path = "create_date_parser.rs"]
mod parser;
pub(crate) use parser::Parsing;
#[path = "create_printer.rs"]
mod printer;
pub(crate) use printer::{Pattern, Printing};

const DATE: &str = "Ljava/util/Date;";
const SERIAL: &str = "Ljava/io/Serializable;";
const INIT: &str = "(Ljava/lang/String;Ljava/util/TimeZone;Ljava/util/Locale;)V";
const WITH_DATE: &str =
    "(Ljava/lang/String;Ljava/util/TimeZone;Ljava/util/Locale;Ljava/util/Date;)V";

#[derive(Clone)]
pub(crate) struct Part {
    pub field: u16,
    pub kind: u16,
    pub constructor: u16,
    pub initializer: u16,
    descriptor: String,
    interface: String,
}

#[derive(Clone)]
pub(crate) struct Creation {
    pub file: u16,
    pub format: u16,
    pub bridge: Body,
    pub factory: Body,
    pub first: Body,
    pub second: Body,
    pub parent: usize,
    pub printer: Part,
    pub parser: Part,
    pub printing: Option<alloc::boxed::Box<Printing>>,
    pub parsing: Option<alloc::boxed::Box<Parsing>>,
}

impl Creation {
    fn bodies(&self) -> [&Body; 4] {
        [&self.bridge, &self.factory, &self.first, &self.second]
    }
    pub(crate) fn keys(&self) -> [usize; 4] {
        self.bodies().map(|b| b.key(self.file))
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        for body in self.bodies() {
            body.append(self.file, methods, edges)?;
        }
        if let Some(printing) = &self.printing {
            printing.append(methods, edges)?
        }
        Ok(())
    }
    pub(super) fn validate(
        &self,
        link: &Dispatch,
        plan: &Plan,
        loader: &SignedClassPath,
    ) -> Result<()> {
        if self.file != link.file
            || self.bridge.id != link.bridge
            || self.format != plan.source.1
            || self.printer.kind == self.parser.kind
            || self.printer.field == self.parser.field
            || self.printer.interface == self.parser.interface
            || !loader.external_definition(DATE)
            || !loader.external_definition(SERIAL)
        {
            return Err(Bad);
        }
        if let Some(printing) = &self.printing {
            printing.validate(self, link, plan, loader)?
        }
        if let Some(parsing) = &self.parsing {
            parsing.validate(loader, self)?;
        }
        for part in [&self.printer, &self.parser] {
            for name in [&part.descriptor, &part.interface] {
                let path = name
                    .strip_prefix('L')
                    .and_then(|s| s.strip_suffix(';'))
                    .ok_or(Bad)?;
                let location = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
                if location.file != usize::from(self.file)
                    || &location.descriptor != name
                    || (name == &part.descriptor && location.type_id != usize::from(part.kind))
                {
                    return Err(Bad);
                }
            }
        }
        Ok(())
    }
}

struct Member {
    id: u16,
    flags: usize,
    ty: u16,
}
fn members(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
) -> Result<BTreeMap<String, Member>> {
    let d = s.d;
    let mut pos = d.data(d.word(def + 24)?, 1)?;
    let statics = d.leb(&mut pos)?;
    let count = d.leb(&mut pos)?;
    if statics != class.static_fields
        || statics > 32
        || count != class.instance_fields
        || !(1..=32).contains(&count)
    {
        return Err(Bad);
    }
    if d.leb(&mut pos)?.checked_add(d.leb(&mut pos)?) != Some(class.methods.len()) {
        return Err(Bad);
    }
    for _ in 0..statics {
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
    }
    let table = Table::read(d, 80, 8)?;
    let mut id = 0;
    let mut result = BTreeMap::new();
    for index in 0..count {
        id = next_id(d, &mut pos, id, index)?;
        let flags = d.leb(&mut pos)?;
        let row = table.at(id)?;
        let name = s.symbol(d.word(row + 4)?)?;
        let field = Member {
            id: u16::try_from(id).map_err(|_| Bad)?,
            flags,
            ty: d.u16(row + 2)? as u16,
        };
        if flags & 8 != 0
            || (flags & 7).count_ones() > 1
            || d.u16(row)? != d.word(def)?
            || !valid_identifier(&name)
            || result.insert(name, field).is_some()
        {
            return Err(Bad);
        }
    }
    Ok(result)
}

fn constructor<'a>(class: &'a DexClass, sig: &str) -> Result<&'a DexMethod> {
    let ctor = class.method("<init>", sig).ok_or(Bad)?;
    if ctor.access != 0x10004 || !ctor.direct || ctor.code_offset.is_none() || ctor.code_units == 0
    {
        return Err(Bad);
    }
    Ok(ctor)
}

fn component(s: &mut Symbols<'_, '_>, field: &Member, outer: &DexClass, sig: &str) -> Result<Part> {
    let (def, class) = lookup(s, outer.file, field.ty)?;
    if field.flags != 0x12
        || class.access != 1
        || class.parent.as_deref() != Some(OBJECT)
        || class.descriptor.rsplit_once('/').map(|v| v.0)
            != outer.descriptor.rsplit_once('/').map(|v| v.0)
        || class.interfaces.len() != 2
        || !class.interfaces.iter().any(|v| v == SERIAL)
        || class.descriptor == outer.descriptor
    {
        return Err(Bad);
    }
    let interface = class
        .interfaces
        .iter()
        .find(|v| outer.interfaces.contains(v))
        .ok_or(Bad)?
        .clone();
    let at = s.d.data(s.d.word(def + 12)?, 4)?;
    let mut interface_ty = None;
    if s.d.word(at)? != 2 {
        return Err(Bad);
    }
    for i in 0..2 {
        let ty = s.d.u16(at + 4 + 2 * i)?;
        if s.ty(ty)? == interface {
            interface_ty = Some(ty as u16);
        }
    }
    let (_, declared) = lookup(s, outer.file, interface_ty.ok_or(Bad)?)?;
    if declared.descriptor != interface
        || declared.access != 0x601
        || declared.parent.as_deref() != Some(OBJECT)
        || declared.static_fields != 0
        || declared.instance_fields != 0
        || !declared.interfaces.is_empty()
        || declared
            .methods
            .iter()
            .any(|m| m.direct || m.access != 0x401 || m.code_offset.is_some())
    {
        return Err(Bad);
    }
    let constructor = constructor(&class, sig)?.id;
    let initializer = clinit(&class)?.id;
    Ok(Part {
        field: field.id,
        kind: field.ty,
        constructor,
        initializer,
        descriptor: class.descriptor,
        interface,
    })
}

fn create_part(c: &mut Decoder<'_, '_, '_>, part: &Part, regs: &[u8], sig: &str) -> Result<()> {
    if c.allocate(0, &part.descriptor)? != part.kind
        || c.invoke(0x70, regs, &part.descriptor, "<init>", sig)? != usize::from(part.constructor)
    {
        return Err(Bad);
    }
    c.fixed(
        0x105b,
        Op::Field {
            store: true,
            actor: 1,
            register: 0,
            field: part.field,
        },
    )?;
    c.require(part.field)
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    child: &DexClass,
    bridge_id: u16,
) -> Result<Creation> {
    if class.access != 1
        || class.parent.as_deref() != Some(FORMAT)
        || class.interfaces.len() != 2
        || class.instance_fields != 2
        || class.interfaces.iter().any(|s| s == SERIAL)
    {
        return Err(Bad);
    }
    let fields = members(s, def, class)?;
    let printer = component(s, fields.get("printer").ok_or(Bad)?, class, INIT)?;
    let parser = component(s, fields.get("parser").ok_or(Bad)?, class, WITH_DATE)?;
    let owner = &class.descriptor;
    let format = u16::try_from(s.d.word(def)?).map_err(|_| Bad)?;
    let method = child
        .methods
        .iter()
        .find(|m| m.id == bridge_id)
        .ok_or(Bad)?;
    let signature =
        alloc::format!("(Ljava/lang/String;Ljava/util/TimeZone;Ljava/util/Locale;){owner}");
    let implementation = child.method(&method.name, &signature).ok_or(Bad)?;
    if implementation.direct || !matches!(implementation.access, 1 | 4) {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, child, method, (4, 4, 4, 5))?;
    if c.invoke(
        0x6e,
        &[0, 1, 2, 3],
        &child.descriptor,
        &method.name,
        &signature,
    )? != usize::from(implementation.id)
    {
        return Err(Bad);
    }
    c.fixed(0x010c, Op::Result(1))?;
    c.fixed(0x0111, Op::Return(Some(1)))?;
    let bridge = c.finish(method)?;
    let first = constructor(class, INIT)?;
    let second = constructor(class, WITH_DATE)?;
    let mut c = Decoder::plain(s, child, implementation, (5, 4, 4, 6))?;
    if c.allocate(0, owner)? != format
        || c.invoke(0x70, &[0, 2, 3, 4], owner, "<init>", INIT)? != usize::from(first.id)
    {
        return Err(Bad);
    }
    c.fixed(0x0011, Op::Return(Some(0)))?;
    let factory = c.finish(implementation)?;
    let mut c = Decoder::plain(s, class, first, (5, 4, 5, 5))?;
    c.fixed(0x0012, Op::Const(0, 0))?;
    if c.invoke(0x70, &[1, 2, 3, 4, 0], owner, "<init>", WITH_DATE)? != usize::from(second.id) {
        return Err(Bad);
    }
    c.fixed(0x000e, Op::Return(None))?;
    let first = c.finish(first)?;
    let mut c = Decoder::plain(s, class, second, (6, 5, 5, 18))?;
    let parent = c.invoke(0x70, &[1], FORMAT, "<init>", "()V")?;
    create_part(&mut c, &printer, &[0, 2, 3, 4], INIT)?;
    create_part(&mut c, &parser, &[0, 2, 3, 4, 5], WITH_DATE)?;
    c.fixed(0x000e, Op::Return(None))?;
    let second = c.finish(second)?;
    let printing = printer::link(s, class.file, &printer)
        .ok()
        .map(alloc::boxed::Box::new);
    let parsing = printing
        .as_ref()
        .and_then(|p| p.pattern.as_ref())
        .and_then(|p| p.estimates.as_ref())
        .and_then(|_| parser::link(s, class.file, &parser).ok())
        .map(alloc::boxed::Box::new);
    Ok(Creation {
        file: u16::try_from(class.file).map_err(|_| Bad)?,
        format,
        bridge,
        factory,
        first,
        second,
        parent,
        printing,
        parsing,
        printer,
        parser,
    })
}
