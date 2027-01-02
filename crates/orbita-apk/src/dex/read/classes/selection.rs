//! D8 may share an abstract, stateless OnItemSelectedListener between
//! several pickers. Validate its complete method set before accepting any
//! child. No code or fields from an arbitrary base may enter the Activity.
use super::*;

pub(in crate::dex::read) struct Base {
    pub host: usize,
    constructor: usize,
    bridge: Option<usize>,
    nothing: usize,
}

impl Base {
    pub(in crate::dex::read) fn target(&self, id: usize) -> Result<Target> {
        let (call, argc) = if self.bridge == Some(id) {
            (Call::ObjectInit, 2)
        } else if id == self.constructor && self.bridge.is_none() {
            (Call::ObjectInit, 1)
        } else if id == self.constructor || id == self.nothing {
            // Private implementation and callback cannot be invoked directly.
            (Call::Initializer, 2)
        } else {
            return Err(Error::Framework);
        };
        Ok(Target { call, is_static: false, argc, returns: false })
    }
}

fn body(unit: &Tables<'_>, code: usize, params: usize, out: usize, words: usize) -> Result<()> {
    let d = &unit.d;
    d.data(code, 4)?;
    if d.u16(code)? != params
        || d.u16(code + 2)? != params
        || d.u16(code + 4)? != out
        || d.u16(code + 6)? != 0
        || d.word(code + 12)? != words
        || d.u16(code + 16 + (words - 1) * 2)? != 0x000e
    {
        return Err(Bad);
    }
    Ok(())
}

fn parse(unit: &Tables<'_>, def: usize, host: usize) -> Result<Base> {
    let d = &unit.d;
    let owner = d.word(def)?;
    if unit.class(d.word(def + 8)?)? != "Ljava/lang/Object;" || d.word(def + 28)? != 0 {
        return Err(Bad);
    }
    let mut pos = d.data(d.word(def + 24)?, 1)?;
    if d.leb(&mut pos)? != 0 || d.leb(&mut pos)? != 0 {
        return Err(Bad);
    }
    let count = d.leb(&mut pos)?;
    if !(1..=2).contains(&count) || d.leb(&mut pos)? != 1 {
        return Err(Bad);
    }
    let mut index = 0usize;
    let mut ctor = None;
    let mut delegation = None;
    for _ in 0..count {
        index = index.checked_add(d.leb(&mut pos)?).ok_or(Bad)?;
        let access = d.leb(&mut pos)?;
        let code = d.leb(&mut pos)?;
        let method = unit.methods.get(index).ok_or(Bad)?;
        if method.class != owner
            || unit.strings[method.name] != "<init>"
            || d.u16(code + 16)? != 0x1070
            || d.u16(code + 20)? != 0
        {
            return Err(Bad);
        }
        let target = d.u16(code + 18)?;
        let sig = &unit.protos[method.signature];
        if sig.descriptor == "()V" && matches!(access, 0x10000..=0x10002 | 0x10004) {
            let base = unit.methods.get(target).ok_or(Bad)?;
            if unit.class(base.class)? != "Ljava/lang/Object;"
                || unit.strings[base.name] != "<init>"
                || unit.protos[base.signature].descriptor != "()V"
                || ctor.replace(index).is_some()
            {
                return Err(Bad);
            }
            body(unit, code, 1, 1, 4)?;
        } else if access == 0x11000 && sig.count == 1 {
            // Java nestmate access bridge. The marker argument must be
            // a null reference, verified at the child constructor call.
            let outer = unit.class(host)?.strip_suffix(';').ok_or(Bad)?;
            if sig.descriptor != format!("({outer}-IA;)V")
                || delegation.replace((index, target)).is_some()
            {
                return Err(Bad);
            }
            body(unit, code, 2, 1, 4)?;
        } else {
            return Err(Bad);
        }
    }
    let constructor = ctor.ok_or(Bad)?;
    if delegation.is_some_and(|(_, called)| called != constructor) {
        return Err(Bad);
    }
    let nothing = d.leb(&mut pos)?;
    let method = unit.methods.get(nothing).ok_or(Bad)?;
    if method.class != owner
        || unit.strings[method.name] != "onNothingSelected"
        || unit.protos[method.signature].descriptor != "(Landroid/widget/AdapterView;)V"
        || !matches!(d.leb(&mut pos)?, 1 | 0x11)
    {
        return Err(Bad);
    }
    body(unit, d.leb(&mut pos)?, 2, 0, 1)?;
    Ok(Base { host, constructor, bridge: delegation.map(|d| d.0), nothing })
}

pub(super) fn read(
    unit: &Tables<'_>,
    hierarchy: &inheritance::Hierarchy<'_>,
) -> Result<BTreeMap<usize, Base>> {
    let d = &unit.d;
    let types = unit.type_names();
    let mut out = BTreeMap::new();
    for def in d.section(96, 32, MAX_CLASSES)? {
        if !matches!(d.word(def + 4)?, 0x400 | 0x401) || d.word(def + 12)? == 0 {
            continue;
        }
        let interfaces = d.data(d.word(def + 12)?, 4)?;
        if d.word(interfaces)? != 1 || unit.class(d.u16(interfaces + 4)?)? != SELECTION {
            continue;
        }
        let owner = d.word(def)?;
        let name = unit.class(owner)?;
        let host = types.iter().position(|outer| {
            (*outer == hierarchy.launcher || hierarchy.declared.contains(*outer))
                && outer.strip_suffix(';').and_then(|s| name.strip_prefix(s))
                    .is_some_and(|s| s.starts_with('$') && s.len() > 2)
        }).ok_or(Bad)?;
        if out.insert(owner, parse(unit, def, host)?).is_some() {
            return Err(Bad);
        }
    }
    Ok(out)
}
