//! R8 may move the listener and its enclosing class into different packages.
//! A field descriptor alone cannot establish a relationship. Require a
//! concrete public declaration in this DEX, a matching constructor and the
//! exact callback. The executable path still verifies every constructor op.
use super::*;
use Error::Framework as Unsupported;

#[derive(Debug, PartialEq)]
pub(in crate::dex::read) enum Owner {
    Activity(usize),
    Fragment(usize),
    PreferenceFragment(usize),
}

impl Owner {
    pub(super) fn activity(self) -> Result<usize> {
        match self {
            Self::Activity(id) => Ok(id),
            // A fragment is never a substitute for an Activity receiver.
            _ => Err(Unsupported),
        }
    }
}

pub(in crate::dex::read) fn read(unit: &Tables<'_>, def: usize) -> Result<Owner> {
    let d = &unit.d;
    let id = d.word(def)?;
    let name = unit.class(id)?;
    if !inheritance::valid_base(name)
        || !matches!(d.word(def + 4)?, 0x11 | 0x1011)
        || unit.class(d.word(def + 8)?)? != "Ljava/lang/Object;"
        || d.word(def + 28)? != 0
        || d.word(def + 12)? == 0
        || d.word(def + 24)? == 0
    {
        return Err(Unsupported);
    }
    let interfaces = d.data(d.word(def + 12)?, 4)?;
    let mut at = d.data(d.word(def + 24)?, 1)?;
    if d.word(interfaces)? != 1 || d.leb(&mut at)? != 0 {
        return Err(Unsupported);
    }
    let interface = unit.class(d.u16(interfaces + 4)?)?;
    let count = d.leb(&mut at)?;
    if !(1..=2).contains(&count) || d.leb(&mut at)? != 1 || d.leb(&mut at)? != 1 {
        return Err(Unsupported);
    }
    // Exactly one owner, optionally one integer discriminator.
    let mut owner = None;
    let mut index = 0usize;
    for i in 0..count {
        let delta = d.leb(&mut at)?;
        index = index.checked_add(delta).ok_or(Bad)?;
        let field = d.section(80, 8, MAX_FIELDS)?.nth(index).ok_or(Bad)?;
        let ty = d.u16(field + 2)?;
        if (i != 0 && delta == 0)
            || d.u16(field)? != id
            || !matches!(d.leb(&mut at)?, 0x11 | 0x1011)
            || (unit.class(ty)? != "I" && owner.replace(ty).is_some())
        {
            return Err(Unsupported);
        }
    }
    let owner = owner.ok_or(Unsupported)?;
    let host = unit.class(owner)?;
    if host == name || !inheritance::valid_base(host) {
        return Err(Unsupported);
    }
    let mut parent = None;
    for row in d.section(96, 32, MAX_CLASSES)? {
        if d.word(row)? == owner {
            if parent.is_some() || !matches!(d.word(row + 4)?, 1 | 0x11) {
                return Err(Unsupported);
            }
            parent = Some(unit.class(d.word(row + 8)?)?);
        }
    }
    let (binding, callback, proto) = match (interface, parent.ok_or(Unsupported)?) {
        (LISTENER, ACTIVITY | LIST_ACTIVITY) => (Owner::Activity(owner), "onClick", ONE_VIEW),
        (LISTENER, "Landroid/app/Fragment;") => (Owner::Fragment(owner), "onClick", ONE_VIEW),
        (
            "Landroid/preference/Preference$OnPreferenceClickListener;",
            "Landroid/preference/PreferenceFragment;",
        ) => (
            Owner::PreferenceFragment(owner),
            "onPreferenceClick",
            "(Landroid/preference/Preference;)Z",
        ),
        _ => return Err(Unsupported),
    };
    let init = format!("({host}{})V", if count == 2 { "I" } else { "" });
    for (name, descriptor, constructor) in
        [("<init>", init.as_str(), true), (callback, proto, false)]
    {
        let method = unit.methods.get(d.leb(&mut at)?).ok_or(Bad)?;
        let access = d.leb(&mut at)?;
        if method.class != id
            || unit.strings[method.name] != name
            || unit.protos[method.signature].descriptor != descriptor
            || !matches!(
                (constructor, access),
                (true, 0x10001 | 0x11001) | (false, 1 | 0x11)
            )
        {
            return Err(Unsupported);
        }
        d.data(d.leb(&mut at)?, 4)?;
    }
    Ok(binding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relocated_listener_rejects_reserved_names_missing_owners_and_mutable_fields() {
        // Only exercise decoded metadata of the disposable SDK fixture.
        let dex = crate::Archive::open(include_bytes!("../../../../tests/capture/Capture.apk"))
            .unwrap()
            .extract("classes.dex", 65_536)
            .unwrap()
            .unwrap();
        let mut unit = Tables::read(&dex, &mut link::Budget::default()).unwrap();
        let d = &unit.d;
        let mut defs = d.section(96, 32, MAX_CLASSES).unwrap();
        let def = defs.next().unwrap();
        let host = defs.next().unwrap();
        let id = d.word(def).unwrap();
        let owner = d.word(host).unwrap();
        assert_eq!(unit.class(id).unwrap(), "Lactions/Open;");
        assert_eq!(read(&unit, def).unwrap(), Owner::Activity(owner));
        let data = d.word(def + 24).unwrap();
        assert_eq!(d.at(data, 6).unwrap(), [0, 1, 1, 1, 0, 0x11]);
        let field = d.word(84).unwrap();
        for (offset, value) in [
            (def + 4, 1),          // non-final listener
            (host + 4, 0x10),      // package-private Activity
            (host, id as u8),      // declaration missing
            (field + 2, id as u8), // self capture
            (data + 5, 1),         // writable
            (data + 5, 0x12),      // private
        ] {
            let mut bytes = dex.clone();
            bytes[offset] = value;
            let mut copy = Tables::read(&dex, &mut link::Budget::default()).unwrap();
            copy.d = File(&bytes);
            assert_eq!(read(&copy, def), Err(Unsupported));
        }
        for name in [
            "Landroid/actions/Open;",
            "Ljava/Open;",
            "Ljavax/Open;",
            "Ldalvik/Open;",
            "Lbad//Open;",
        ] {
            unit.strings[unit.types[id]] = name.into();
            assert_eq!(read(&unit, def), Err(Unsupported));
        }
        unit.strings[unit.types[id]] = "Lactions/Open;".into();
        let sig = unit.methods[0].signature;
        unit.protos[sig].descriptor = "(Ljava/lang/Object;)V".into();
        assert_eq!(read(&unit, def), Err(Unsupported));
    }

    #[test]
    fn relocated_callback_never_acquires_private_helpers_or_activity_aliases() {
        let owner = "Ldev/orbita/capture/CaptureActivity;";
        for (name, call, opcode) in [
            (owner, Call::Local(0), 0x6e),
            (owner, Call::SetTitle, 0x6e),
            (ACTIVITY, Call::Local(0), 0x6e),
            (BUTTON, Call::SetText, 0x70),
            (ACTIVITY, Call::GetClassLoader, 0x6e),
            (BUTTON, Call::ObjectInit, 0x70),
        ] {
            assert!(!listeners::public_ui(name, call, opcode));
        }
    }
}
