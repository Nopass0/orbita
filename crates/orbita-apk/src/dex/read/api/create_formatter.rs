//! Resolve the static formatter call and the virtual cache lookup. The
//! runtime receiver is the verified anonymous child of the cache class.
use super::map_init::Decoder;
use super::*;

#[path = "create_key_hash.rs"]
mod hash;
pub(crate) use hash::HashMethod;
#[path = "create_format_object.rs"]
mod object;
pub(crate) use object::{Creation, Parsing, Pattern, Printing};

const ZONE: &str = "Ljava/util/TimeZone;";
const LOCALE: &str = "Ljava/util/Locale;";
const NULL: &str = "Ljava/lang/NullPointerException;";
const CACHE_SIGNATURE: &str =
    "(Ljava/lang/String;Ljava/util/TimeZone;Ljava/util/Locale;)Ljava/text/Format;";

#[derive(Clone)]
pub(crate) struct Dispatch {
    pub file: u16,
    pub factory: Body,
    pub lookup: Body,
    pub zone: usize,
    pub locale: usize,
    pub format: u16,
    pub key: u16,
    pub key_ctor: usize,
    pub constructor: Body,
    pub object: usize,
    pub keys_field: u16,
    pub hash_field: u16,
    pub hash: Option<HashMethod>,
    pub creation: Option<alloc::boxed::Box<Creation>>,
    pub get: usize,
    pub create: usize,
    pub bridge: u16,
    pub insert: usize,
    key_class: String,
}
impl Dispatch {
    pub(crate) fn keys(&self) -> [usize; 3] {
        [
            self.factory.key(self.file),
            self.lookup.key(self.file),
            self.constructor.key(self.file),
        ]
    }
    pub(super) fn append(
        &self,
        methods: &mut Vec<Option<Method>>,
        edges: &mut early::Edges,
    ) -> Result<()> {
        self.factory.append(self.file, methods, edges)?;
        self.lookup.append(self.file, methods, edges)?;
        self.constructor.append(self.file, methods, edges)
    }
    pub(super) fn validate(&self, plan: &Plan, loader: &SignedClassPath) -> Result<()> {
        if self.file != plan.source.0
            || self.factory.id != plan.source.2
            || plan.cache.as_ref().ok_or(Bad)?.object != self.object
            || usize::from(self.constructor.id) != self.key_ctor
            || self.hash_field == self.keys_field
            || self
                .hash
                .as_ref()
                .is_some_and(|h| h.file != self.file || h.element == self.object)
            || self.zone == self.locale
            || self.get == self.insert
            || self.create == usize::from(self.bridge)
            || [ZONE, LOCALE, NULL, FORMAT, "Ljava/lang/String;"]
                .iter()
                .any(|n| !loader.external_definition(n))
        {
            return Err(Bad);
        }
        if let Some(creation) = &self.creation {
            creation.validate(self, plan, loader)?;
        }
        let name = self
            .key_class
            .strip_prefix('L')
            .and_then(|v| v.strip_suffix(';'))
            .ok_or(Bad)?;
        let class = loader.lookup(&name.replace('/', "."))?.ok_or(Bad)?;
        if class.descriptor != self.key_class
            || class.file != usize::from(self.file)
            || class.type_id != usize::from(self.key)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn virtual_call(
    c: &mut Decoder<'_, '_, '_>,
    args: &[u8],
    base: &DexClass,
    child: &DexClass,
    abstract_method: bool,
) -> Result<(u16, Option<u16>)> {
    let (name, signature) = c.next_signature()?;
    if signature != CACHE_SIGNATURE || !valid_identifier(&name) {
        return Err(Bad);
    }
    let method = base.method(&name, &signature).ok_or(Bad)?;
    let override_method = child.method(&name, &signature);
    let bridge = if abstract_method {
        let bridge = override_method.ok_or(Bad)?;
        if method.access != 0x404
            || method.code_offset.is_some()
            || bridge.direct
            || !matches!(bridge.access, 0x1044 | 0x1041)
            || bridge.code_offset.is_none()
            || bridge.code_units == 0
        {
            return Err(Bad);
        }
        Some(bridge.id)
    } else {
        if method.access != 1 || method.code_offset.is_none() || override_method.is_some() {
            return Err(Bad);
        }
        None
    };
    if method.direct
        || c.invoke(0x6e, args, &base.descriptor, &name, &signature)? != usize::from(method.id)
    {
        return Err(Bad);
    }
    Ok((method.id, bridge))
}

// Both fields are private to this exact type. Verify class_data as well as
// the field table before binding any iput-object from the constructor.
fn key_fields(s: &mut Symbols<'_, '_>, def: usize, component: &DexClass) -> Result<(u16, u16)> {
    let d = s.d;
    let mut pos = d.data(d.word(def + 24)?, 1)?;
    if component.static_fields != 0
        || component.instance_fields != 2
        || d.word(def + 28)? != 0
        || d.leb(&mut pos)? != 0
        || d.leb(&mut pos)? != 2
    {
        return Err(Bad);
    }
    let direct = d.leb(&mut pos)?;
    if direct.checked_add(d.leb(&mut pos)?) != Some(component.methods.len()) {
        return Err(Bad);
    }
    let table = Table::read(d, 80, 8)?;
    let mut id = 0usize;
    let mut hash = None;
    let mut keys = None;
    for _ in 0..2 {
        id = id.checked_add(d.leb(&mut pos)?).ok_or(Bad)?;
        let flags = d.leb(&mut pos)?;
        let row = table.at(id)?;
        if d.u16(row)? != d.word(def)? || !valid_identifier(&s.symbol(d.word(row + 4)?)?) {
            return Err(Bad);
        }
        let field = u16::try_from(id).map_err(|_| Bad)?;
        match (s.ty(d.u16(row + 2)?)?.as_str(), flags) {
            ("I", 0x02) if hash.is_none() => hash = Some(field),
            ("[Ljava/lang/Object;", 0x12) if keys.is_none() => keys = Some(field),
            _ => return Err(Bad),
        }
    }
    Ok((hash.ok_or(Bad)?, keys.ok_or(Bad)?))
}

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
    child: &DexClass,
    base: &DexClass,
    outer: &Entry,
    cache: &cache::Constructors,
    id: u16,
) -> Result<Dispatch> {
    let method = class.methods.iter().find(|m| m.id == id).ok_or(Bad)?;
    let mut c = Decoder::plain(s, class, method, (4, 2, 4, 10))?;
    c.fixed(
        0x0062,
        Op::Startup(StartupOp::ReadStatic {
            dst: 0,
            field: outer.field,
            opcode: 0x62,
        }),
    )?;
    c.require(outer.field)?;
    c.fixed(0x0112, Op::Const(1, 0))?;
    let (target, _) = virtual_call(&mut c, &[0, 2, 1, 3], base, child, false)?;
    c.fixed(0x000c, Op::Result(0))?;
    c.fixed(
        0x001f,
        Op::Startup(StartupOp::Cast {
            object: 0,
            interface: outer.definition.1,
        }),
    )?;
    c.require(outer.definition.1)?;
    c.fixed(0x0011, Op::Return(Some(0)))?;
    let factory = c.finish(method)?;
    let method = base.methods.iter().find(|m| m.id == target).ok_or(Bad)?;
    let key_class = alloc::format!(
        "{}$MultipartKey;",
        base.descriptor.strip_suffix(';').ok_or(Bad)?
    );
    let mut c = Decoder::plain(s, base, method, (7, 4, 4, 65))?;
    c.fixed(
        0x0438,
        Op::If {
            condition: 0,
            left: 4,
            right: None,
            target: 31,
        },
    )?;
    c.require(57)?;
    c.fixed(
        0x0539,
        Op::If {
            condition: 1,
            left: 5,
            right: None,
            target: 4,
        },
    )?;
    c.require(6)?;
    let zone = c.invoke(0x71, &[], ZONE, "getDefault", "()Ljava/util/TimeZone;")?;
    c.fixed(0x050c, Op::Result(5))?;
    c.fixed(
        0x0639,
        Op::If {
            condition: 1,
            left: 6,
            right: None,
            target: 7,
        },
    )?;
    c.require(6)?;
    let locale = c.invoke(0x71, &[], LOCALE, "getDefault", "()Ljava/util/Locale;")?;
    c.fixed(0x060c, Op::Result(6))?;
    let key = c.allocate(0, &key_class)?;
    c.fixed(0x3112, Op::Const(1, 3))?;
    c.fixed(0x1123, Op::NewArray(1, 1))?;
    if c.type_word()? != "[Ljava/lang/Object;" {
        return Err(Bad);
    }
    for index in 0u8..3 {
        c.fixed(
            0x0212 | (u16::from(index) << 12),
            Op::Const(2, i32::from(index)),
        )?;
        c.fixed(
            u16::from_le_bytes([0x4d, 4 + index]),
            Op::PutObject(4 + index, 1, 2),
        )?;
        c.require(0x0201)?;
    }
    let key_ctor = c.invoke(
        0x70,
        &[0, 1],
        &key_class,
        "<init>",
        "([Ljava/lang/Object;)V",
    )?;
    c.fixed(
        0x3154,
        Op::Startup(StartupOp::ReadMember {
            dst: 1,
            receiver: 3,
            field: cache.field,
        }),
    )?;
    c.require(cache.field)?;
    let get = c.invoke(
        0x72,
        &[1, 0],
        MAP,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    c.fixed(0x010c, Op::Result(1))?;
    let format = c.cast(1, FORMAT)?;
    c.fixed(
        0x0139,
        Op::If {
            condition: 1,
            left: 1,
            right: None,
            target: 30,
        },
    )?;
    c.require(17)?;
    let (create, bridge) = virtual_call(&mut c, &[3, 4, 5, 6], base, child, true)?;
    c.fixed(0x010c, Op::Result(1))?;
    c.fixed(
        0x3254,
        Op::Startup(StartupOp::ReadMember {
            dst: 2,
            receiver: 3,
            field: cache.field,
        }),
    )?;
    c.require(cache.field)?;
    let insert = c.invoke(
        0x72,
        &[2, 0, 1],
        MAP,
        "putIfAbsent",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    )?;
    c.fixed(0x020c, Op::Result(2))?;
    if c.cast(2, FORMAT)? != format {
        return Err(Bad);
    }
    c.fixed(
        0x0238,
        Op::If {
            condition: 0,
            left: 2,
            right: None,
            target: 30,
        },
    )?;
    c.require(3)?;
    c.fixed(0x2107, Op::Move(1, 2))?;
    c.fixed(0x0111, Op::Return(Some(1)))?;
    c.allocate(0, NULL)?;
    c.label(1)?;
    c.invoke(0x70, &[0, 1], NULL, "<init>", "(Ljava/lang/String;)V")?;
    c.fixed(0x0027, Op::Startup(StartupOp::Throw(0, 64)))?;
    let lookup_body = c.finish(method)?;
    let (definition, component) = lookup(s, class.file, key)?;
    let ctor = component
        .method("<init>", "([Ljava/lang/Object;)V")
        .ok_or(Bad)?;
    if component.descriptor != key_class
        || component.parent.as_deref() != Some(OBJECT)
        || !matches!(component.access, 0 | 1 | 0x10 | 0x11)
        || !component.interfaces.is_empty()
        || component.method("<clinit>", "()V").is_some()
        || !ctor.direct
        || !matches!(ctor.access, 0x10001 | 0x10081)
        || ctor.code_offset.is_none()
        || ctor.code_units == 0
        || usize::from(ctor.id) != key_ctor
    {
        return Err(Bad);
    }
    let (hash_field, keys_field) = key_fields(s, definition, &component)?;
    let mut c = Decoder::plain(s, &component, ctor, (2, 2, 1, 6))?;
    let object = c.invoke(0x70, &[0], OBJECT, "<init>", "()V")?;
    if object != cache.object {
        return Err(Bad);
    }
    c.fixed(
        0x015b,
        Op::Field {
            store: true,
            actor: 0,
            register: 1,
            field: keys_field,
        },
    )?;
    c.require(keys_field)?;
    c.fixed(0x000e, Op::Return(None))?;
    let constructor = c.finish(ctor)?;
    let bridge = bridge.ok_or(Bad)?;
    Ok(Dispatch {
        file: outer.definition.0,
        factory,
        lookup: lookup_body,
        zone,
        locale,
        format,
        key,
        key_ctor,
        constructor,
        hash: hash::link(s, &component, hash_field, keys_field).ok(),
        hash_field,
        keys_field,
        object,
        get,
        create: usize::from(create),
        bridge,
        creation: object::link(s, def, class, child, bridge)
            .ok()
            .map(alloc::boxed::Box::new),
        insert,
        key_class,
    })
}
