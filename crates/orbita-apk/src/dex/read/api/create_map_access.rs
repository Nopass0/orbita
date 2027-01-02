//! Link the three signed methods used for the desugared map's reference
//! to a platform atomic accessor. The fallback search and both handlers are
//! checked even when the exact name lookup succeeds.
use super::*;

const MISSING: &str = "Ljava/lang/NoSuchFieldException;";
const DENIED: &str = "Ljava/lang/IllegalAccessException;";
const MODIFIER: &str = "Ljava/lang/reflect/Modifier;";
const CLASS_TOKEN: ClassId = ClassId::Defined(29);
const ERROR_CTOR: &str = "(Ljava/lang/String;Ljava/lang/Throwable;)V";

#[derive(Clone)]
pub(crate) struct Body {
    pub id: u16,
    pub handler: Option<usize>,
    registers: u8,
    ops: Vec<Op>,
}
impl Body {
    fn key(&self, file: u16) -> usize {
        (usize::from(file) << 16) | usize::from(self.id)
    }
}

#[derive(Clone)]
pub(crate) struct Plan {
    pub file: u16,
    pub owner: u16,
    pub init: Body,
    pub search: Body,
    pub getter: Body,
    pub field: u16,
    pub cast: u16,
    pub name: u16,
    pub declared: usize,
    pub accessible: usize,
    pub read: usize,
}
impl Plan {
    fn bodies(&self) -> [&Body; 3] {
        [&self.init, &self.search, &self.getter]
    }
    pub(crate) fn keys(&self) -> [usize; 3] {
        self.bodies().map(|m| m.key(self.file))
    }
    pub(crate) fn class(&self) -> ClassId {
        CLASS_TOKEN
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        for body in self.bodies() {
            edges.trace(body.key(self.file), &body.ops, body.handler)?;
            methods.push(Some(Method {
                registers: body.registers,
                params: 0,
                pairs: 0,
                ops: body.ops.clone(),
                guard: None,
            }));
        }
        Ok(())
    }
    pub(super) fn validate(&self, loader: &SignedClassPath, map: &Link, file: u16) -> Result<()> {
        if self.file != file
            || !map.owners.contains_key(&self.owner)
            || usize::from(self.getter.id) != map.pending
            || [MISSING, DENIED, MODIFIER, OBJECT, "Ljava/lang/String;"]
                .iter()
                .any(|name| !loader.external_definition(name))
            || map.labels.get(&self.name).map(String::as_str) != Some("theUnsafe")
        {
            return Err(Bad);
        }
        Ok(())
    }
}

// Validate the code_item, including the precise protected interval,
// one typed catch and the complete handler list, before reading its body.
struct Layout {
    offset: usize,
    end: usize,
    registers: u8,
}
fn layout(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    current: &DexMethod,
    registers: u8,
    units: usize,
    region: Option<(usize, usize, &str, usize)>,
) -> Result<Layout> {
    let d = s.d;
    let offset = current.code_offset.ok_or(Bad)?;
    if !current.direct
        || current.code_units != units
        || offset % 4 != 0
        || d.u16(offset)? != usize::from(registers)
        || d.u16(offset + 2)? != 0
        || d.u16(offset + 4)? != if region.is_some() { 3 } else { 0 }
        || d.u16(offset + 6)? != usize::from(region.is_some())
        || d.word(offset + 12)? != units
    {
        return Err(Bad);
    }
    let mut end = offset + 16 + units * 2;
    if let Some((start, count, exception, handler)) = region {
        if d.word(end)? != start
            || d.u16(end + 4)? != count
            || d.u16(end + 6)? != 1
            || d.at(end + 8, 2)? != [1, 1]
        {
            return Err(Bad);
        }
        end += 10;
        if s.ty(d.leb(&mut end)?)? != exception || d.leb(&mut end)? != handler {
            return Err(Bad);
        }
    }
    if class.methods.iter().any(|m| {
        m.id != current.id
            && m.code_offset
                .is_some_and(|p| p < end && offset < p + 16 + 2 * m.code_units)
    }) {
        return Err(Bad);
    }
    Ok(Layout {
        offset,
        end,
        registers,
    })
}
impl Layout {
    fn decode<'a, 'b, 'c>(
        &self,
        s: &'a mut Symbols<'b, 'c>,
        file: usize,
        units: usize,
    ) -> Result<Decoder<'a, 'b, 'c>>
    where
        'b: 'a,
    {
        let code = s.d.at(self.offset + 16, 2 * units)?;
        Ok(Decoder {
            symbols: s,
            file,
            code,
            pc: 0,
            ops: Vec::new(),
            fields: BTreeMap::new(),
            stores: BTreeSet::new(),
            labels: BTreeMap::new(),
            owners: BTreeMap::new(),
        })
    }
    fn finish(
        &self,
        c: Decoder<'_, '_, '_>,
        method: &DexMethod,
        handler: Option<usize>,
    ) -> Result<Body> {
        if c.pc != method.code_units || c.pc * 2 != c.code.len() {
            return Err(Bad);
        }
        Ok(Body {
            registers: self.registers,
            id: method.id,
            handler,
            ops: c.ops,
        })
    }
}

pub(super) fn link(
    c: &mut Decoder<'_, '_, '_>,
    def: usize,
    class: &DexClass,
    getter: &DexMethod,
    map: (usize, usize),
) -> Result<Plan> {
    let s = &mut c.symbols;
    let d = s.d;
    let owner = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
    if class.access != 0x10
        || class.parent.as_deref() != Some(OBJECT)
        || !class.interfaces.is_empty()
        || class.static_fields != 1
        || class.instance_fields != 0
        || d.word(def + 28)? != 0
    {
        return Err(Bad);
    }
    let init = clinit(class)?;
    let a = layout(s, class, init, 4, 28, Some((9, 8, DENIED, 19)))?;
    let member = s.methods.at(d.u16(a.offset + 18)?)?;
    let (name, proto) = s.signature(member)?;
    let find = class.method(&name, &proto.descriptor).ok_or(Bad)?;
    if !valid_identifier(&name) || find.access != 0x0a || !find.direct {
        return Err(Bad);
    }
    let b = layout(s, class, find, 7, 58, Some((0, 8, MISSING, 9)))?;
    let g = layout(s, class, getter, 1, 3, None)?;
    if [&a, &b, &g]
        .iter()
        .any(|l| l.offset < map.1 && map.0 < l.end)
    {
        return Err(Bad);
    }
    let values = static_values(s, def, class, owner, (a.offset, a.end), false)?;
    let mut x = a.decode(s, class.file, 28)?;
    x.fields = values;
    if x.invoke(
        0x71,
        &[],
        &class.descriptor,
        &name,
        "()Ljava/lang/reflect/Field;",
    )? != usize::from(find.id)
    {
        return Err(Bad);
    }
    x.fixed(0x000c, Op::Result(0))?;
    x.fixed(0x1112, Op::Const(1, 1))?;
    let accessible = x.invoke(0x6e, &[0, 1], REFLECT, "setAccessible", "(Z)V")?;
    x.fixed(0x0112, Op::Const(1, 0))?;
    let read = x.invoke(
        0x6e,
        &[0, 1],
        REFLECT,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    x.fixed(0x010c, Op::Result(1))?;
    x.require(0x011f)?;
    let cast = x.word()?;
    if x.symbols.ty(usize::from(cast))? != ACCESS {
        return Err(Bad);
    }
    x.ops.push(Op::Startup(StartupOp::Cast {
        object: 1,
        interface: cast,
    }));
    let field = x.store(1, 0x69, ACCESS, 0x1a)?;
    if x.fields.get(&field) != Some(&(cast, 0x1a, StaticValue::Null)) {
        return Err(Bad);
    }
    x.fixed(0, Op::Nop)?;
    x.fixed(0x000e, Op::Return(None))?;
    let caught = x.ops.len();
    x.fixed(0x010d, Op::Startup(StartupOp::Catch(1)))?;
    x.allocate(2, ERROR)?;
    x.label(3)?;
    x.invoke(0x70, &[2, 3, 1], ERROR, "<init>", ERROR_CTOR)?;
    x.fixed(0x0227, Op::Startup(StartupOp::Throw(2, 27)))?;
    let init = a.finish(x, init, Some(caught))?;

    let mut x = b.decode(s, class.file, 58)?;
    x.class(0, CLASS_TOKEN, ACCESS)?;
    let name = x.label(1)?;
    let label = x.labels.get(&name).ok_or(Bad)?;
    if label != "theUnsafe" {
        return Err(Bad);
    }
    c.labels.insert(name, label.clone());
    let declared = x.invoke(
        0x6e,
        &[0, 1],
        CLASS,
        "getDeclaredField",
        "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
    )?;
    x.fixed(0x000c, Op::Result(0))?;
    x.fixed(0x0011, Op::Return(Some(0)))?;
    let caught = x.ops.len();
    x.fixed(0x000d, Op::Startup(StartupOp::Catch(0)))?;
    x.class(1, CLASS_TOKEN, ACCESS)?;
    x.invoke(
        0x6e,
        &[1],
        CLASS,
        "getDeclaredFields",
        "()[Ljava/lang/reflect/Field;",
    )?;
    x.fixed(0x010c, Op::Result(1))?;
    x.fixed(0x1221, Op::ArrayLength(2, 1))?;
    x.fixed(0x0312, Op::Const(3, 0))?;
    let test = x.ops.len();
    x.fixed(
        0x2335,
        Op::If {
            condition: 3,
            left: 3,
            right: Some(2),
            target: 0,
        },
    )?;
    x.require(30)?;
    x.fixed(0x0446, Op::GetObject(4, 1, 3))?;
    x.require(0x0301)?;
    x.invoke(0x6e, &[4], REFLECT, "getModifiers", "()I")?;
    x.fixed(0x050a, Op::Result(5))?;
    x.invoke(0x71, &[5], MODIFIER, "isStatic", "(I)Z")?;
    x.fixed(0x050a, Op::Result(5))?;
    let is_static = x.ops.len();
    x.fixed(
        0x0538,
        Op::If {
            condition: 0,
            left: 5,
            right: None,
            target: 0,
        },
    )?;
    x.require(15)?;
    x.invoke(0x6e, &[4], REFLECT, "getType", "()Ljava/lang/Class;")?;
    x.fixed(0x050c, Op::Result(5))?;
    x.class(6, CLASS_TOKEN, ACCESS)?;
    x.invoke(
        0x6e,
        &[6, 5],
        CLASS,
        "isAssignableFrom",
        "(Ljava/lang/Class;)Z",
    )?;
    x.fixed(0x050a, Op::Result(5))?;
    let assignable = x.ops.len();
    x.fixed(
        0x0538,
        Op::If {
            condition: 0,
            left: 5,
            right: None,
            target: 0,
        },
    )?;
    x.require(3)?;
    x.fixed(0x0411, Op::Return(Some(4)))?;
    let next = x.ops.len();
    x.fixed(
        0x03d8,
        Op::Literal {
            operation: 0,
            dst: 3,
            left: 3,
            right: 1,
        },
    )?;
    x.require(0x0103)?;
    x.fixed(0xe328, Op::Goto(test as u16))?;
    let exhausted = x.ops.len();
    for (from, to) in [(test, exhausted), (is_static, next), (assignable, next)] {
        let Op::If { target, .. } = &mut x.ops[from] else {
            return Err(Bad);
        };
        *target = to as u16;
    }
    x.allocate(1, ERROR)?;
    x.label(2)?;
    x.invoke(0x70, &[1, 2, 0], ERROR, "<init>", ERROR_CTOR)?;
    let fail = x.ops.len() as u16 + 1;
    x.fixed(0x0228, Op::Goto(fail + 1))?;
    x.fixed(0x0127, Op::Startup(StartupOp::Throw(1, 56)))?;
    x.fixed(0xff28, Op::Goto(fail))?;
    let search = b.finish(x, find, Some(caught))?;

    let mut x = g.decode(s, class.file, 3)?;
    x.fixed(
        0x0062,
        Op::Startup(StartupOp::ReadStatic {
            dst: 0,
            field,
            opcode: 0x62,
        }),
    )?;
    x.require(field)?;
    x.fixed(0x0011, Op::Return(Some(0)))?;
    let getter = g.finish(x, getter, None)?;
    Ok(Plan {
        file: u16::try_from(class.file).map_err(|_| Bad)?,
        owner,
        init,
        search,
        getter,
        field,
        cast,
        name,
        declared,
        accessible,
        read,
    })
}
