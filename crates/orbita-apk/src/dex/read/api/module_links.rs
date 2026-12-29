//! Resolve only initial Activity constructor calls and onCreate references.
//! Method table membership alone cannot authorize an invocation.
use super::*;
use alloc::collections::BTreeSet;

pub(super) fn select(file: usize, index: &DexIndex<'_>, entries: &mut [ModuleClass]) -> Result<()> {
    let d = File(&index.parts[0]);
    let mut work = 8 * NAME_BYTES;
    let mut symbols = Symbols::checked(&d, &mut work)?;
    // Reject a second local type number spelling any selected class or
    // its parent, even if only the first number appears in method_ids.
    let mut parents = BTreeSet::new();
    {
        let mut names = BTreeMap::new();
        for e in entries.iter().filter(|e| e.file == file) {
            for (name, id) in [
                (e.owner.as_str(), e.type_id),
                (e.parent.as_str(), e.parent_type),
            ] {
                if names.insert(name, id).is_some_and(|old| old != id) {
                    return Err(Bad);
                }
            }
            if e.role == "Activity" || (e.role == "Provider" && e.parent == PROVIDER) {
                parents.insert(e.parent_type);
            }
        }
        for id in 0..symbols.types.count {
            let name = symbols.ty(id)?;
            if names.get(name.as_str()).is_some_and(|&known| known != id) {
                return Err(Bad);
            }
        }
    }
    let mut init = BTreeMap::new();
    let mut create = BTreeMap::new();
    for id in 0..symbols.methods.count {
        let row = symbols.methods.at(id)?;
        let class = d.u16(row)?;
        if !parents.contains(&class) {
            continue;
        }
        let (name, proto) = symbols.signature(row)?;
        let table = match (name.as_str(), proto.descriptor.as_str()) {
            ("<init>", "()V") => &mut init,
            ("onCreate", BUNDLE) => &mut create,
            _ => continue,
        };
        if table.insert(class, id).is_some() {
            return Err(Bad);
        }
    }
    for e in entries.iter_mut().filter(|e| e.file == file) {
        let class = index.class(&e.owner)?.ok_or(Bad)?;
        let def = index.find(&e.owner).ok_or(Bad)?.offset(&d)?;
        if class.access != e.access
            || class.parent.as_deref() != Some(e.parent.as_str())
            || d.word(def)? != e.type_id
            || d.word(def + 8)? != e.parent_type
        {
            return Err(Bad);
        }
        if e.role == "Activity" {
            let constructor = constructors::constructor(&class, "()V")?;
            let at = constructor.code_offset.ok_or(Bad)?;
            let registers = d.u16(at)?;
            if !(1..=MAX_REGISTERS).contains(&registers)
                || d.u16(at + 2)? != 1
                || d.u16(at + 4)? == 0
                || constructor.code_units < 4
            {
                return Err(Bad);
            }
            constructors::check_super(&mut symbols, at, registers, &e.parent)?;
            let reference = d.u16(at + 18)?;
            if init.get(&e.parent_type) != Some(&reference) {
                return Err(Bad);
            }
            e.super_call = Some(reference);
            e.super_create = create.get(&e.parent_type).copied();
        }
        if e.role == "Provider" {
            e.provider = body::check(
                &mut symbols,
                &class,
                e,
                def,
                init.get(&e.parent_type).copied(),
            )?;
        }
        for m in class.methods {
            if signed::selected(e.role, &m) {
                e.methods.push(m)
            }
        }
    }
    Ok(())
}

fn declared<'a>(e: &'a ModuleClass, name: &str, signature: &str) -> Option<&'a DexMethod> {
    e.methods
        .iter()
        .find(|m| m.name == name && m.signature == signature)
}

pub(super) fn resolve(counts: &[Counts], entries: &[ModuleClass]) -> Result<Vec<ModuleLink>> {
    let mut methods = registry::Registry::default();
    let mut modules = Vec::new();
    let mut first = 0;
    for c in counts {
        modules.push((methods.module(c.types, c.methods)?, first));
        first += c.methods;
    }
    let chain: Vec<_> = entries.iter().filter(|e| e.role == "Activity").collect();
    for (depth, &e) in chain.iter().enumerate() {
        let (module, _) = *modules.get(e.file.checked_sub(1).ok_or(Bad)?).ok_or(Bad)?;
        let ctor = declared(e, "<init>", "()V").ok_or(Error::Framework)?;
        if depth == 0 && ctor.access & 7 != 1 {
            return Err(Error::Framework);
        }
        for (name, sig) in [("<init>", "()V"), ("onCreate", BUNDLE)] {
            let Some(m) = declared(e, name, sig) else {
                continue;
            };
            if m.direct != (name == "<init>") || m.access & 0x50a != 0 || m.code_offset.is_none() {
                return Err(Error::Framework);
            }
            methods.declare(
                module,
                e.type_id,
                usize::from(m.id),
                (&e.owner, name, sig),
                registry::Kind::Base,
            )?;
        }
    }
    let mut links = Vec::new();
    for (n, &(module, first)) in modules.iter().enumerate() {
        let mut imports = methods.imports(module, first, counts[n].types, counts[n].methods)?;
        for (depth, &e) in chain
            .iter()
            .enumerate()
            .filter(|(_, e)| e.file == module.file)
        {
            let Some(parent) = chain.get(depth + 1) else {
                if !matches!(e.parent.as_str(), ACTIVITY | LIST_ACTIVITY) {
                    return Err(Error::Framework);
                }
                continue;
            };
            if parent.owner != e.parent
                || (e.file == parent.file && parent.type_id != e.parent_type)
            {
                return Err(Bad);
            }
            for (reference, name, signature) in [
                (e.super_call.ok_or(Bad)?, "<init>", "()V"),
                (e.super_create.unwrap_or(usize::MAX), "onCreate", BUNDLE),
            ] {
                if reference == usize::MAX {
                    continue;
                }
                let mut target = *parent;
                if name == "onCreate" {
                    let Some(&ancestor) = chain[depth + 1..]
                        .iter()
                        .find(|c| declared(c, name, signature).is_some())
                    else {
                        continue;
                    }; // May be an Android method, never an APK target.
                    target = ancestor;
                }
                let m = declared(target, name, signature).ok_or(Error::Framework)?;
                if !constructors::accessible(&target.owner, &e.owner, m.access, true) {
                    return Err(Error::Framework);
                }
                let key = (target.owner.as_str(), name, signature);
                let direct = parent.owner == target.owner;
                let definition = if direct && target.file != e.file {
                    imports.resolve(e.parent_type, reference, key)?
                } else {
                    // An inherited method_id names the immediate parent.
                    // Never associate that parent's type ID with its ancestor.
                    methods.get(key)
                }
                .ok_or(Bad)?;
                let site = definition.site;
                if definition.kind != registry::Kind::Base
                    || site.file != target.file
                    || site.class != target.type_id
                    || site.method != usize::from(m.id)
                    || (direct && e.file == site.file && reference != usize::from(m.id))
                {
                    return Err(Bad);
                }
                if e.file != site.file {
                    links.push(ModuleLink {
                        source: e.file,
                        reference,
                        requested: e.parent.clone(),
                        name,
                        signature,
                        target: site.file,
                        owner: target.owner.clone(),
                        method: site.method,
                        offset: m.code_offset.ok_or(Bad)?,
                    });
                }
            }
        }
    }
    Ok(links)
}
