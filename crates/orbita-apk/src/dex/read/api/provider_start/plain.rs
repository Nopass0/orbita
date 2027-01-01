//! Simple inherited ContentProvider entries in manifest order. The signed
//! callback itself decides the boolean. No publication or URI grant.
use super::*;

pub(crate) struct Plain {
    pub file: usize,
    pub ty: usize,
    owner: String,
    pub init: u16,
    pub create: u16,
}

impl Plain {
    pub(crate) fn check_class(&self, class: ClassLocation<'_>) -> Result<()> {
        if class.file != self.file
            || class.type_id != self.ty
            || class.descriptor != self.owner
            || class.parent != PROVIDER
            || class.parent_definition.is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }
}

pub(crate) struct PlainDraft {
    index: usize,
    link: Plain,
    bodies: [Method; 2],
}

impl PlainDraft {
    pub(crate) fn capture(
        bytes: &[u8],
        file: usize,
        ordinal: usize,
        owner: &str,
        index: usize,
    ) -> Result<Self> {
        let d = File(bytes);
        if !(1..=32).contains(&file) || ordinal >= d.word(96)? || !(2..16).contains(&index) {
            return Err(Bad);
        }
        let def = d.word(100)? + 32 * ordinal;
        let mut work = 64 * 1024;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let ty = d.word(def)?;
        let class = next::local_class(&mut symbols, file, def, owner, PROVIDER)?;
        if !class.interfaces.is_empty()
            || class.static_fields != 0
            || class.instance_fields != 0
            || d.word(def + 28)? != 0
            || class.methods.iter().any(|m| m.name == "<clinit>")
            || class.method("attachInfo", ATTACH).is_some()
        {
            return Err(Error::Framework);
        }
        let init = class.method("<init>", "()V").ok_or(Bad)?;
        let create = class.method("onCreate", "()Z").ok_or(Bad)?;
        if !init.direct
            || init.access != 0x10001
            || create.direct
            || !matches!(create.access, 1 | 0x11)
            || init.code_units != 4
            || !(2..=16).contains(&create.code_units)
        {
            return Err(Bad);
        }
        for m in [init, create] {
            isolated(&class, m, m.code_offset.ok_or(Bad)? + 16 + 2 * m.code_units)?;
        }
        let mut scope = Scope::fields(&mut symbols, def, &class)?;
        let constructor = lower::compile(&mut symbols, &mut scope, init)?;
        let callback = lower::compile(&mut symbols, &mut scope, create)?;
        if scope
            .external
            .get(&u16::try_from(d.word(def + 8)?).map_err(|_| Bad)?)
            != Some(&Service::Base)
            || scope.constructors.len() != 1
            || !shape(&constructor, &callback)
        {
            return Err(Bad);
        }
        Ok(Self {
            index,
            link: Plain {
                file,
                ty,
                owner: owner.into(),
                init: init.id,
                create: create.id,
            },
            bodies: [constructor, callback],
        })
    }
}

fn shape(init: &Method, create: &Method) -> bool {
    let Some((Op::Return(Some(dst)), span)) = create.ops.split_last() else {
        return false;
    };
    matches!(&init.ops[..],[Op::Invoke{target:Call::ProviderInit,argc:1,args},Op::Return(None)] if args[0]+1==init.registers)
        && !span.is_empty()
        && span
            .iter()
            .all(|op| matches!(op,Op::Const(reg,_) if *reg+1<create.registers))
        && span
            .iter()
            .rev()
            .find_map(|op| match op {
                Op::Const(reg, value) if reg == dst => Some(*value),
                _ => None,
            })
            .is_some_and(|v| matches!(v, 0 | 1))
}

impl ProviderStart {
    pub(crate) fn finish_plain(
        &mut self,
        mut drafts: Vec<PlainDraft>,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if !self.plain.is_empty()
            || self.process_methods().len() != METHOD_SLOTS
            || self.methods.iter().any(Option::is_none)
            || lookup(PROVIDER).is_some()
        {
            return;
        }
        drafts.sort_unstable_by_key(|d| d.index);
        for draft in drafts {
            if draft.index != self.plain.len() + 2 {
                break;
            }
            let Some((file, ty, flags)) = lookup(&draft.link.owner) else {
                break;
            };
            if usize::from(file) != draft.link.file
                || usize::from(ty) != draft.link.ty
                || !matches!(flags, 1 | 0x11)
            {
                break;
            }
            self.methods.extend(draft.bodies.map(Some));
            self.plain.push(draft.link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn method(registers: u8, ops: Vec<Op>) -> Method {
        Method {
            registers,
            params: 1,
            guard: None,
            pairs: 0,
            ops,
        }
    }

    #[test]
    fn provider_initialization_plain_callback_accepts_both_booleans_without_other_effects() {
        let init = method(
            1,
            vec![
                Op::Invoke {
                    target: Call::ProviderInit,
                    argc: 1,
                    args: [0; 5],
                },
                Op::Return(None),
            ],
        );
        for result in [0, 1] {
            assert!(shape(
                &init,
                &method(2, vec![Op::Const(0, result), Op::Return(Some(0))])
            ));
        }
        for words in [
            vec![Op::Const(0, 2), Op::Return(Some(0))],
            vec![Op::Const(1, 1), Op::Return(Some(1))],
            vec![Op::Const(0, 1), Op::Return(Some(1))],
            vec![Op::Const(0, 1), Op::Const(0, 2), Op::Return(Some(0))],
            vec![Op::Const(0, 1), Op::Return(None)],
            vec![Op::Const(0, 1), Op::Return(Some(0)), Op::Return(Some(0))],
        ] {
            assert!(!shape(&init, &method(2, words)));
        }
    }
}
