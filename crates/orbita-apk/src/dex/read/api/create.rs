//! Closed Application.onCreate linking. The package catalog keeps the
//! declaration even when a provider or a missing service prevents entry.
//! No prefix or exceptional path can become a standalone native method.
use super::*;
#[cfg(feature = "stream-launch")]
#[path = "create_inherited.rs"]
mod inherited;
#[cfg(feature = "stream-launch")]
pub(crate) use inherited::Inherited;
#[cfg(all(test, feature = "stream-launch", any(unix, windows)))]
pub(super) use inherited::tests::check as check_inherited;

pub(crate) struct Lifecycle {
    pub providers: Vec<String>,
    pub callback: Option<Declaration>,
}

pub(crate) struct Declaration {
    pub id: usize,
    pub owner: String,
    pub owner_type: usize,
    pub linked: bool,
    #[cfg(feature = "stream-launch")]
    pub inherited: Option<alloc::boxed::Box<inherited::Inherited>>,
}

#[cfg(feature = "stream-launch")]
impl Bootstrap {
    // A complete inherited callback may follow the final declared
    // provider. A caller must also verify all returns before entering it.
    pub(crate) fn inherited_target(&self, providers: &ProviderStart) -> Result<Option<&Inherited>> {
        let Some(discovery) = &providers.discovery else {
            return Ok(None);
        };
        let lifecycle = self
            .attach
            .as_ref()
            .and_then(|a| a.lifecycle.as_ref())
            .ok_or(Bad)?;
        if discovery.index.checked_add(1) != Some(lifecycle.providers.len()) {
            return Ok(None);
        }
        let Some(callback) = &lifecycle.callback else {
            return Ok(None);
        };
        let Some(body) = &callback.inherited else {
            return Ok(None);
        };
        if callback.linked || self.bindings.iter().any(|m| m.id == callback.id) {
            return Err(Bad);
        }
        let loader = self.loader()?;
        loader.primary_class(&callback.owner, callback.owner_type)?;
        body.validate(callback.id, loader)?;
        Ok(Some(body))
    }
}
pub(super) fn link(
    plan: &mut Bootstrap,
    chain: &[&StartupClass],
    providers: Vec<String>,
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    remaining: usize,
) -> Result<()> {
    let mut callback = None;
    // Resolve the first virtual declaration on the authenticated chain.
    // Never fall through a declaration to an easier parent implementation.
    for class in chain {
        let Some(method) = class
            .methods
            .iter()
            .find(|m| m.name == "onCreate" && m.signature == "()V")
        else {
            continue;
        };
        let id = usize::from(method.id);
        let row = unit.methods.get(id).ok_or(Bad)?;
        if unit.class(row.class)? != class.owner
            || unit.strings[row.name] != method.name
            || unit.protos[row.signature].descriptor != method.signature
            || plan.bindings.iter().any(|b| b.id == id)
        {
            return Err(Bad);
        }
        let mut target = Declaration {
            id,
            owner: class.owner.clone(),
            owner_type: row.class,
            linked: false,
            #[cfg(feature = "stream-launch")]
            inherited: None,
        };
        // Retain the whole verified body separately from callable methods.
        // An unresolved native import must never become an entry site.
        #[cfg(feature = "stream-launch")]
        if !providers.is_empty() && chain.len() > 1 && class.parent.as_deref() == Some(APPLICATION)
        {
            target.inherited = inherited::Inherited::link(
                index,
                unit,
                chain,
                &class.owner,
                method,
                &plan.bindings,
            )
            .ok()
            .map(alloc::boxed::Box::new);
        }
        // A callback cannot be admitted when manifest startup work is
        // pending. Keep the same set of callable methods on that route.
        if providers.is_empty()
            && chain.len() == 1
            && class.parent.as_deref() == Some(APPLICATION)
            && !method.direct
            && matches!(method.access, 1 | 0x11)
            && method.code_units <= remaining.min(32)
            && let Some(at) = method.code_offset
            && let Some(body) = compile(index, unit, &target, at, method.code_units)?
        {
            let end = at + 16 + method.code_units * 2;
            if plan.bindings.iter().any(|b| at < b.end && b.offset < end) {
                return Err(Bad);
            }
            target.linked = true;
            plan.bindings.push(Binding {
                id,
                owner_type: row.class,
                owner: class.owner.clone(),
                name: method.name.clone(),
                offset: at,
                units: method.code_units,
                end,
            });
            plan.methods.push(Some(body));
        }
        callback = Some(target);
        break;
    }
    let attach = plan.attach.as_mut().ok_or(Bad)?;
    attach.lifecycle = Some(Lifecycle {
        providers,
        callback,
    });
    Ok(())
}

fn compile(
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    callback: &Declaration,
    at: usize,
    len: usize,
) -> Result<Option<Method>> {
    let d = &unit.d;
    let registers = d.u16(at)?;
    let params = d.u16(at + 2)?;
    let outs = d.u16(at + 4)?;
    if !(1..=MAX_REGISTERS).contains(&registers)
        || params != 1
        || outs != 1
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != len
        || len < 4
    {
        return Ok(None);
    }
    let class = index.class(&callback.owner)?.ok_or(Bad)?;
    for (name, proto) in [
        ("getApplicationContext", "()Landroid/content/Context;"),
        ("getClassLoader", "()Ljava/lang/ClassLoader;"),
        ("getClass", "()Ljava/lang/Class;"),
    ] {
        if class.method(name, proto).is_some() {
            return Ok(None);
        }
    }

    // Resolve only the authenticated imports reached by this bounded,
    // straight-line body. Every instruction is also decoded by the normal
    // compiler and checked by the Application lifecycle verifier below.
    let mut targets = StartupTargets::new(unit.methods.len())?;
    let mut budget = TEXT;
    let mut symbols = Symbols::checked(d, &mut budget)?;
    let words = d.at(at + 16, len * 2)?;
    let code = File(words);
    let mut pc = 0;
    while pc < len {
        let word = code.u16(pc * 2)?;
        if word == 0x000e && pc + 1 == len {
            break;
        }
        if pc > 0 && word & 0xff == 0x0c {
            pc += 1;
            continue;
        }
        if (pc == 0 && !matches!(word, 0x106f | 0x0175))
            || (pc != 0 && !matches!(word, 0x106e | 0x0174))
            || pc + 3 >= len
        {
            return Ok(None);
        }
        let id = code.u16(pc * 2 + 2)?;
        let receiver = code.u16(pc * 2 + 4)?;
        if receiver >= registers || (word >> 12 == 1 && receiver > 15) || id == callback.id {
            return Err(Bad);
        }
        let imported = unit.methods.get(id).ok_or(Bad)?;
        let owner = unit.class(imported.class)?;
        let (name, proto) = symbols.signature(symbols.methods.at(id)?)?;
        let own = owner == callback.owner;
        if !own
            && !matches!(
                owner,
                APPLICATION | CONTEXT | "Landroid/content/ContextWrapper;" | "Ljava/lang/Object;"
            )
        {
            return Ok(None);
        }
        let Ok(target) = Target::framework(owner, own, &name, &proto) else {
            return Ok(None);
        };
        if target.argc != 1
            || target.is_static
            || !matches!(
                (pc == 0, target.call),
                (true, Call::AppCreate)
                    | (
                        false,
                        Call::ApplicationContext | Call::GetClass | Call::GetClassLoader
                    )
            )
        {
            return Ok(None);
        }
        if targets.get(id)?.call == Call::Initializer {
            targets.bind(id, target)?;
        }
        pc += 3;
    }
    if pc + 1 != len {
        return Ok(None);
    }
    let ops = decode(
        unit,
        &callback.owner,
        &unit.type_names(),
        &targets,
        callback.id,
        words,
        (registers, outs),
    )?;
    application::checked_creation(callback.id, registers, &ops)?;
    Ok(Some(Method {
        registers: registers as u8,
        params: 1,
        pairs: 0,
        ops,
        guard: None,
    }))
}
