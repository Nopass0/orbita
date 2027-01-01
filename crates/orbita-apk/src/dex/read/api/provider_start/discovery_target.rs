//! Bind a signed enum switch across a DEX boundary. Class and field names,
//! descriptors and access rights are checked again in the declaring file.
use super::*;
#[path = "discovery_cases.rs"]
mod cases;
#[path = "discovery_rise.rs"]
mod rise;
#[path = "discovery_switch.rs"]
mod switch;
pub(in crate::dex::read::api::directory::bootstrap) use cases::{
    begin as packed_keys, payload as packed_targets,
};
pub(in crate::dex::read::api::directory::bootstrap) use switch::listener_table;

const MISSING: &str = "Ljava/lang/NoSuchFieldError;";
const BAD_ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";

pub(crate) struct Alias {
    pub reference: u16,
    pub field: u16,
    pub name: String,
}

pub(crate) struct TableLink {
    pub field: u16,
    pub call: u16,
    pub ordinal: u16,
    pub reads: Vec<Alias>,
}

pub(crate) struct Values {
    pub ty: u16,
    pub init: u16,
    pub entry: u16,
    pub array: u16,
    pub field: u16,
    pub clone: u16,
}

pub(crate) struct Binding {
    owner: Local,
    map_name: String,
    state_map_name: String,
    state_name: String,
    state_fields: Vec<(String, u16)>,
    methods: Vec<Method>,
    pub slot: usize,
    pub getter: u16,
    pub selector: u16,
    pub ordinal: u16,
    pub clinit: u16,
    pub tables: [TableLink; 2],
    pub values: Vec<Values>,
    pub results: Vec<Alias>,
    pub cases: Vec<u16>,
}

fn alias(s: &mut Symbols<'_, '_>, field: u16, class: &str, ty: &str) -> Result<String> {
    let d = s.d;
    let row = Table::read(d, 80, 8)?.at(field as usize)?;
    if s.ty(d.u16(row)?)? != class || s.ty(d.u16(row + 2)?)? != ty {
        return Err(Bad);
    }
    s.symbol(d.word(row + 4)?)
}

fn values(s: &mut Symbols<'_, '_>, owner: &Class) -> Result<(Method, Values)> {
    let class = &owner.class;
    let array = alloc::format!("[{}", class.descriptor);
    let method = class
        .method("values", &alloc::format!("(){array}"))
        .ok_or(Bad)?;
    if method.access != 9 || !method.direct || class.method("ordinal", "()I").is_some() {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, class, method, 0, 1, 9)?;
    let src = c.local(0x62)?;
    let field = c.next()?;
    let member = owner.field(field)?;
    if member.access != 0x101a || s.ty(member.ty as usize)? != array {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: src,
        field,
        opcode: 0x62,
    }));
    let clone = c.public_call(s, 0x6e, &[src], &array, "clone", "()Ljava/lang/Object;")?;
    let object = c.result()?;
    if c.take(0x1f)? != object || c.next()? != member.ty || c.take(0x11)? != object {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Cast {
        object,
        interface: member.ty,
    }));
    c.ops.push(Op::Return(Some(object)));
    Ok((
        c.finish(0)?,
        Values {
            ty: owner.ty,
            init: owner.initializer()?.id,
            entry: method.id,
            array: member.ty,
            field,
            clone,
        },
    ))
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    state: &Class,
    event: &str,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<Binding> {
    let name = &state.class.descriptor;
    let map = switch::owner(s, state.class.file, event, locate)?;
    let owner = Local {
        file: state.class.file,
        ty: map.ty,
        access: map.class.access,
        owner: map.class.descriptor.clone(),
    };
    let m = map.initializer()?;
    let (init, tables) = switch::compile(s, &map, m, event, state)?;
    let (method, info) = values(s, state)?;
    if tables[1].call != info.entry {
        return Err(Bad);
    }
    let state_fields = state
        .fields
        .iter()
        .filter(|f| f.ty == state.ty && f.access == 0x4019)
        .map(|f| (f.name.clone(), f.id))
        .collect();
    Ok(Binding {
        owner,
        map_name: map.field(tables[0].field)?.name.clone(),
        state_map_name: map.field(tables[1].field)?.name.clone(),
        state_name: name.clone(),
        state_fields,
        methods: vec![init, method],
        slot: 0,
        getter: 0,
        selector: 0,
        ordinal: 0,
        clinit: m.id,
        tables,
        values: vec![info],
        results: Vec::new(),
        cases: Vec::new(),
    })
}

impl Binding {
    pub(super) fn primary(
        &mut self,
        s: &mut Symbols<'_, '_>,
        event: &Class,
        name: &str,
        signature: &str,
    ) -> Result<()> {
        if self.tables[0].reads.len() + 1 != event.class.static_fields
            || !same_package(&self.owner.owner, &event.class.descriptor)
        {
            return Err(Bad);
        }
        for read in &mut self.tables[0].reads {
            read.field = resolve_field(&event.fields, event.ty, &read.name)?;
        }
        let (method, info) = values(s, event)?;
        let m = event.class.method(name, signature).ok_or(Bad)?;
        if m.direct || !matches!(m.access, 1 | 0x11) {
            return Err(Bad);
        }
        let getter = cases::compile(s, event, m, self)?;
        self.getter = m.id;
        self.values.insert(0, info);
        self.methods.insert(1, method);
        self.methods.insert(0, getter);
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        if self.methods.len() != 4
            || self.values.len() != 2
            || slot + 4 > Discovery::MAX_METHODS
            || [MISSING, BAD_ARGUMENT]
                .iter()
                .any(|name| lookup(name).is_some())
            || !lookup(&self.owner.owner).is_some_and(|(f, t, v)| {
                f as usize == self.owner.file
                    && t == self.owner.ty
                    && v as usize == self.owner.access
            })
        {
            return None;
        }
        let allowance = self.methods.iter().map(|m| m.ops.len()).sum();
        for (i, m) in self.methods.iter().enumerate() {
            edges.trace(slot + i, &m.ops, None).ok()?;
        }
        self.slot = slot;
        start.methods.extend(self.methods.drain(..).map(Some));
        Some(allowance)
    }
}
