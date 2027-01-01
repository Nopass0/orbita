//! Link direct implementations of an application-owned interface. Loading
//! can initialize constant fields but must never bypass executable `<clinit>`.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Constant {
    Long(i64),
    Text(String),
}
pub(crate) struct Candidate {
    pub constructor: Option<u16>,
    pub name: String,
    pub descriptor: String,
    pub ty: usize,
    pub implements: bool,
    pub fields: BTreeMap<u16, Constant>,
}
type Owners = Vec<(String, u16, usize)>;

fn register(owners: &mut Owners, d: &File<'_>, def: usize, class: &DexClass) -> Result<()> {
    if owners.iter().any(|(name, _, _)| name == &class.descriptor) {
        return Err(Bad);
    }
    owners.push((
        class.descriptor.clone(),
        u16::try_from(d.word(def)?).map_err(|_| Bad)?,
        class.access,
    ));
    Ok(())
}

pub(super) fn resource(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    field: u16,
    locate: &impl Fn(&str) -> Option<usize>,
    owners: &mut Owners,
) -> Result<(String, u32)> {
    let d = symbols.d;
    let row = Table::read(d, 80, 8)?.at(usize::from(field))?;
    let owner = symbols.ty(d.u16(row)?)?;
    let key = symbols.symbol(d.word(row + 4)?)?;
    let (def, class) = local(symbols, d, file, &owner, OBJECT, locate)?;
    if symbols.ty(d.u16(row + 2)?)? != "I"
        || class.static_fields != 1
        || class.instance_fields != 0
        || class.methods.iter().any(|m| m.name == "<clinit>")
    {
        return Err(Error::Framework);
    }
    let mut at = d.word(def + 24)?;
    let mut values = d.word(def + 28)?;
    if values == 0 || at == 0 || d.leb(&mut at)? != 1 || d.leb(&mut at)? != 0 {
        return Err(Bad);
    }
    d.data(values, 1)?;
    d.leb(&mut at)?;
    d.leb(&mut at)?;
    if next_id(d, &mut at, 0, 0)? != usize::from(field)
        || d.leb(&mut at)? != 0x19
        || d.leb(&mut values)? != 1
    {
        return Err(Bad);
    }
    let Cell::Int(id) = early::encoded_value(d, &mut values, "I")? else {
        return Err(Bad);
    };
    if id <= 0 || !valid_identifier(&key) {
        return Err(Bad);
    }
    register(owners, d, def, &class)?;
    Ok((key, id as u32))
}

pub(super) fn interface(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    ty: u16,
    locate: &impl Fn(&str) -> Option<usize>,
    owners: &mut Owners,
) -> Result<DexClass> {
    let d = symbols.d;
    let descriptor = symbols.ty(usize::from(ty))?;
    let ordinal = locate(&descriptor).ok_or(Bad)?;
    if ordinal >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * ordinal;
    let access = d.word(def + 4)?;
    let parent = symbols.parent(def, &descriptor)?;
    if d.word(def)? != usize::from(ty)
        || access != 0x601
        || parent.as_deref() != Some(OBJECT)
        || d.word(def + 28)? != 0
    {
        return Err(Error::Framework);
    }
    let mut class = DexClass {
        file,
        descriptor,
        parent,
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    symbols.members(def, &mut class)?;
    if !class.interfaces.is_empty()
        || class.static_fields + class.instance_fields != 0
        || class.methods.iter().any(|m| {
            m.direct || m.access != 0x401 || m.code_offset.is_some() || !valid_identifier(&m.name)
        })
    {
        return Err(Error::Framework);
    }
    register(owners, d, def, &class)?;
    Ok(class)
}

pub(super) fn signed_long(d: &File<'_>, at: &mut usize) -> Result<i64> {
    let h = d.at(*at, 1)?[0];
    let bytes = usize::from(h >> 5) + 1;
    if h & 31 != 6 {
        return Err(Bad);
    }
    let mut raw = [0; 8];
    raw[..bytes].copy_from_slice(d.at(*at + 1, bytes)?);
    *at += bytes + 1;
    let shift = (8 - bytes) * 8;
    Ok((i64::from_le_bytes(raw) << shift) >> shift)
}

fn constants(
    symbols: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
) -> Result<BTreeMap<u16, Constant>> {
    let d = symbols.d;
    let mut out = BTreeMap::new();
    let mut at = d.word(def + 24)?;
    let mut encoded = d.word(def + 28)?;
    if class.static_fields == 0 && encoded == 0 {
        return Ok(out);
    }
    if at == 0 || encoded == 0 || class.static_fields > MAX_FIELDS {
        return Err(Error::Framework);
    }
    d.data(encoded, 1)?;
    if d.leb(&mut encoded)? != class.static_fields || d.leb(&mut at)? != class.static_fields {
        return Err(Bad);
    }
    for _ in 0..3 {
        d.leb(&mut at)?;
    }
    let table = Table::read(d, 80, 8)?;
    let mut field = 0;
    for i in 0..class.static_fields {
        field = next_id(d, &mut at, field, i)?;
        let row = table.at(field)?;
        if !matches!(d.leb(&mut at)?, 0x18 | 0x19 | 0x1a | 0x1c) || d.u16(row)? != d.word(def)? {
            return Err(Error::Framework);
        }
        let value = match symbols.ty(d.u16(row + 2)?)?.as_str() {
            "J" => Constant::Long(signed_long(d, &mut encoded)?),
            STRING => {
                let text = symbols.symbol(Scope::encoded_string(d, &mut encoded)? as usize)?;
                if text.len() > 256 {
                    return Err(Error::Limit);
                }
                Constant::Text(text)
            }
            _ => return Err(Error::Framework),
        };
        if out
            .insert(u16::try_from(field).map_err(|_| Bad)?, value)
            .is_some()
        {
            return Err(Bad);
        }
    }
    Ok(out)
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    file: usize,
    name: &str,
    interface: &DexClass,
    locate: &impl Fn(&str) -> Option<usize>,
    owners: &mut Owners,
) -> Result<(Candidate, DexClass)> {
    if !inheritance::app_namespace(name, '.') || !name.split('.').all(valid_identifier) {
        return Err(Bad);
    }
    let descriptor = alloc::format!("L{};", name.replace('.', "/"));
    let d = symbols.d;
    let ordinal = locate(&descriptor).ok_or(Bad)?;
    if ordinal >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * ordinal;
    let class = next::local_class(symbols, file, def, &descriptor, OBJECT)?;
    if class.methods.iter().any(|m| m.name == "<clinit>") || class.instance_fields != 0 {
        return Err(Error::Framework);
    }
    let implements = match &class.interfaces[..] {
        [] => false,
        [only] if only == &interface.descriptor => {
            for method in &interface.methods {
                let implementation = class.method(&method.name, &method.signature).ok_or(Bad)?;
                if implementation.direct
                    || !matches!(implementation.access, 1 | 0x11 | 0x1041 | 0x1051)
                    || implementation.code_offset.is_none()
                {
                    return Err(Error::Framework);
                }
            }
            true
        }
        _ => return Err(Error::Framework),
    };
    register(owners, d, def, &class)?;
    let constructor = class
        .method("<init>", "()V")
        .filter(|m| m.access == 0x10001 && m.direct && m.code_offset.is_some() && m.code_units > 0)
        .map(|m| m.id);
    Ok((
        Candidate {
            constructor,
            name: name.into(),
            descriptor,
            ty: d.word(def)?,
            implements,
            fields: constants(symbols, def, &class)?,
        },
        class,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_encoded_longs_preserve_sign_and_reject_wrong_kinds() {
        for (bytes, expected) in [
            (&[0x26, 0xf4, 1][..], Ok(500)),
            (&[6, 0x80], Ok(-128)),
            (&[0x26, 1, 0xff], Ok(-255)),
            (&[0xe6, 1, 2, 3, 4, 5, 6, 7, 8], Ok(0x0807060504030201)),
            (&[0x04, 1], Err(Bad)),
            (&[0x26, 1], Err(Bad)),
        ] {
            let mut at = 0;
            assert_eq!(signed_long(&File(bytes), &mut at), expected);
            if expected.is_ok() {
                assert_eq!(at, bytes.len());
            }
        }
    }
}
