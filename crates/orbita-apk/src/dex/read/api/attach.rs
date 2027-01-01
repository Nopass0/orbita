//! Link the actual override and its enclosing class. A reference to a
//! static helper is an explicit link boundary, never an entry point.
use super::*;

const NAME: &str = "attachBaseContext";
const SIGNATURE: &str = "(Landroid/content/Context;)V";

/// Selected by the signed-in desktop. No open file or callback survives.
pub(crate) struct Origin {
    pub uid: u32,
    pub inode: u64,
    pub size: usize,
    pub path: String,
}
pub(crate) struct Attachment {
    pub source: Origin,
    // A registration grants the source path only. Both installation
    // formats must watch the current private state before issuing dataDir.
    #[cfg(feature = "storage")]
    pub file: Option<crate::storage::prologue::ProbeFile>,
    pub method: Option<usize>,
    pub pending: Option<Pending>,
    pub lifecycle: Option<create::Lifecycle>,
    // A scoped diagnostic is never cached in an installed application.
    #[cfg(any(test, feature = "stream-launch"))]
    pub contract: Option<crate::activity::prologue::Contract>,
}
pub(crate) struct Pending {
    pub id: usize,
    pub owner: String,
    pub name: String,
    pub code: usize,
    pub units: usize,
}

pub(super) fn select(
    source: Origin,
    index: &DexIndex<'_>,
    chain: &[&StartupClass],
    unit: &Tables<'_>,
    bodies: &mut BTreeMap<usize, Body>,
    targets: &mut StartupTargets,
) -> Result<Attachment> {
    if [
        "Landroid/content/Context;",
        "Landroid/content/ContextWrapper;",
    ]
    .iter()
    .any(|ty| index.find(ty).is_some())
    {
        return Err(Error::Framework);
    }
    let mut attach = Attachment {
        source,
        #[cfg(feature = "storage")]
        file: None,
        method: None,
        pending: None,
        lifecycle: None,
        #[cfg(any(test, feature = "stream-launch"))]
        contract: None,
    };
    for entry in chain {
        let Some(method) = entry
            .methods
            .iter()
            .find(|m| m.name == NAME && m.signature == SIGNATURE)
        else {
            continue;
        };
        // Virtual lookup must reach the one direct Application subclass.
        // An intermediate override would require its own checked super edge.
        if attach.method.is_some()
            || entry.parent.as_deref() != Some(APPLICATION)
            || method.direct
            || !matches!(method.access, 1 | 4)
            || !matches!(method.code_units, 4 | 7)
        {
            return Err(Error::Framework);
        }
        let code = method.code_offset.ok_or(Bad)?;
        let owner = unit
            .d
            .word(index.find(&entry.owner).ok_or(Bad)?.offset(&unit.d)?)?;
        if unit.class(owner)? != entry.owner {
            return Err(Bad);
        }
        let id = method_range(&unit.methods, owner)
            .find(|&id| {
                let m = &unit.methods[id];
                unit.strings[m.name] == NAME && unit.protos[m.signature].descriptor == SIGNATURE
            })
            .ok_or(Bad)?;
        if bodies
            .insert(
                id,
                Body {
                    code,
                    access: method.access,
                    bootstrap: None,
                },
            )
            .is_some()
        {
            return Err(Bad);
        }
        targets.bind(
            id,
            Target {
                call: Call::Local(id),
                argc: 2,
                is_static: false,
                returns: false,
            },
        )?;
        attach.method = Some(id);
        let parent = unit.d.u16(code + 18)?;
        let m = unit.methods.get(parent).ok_or(Bad)?;
        let proto = &unit.protos[m.signature];
        if unit.class(m.class)? != APPLICATION
            || unit.strings[m.name] != NAME
            || proto.descriptor != SIGNATURE
        {
            return Err(Error::Framework);
        }
        targets.bind(parent, Target::framework(APPLICATION, false, NAME, proto)?)?;
        if method.code_units == 7 {
            let id = unit.d.u16(code + 24)?;
            let pending = resolve(index, unit, &entry.owner, id)?;
            if targets.get(id)?.call != Call::Initializer || bodies.contains_key(&id) {
                return Err(Bad);
            }
            targets.bind(
                id,
                Target {
                    call: Call::Local(id),
                    argc: 1,
                    is_static: true,
                    returns: false,
                },
            )?;
            attach.pending = Some(pending);
        }
    }
    Ok(attach)
}

fn resolve(index: &DexIndex<'_>, unit: &Tables<'_>, caller: &str, id: usize) -> Result<Pending> {
    let m = unit.methods.get(id).ok_or(Bad)?;
    let owner = unit.class(m.class)?;
    let class = index.class(owner)?.ok_or(Error::Framework)?;
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&unit.d, &mut work)?;
    let (name, proto) = symbols.signature(symbols.methods.at(id)?)?;
    let method = class.method(&name, SIGNATURE).ok_or(Bad)?;
    let scope =
        application::Scope::helper(owner, class.access, &name, method.access, &proto, false)
            .ok_or(Error::Framework)?;
    if !method.direct
        || method.code_units == 0
        || (scope != application::Scope::Public
            && inheritance::namespace(caller) != inheritance::namespace(owner))
        || class.parent.as_deref() != Some("Ljava/lang/Object;")
        || !class.interfaces.is_empty()
        || class.instance_fields != 0
    {
        return Err(Error::Framework);
    }
    // Reject duplicate method-id aliases even if a malicious table uses
    // distinct string or prototype indices to spell the same reference.
    for other in method_range(&unit.methods, m.class) {
        if other != id {
            let (n, p) = symbols.signature(symbols.methods.at(other)?)?;
            if n == name && p.descriptor == SIGNATURE {
                return Err(Bad);
            }
        }
    }
    Ok(Pending {
        id,
        owner: owner.into(),
        name,
        code: method.code_offset.ok_or(Bad)?,
        units: method.code_units,
    })
}

impl Attachment {
    pub(super) fn validate(&self, registers: usize, words: &[u8], ops: &[Op]) -> Result<()> {
        let [
            Op::Invoke {
                target: Call::AppAttach,
                argc: 2,
                args,
            },
            body @ ..,
            Op::Return(None),
        ] = ops
        else {
            return Err(Error::Framework);
        };
        if !matches!(words.len(), 8 | 14)
            || usize::from(args[0]) + 2 != registers
            || usize::from(args[1]) + 1 != registers
            || !(words.starts_with(&[0x6f, 0x20]) || words.starts_with(&[0x75, 0x02]))
            || (words[0] == 0x6f && words[5] != 0)
        {
            return Err(Bad);
        }
        match (&self.pending, body) {
            (None, []) if words.len() == 8 => Ok(()),
            (
                Some(p),
                [
                    Op::Invoke {
                        target: Call::Local(id),
                        argc: 1,
                        args: input,
                    },
                ],
            ) if *id == p.id
                && input[0] == args[0]
                && words.len() == 14
                && ((words[6..8] == [0x71, 0x10] && words[10] & 0xf0 == 0 && words[11] == 0)
                    || words[6..8] == [0x77, 0x01]) =>
            {
                Ok(())
            }
            _ => Err(Error::Framework),
        }
    }
}
