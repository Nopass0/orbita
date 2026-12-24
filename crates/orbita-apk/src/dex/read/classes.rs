//! Resolve all DEX declarations without class loading or a system class path.
//! Helpers may expose static methods and encoded integral constants only.
use super::*;
use alloc::collections::BTreeSet;

pub(super) const MAX_CLASSES: usize = 32;

pub(super) struct Symbols {
    pub owner: usize,
    pub fields: Vec<Field>,
    pub bodies: BTreeMap<usize, Body>,
    pub click: bool,
    pub change: bool,
    pub long_click: bool,
}

fn integer(d: &File<'_>, at: &mut usize) -> Result<i32> {
    // encoded_value, VALUE_INT. Its smallest signed encoding may be just
    // one byte. Sign extend only after consuming the declared payload.
    let tag = d.at(*at, 1)?[0];
    *at += 1;
    let n = usize::from(tag >> 5) + 1;
    if tag & 31 != 4 || n > 4 {
        return Err(Error::Version);
    }
    let mut bytes = [0; 4];
    bytes[..n].copy_from_slice(d.at(*at, n)?);
    *at += n;
    let shift = (4 - n) * 8;
    Ok(i32::from_le_bytes(bytes) << shift >> shift)
}

struct Member<'a> {
    class: usize,
    ty: &'a str,
    kind: Option<Field>,
}

fn builtin(owner: &str, name: &str, ty: &str) -> Option<Field> {
    // No Android platform is installed. Zero never claims a supported
    // Android API level, and no hardware or host identifier is exposed.
    match (owner, name, ty) {
        ("Landroid/os/Build$VERSION;", "SDK_INT", "I") => Some(Field::Static(0)),
        ("Landroid/os/Build$VERSION;", "RELEASE", STRING) => Some(Field::Label("Orbita")),
        ("Landroid/os/Build;", "SERIAL" | "UNKNOWN", STRING) => Some(Field::Label("unknown")),
        _ => None,
    }
}

pub(super) fn read(
    d: &File<'_>,
    launcher: &str,
    strings: &[String],
    types: &[&str],
    methods: &[Ref],
) -> Result<Symbols> {
    let string = |i: usize| strings.get(i).map(String::as_str).ok_or(Bad);
    let class = |i: usize| types.get(i).copied().ok_or(Bad);
    let activity = format!("L{};", launcher.replace('.', "/"));
    let package = activity.rsplit_once('/').map_or("", |(p, _)| p);
    let mut owners = BTreeSet::new();
    let mut symbols = Symbols {
        owner: usize::MAX,
        fields: Vec::new(),
        bodies: BTreeMap::new(),
        click: false,
        change: false,
        long_click: false,
    };
    let mut fields = Vec::new();
    for at in d.section(80, 8, 128)? {
        let owner = d.u16(at)?;
        let ty = class(d.u16(at + 2)?)?;
        let name = string(d.word(at + 4)?)?;
        fields.push(Member {
            class: owner,
            ty,
            kind: builtin(class(owner)?, name, ty),
        });
    }
    for def in d.section(96, 32, MAX_CLASSES)? {
        let owner = d.word(def)?;
        let name = class(owner)?;
        let parent = class(d.word(def + 8)?)?;
        let main = name == activity;
        if !owners.insert(name) || d.word(def + 4)? & 0x600 != 0 {
            return Err(Bad);
        }
        if main {
            if parent != ACTIVITY {
                return Err(Error::Framework);
            }
            symbols.owner = owner;
        } else if parent != "Ljava/lang/Object;"
            || package.is_empty()
            || name.rsplit_once('/').map(|(p, _)| p) != Some(package)
            || !name.ends_with(';')
            || name.starts_with("Landroid/")
            || name.starts_with("Ljava/")
        {
            return Err(Error::Framework);
        }
        let interfaces = d.word(def + 12)?;
        if interfaces != 0 {
            d.data(interfaces, 4)?;
            let count = d.word(interfaces)?;
            if !main || !(1..=3).contains(&count) {
                return Err(Error::Framework);
            }
            for i in 0..count {
                match class(d.u16(interfaces + 4 + 2 * i)?)? {
                    LISTENER if !symbols.click => symbols.click = true,
                    CHECKED_LISTENER if !symbols.change => symbols.change = true,
                    LONG_LISTENER if !symbols.long_click => symbols.long_click = true,
                    _ => return Err(Error::Framework),
                }
            }
        }
        let mut at = d.word(def + 24)?;
        if at == 0 && !main && d.word(def + 28)? == 0 {
            continue;
        }
        d.data(at, 1)?;
        let (statics, instances, direct, virtuals) = (
            d.leb(&mut at)?,
            d.leb(&mut at)?,
            d.leb(&mut at)?,
            d.leb(&mut at)?,
        );
        if statics > fields.len()
            || instances > fields.len()
            || direct > 128
            || virtuals > 128
            || (!main && (instances != 0 || virtuals != 0))
        {
            return Err(Error::Version);
        }
        let mut values = d.word(def + 28)?;
        let supplied = if values == 0 {
            0
        } else {
            d.data(values, 1)?;
            d.leb(&mut values)?
        };
        if supplied > statics {
            return Err(Bad);
        }
        for (is_static, count) in [(true, statics), (false, instances)] {
            let mut key = 0usize;
            for i in 0..count {
                key = key.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let member = fields.get_mut(key).ok_or(Bad)?;
                if member.class != owner || member.kind.is_some() || (access & 8 != 0) != is_static
                {
                    return Err(Bad);
                }
                let kind = match (is_static, member.ty) {
                    (true, "I") => Field::Static(if i < supplied {
                        integer(d, &mut values)?
                    } else {
                        0
                    }),
                    (false, "I" | "Z") => Field::Int,
                    (
                        false,
                        TEXT | BUTTON | EDIT | CHECKBOX | SWITCH | COMPOUND | LAYOUT | SCROLL
                        | VIEW,
                    ) => Field::View,
                    (false, STRING | CHAR_SEQUENCE) => Field::String,
                    _ => return Err(Error::Framework),
                };
                member.kind = Some(kind);
            }
        }
        for count in [direct, virtuals] {
            let mut index = 0usize;
            for _ in 0..count {
                index = index.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let code = d.leb(&mut at)?;
                let method = methods.get(index).ok_or(Bad)?;
                if method.class != owner
                    || access & 0x520 != 0
                    || code == 0
                    || (!main && access & 8 == 0 && string(method.name)? != "<init>")
                {
                    return Err(Error::Framework);
                }
                d.data(code, 4)?;
                if symbols
                    .bodies
                    .insert(index, Body { code, access })
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
    }
    if symbols.owner == usize::MAX {
        return Err(Error::Launcher);
    }
    symbols.fields = fields
        .into_iter()
        .map(|m| m.kind.ok_or(Error::Framework))
        .collect::<Result<_>>()?;
    Ok(symbols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_integral_fields_use_checked_lengths_and_signed_widths() {
        for (bytes, n) in [
            (&[4, 255][..], -1),
            (&[36, 20, 128][..], -32748),
            (&[68, 3, 1, 1][..], 65795),
            (&[100, 2, 0, 5, 127][..], 0x7f050002),
        ] {
            let mut p = 0;
            assert_eq!(integer(&File(bytes), &mut p).unwrap(), n);
            assert_eq!(p, bytes.len());
            for size in 0..bytes.len() {
                assert!(integer(&File(&bytes[..size]), &mut 0).is_err());
            }
        }
        assert!(integer(&File(&[132, 0, 0, 0, 0, 0]), &mut 0).is_err());
        assert!(integer(&File(&[23, 0]), &mut 0).is_err());
    }
}
