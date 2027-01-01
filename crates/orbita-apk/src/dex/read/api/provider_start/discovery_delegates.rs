//! Resolve the virtual targets on each concrete class using the exact
//! interface references from the caller. A list literal can refer only
//! to a class from this verified metadata set, in the same DEX.
use super::*;
use crate::dex::ClassId;
#[path = "discovery_eager.rs"]
pub(super) mod eager;

const COLLECTIONS: &str = "Ljava/util/Collections;";

pub(crate) struct Binding {
    pub base: u16,
    pub dependencies: u16,
    pub collection: u16,
    pub child: Option<usize>,
    pub create: u16,
}

pub(crate) struct Bridge {
    pub target: u16,
    pub result: String,
    pub deferred: Option<eager::Deferred>,
}

pub(super) struct Draft {
    bridges: Option<Vec<(Method, Bridge)>>,
    eager: Vec<eager::Draft>,
    bindings: Vec<Binding>,
    methods: Vec<Method>,
}

fn implementation<'a>(interface: &DexClass, owner: &'a DexClass, id: u16) -> Result<&'a DexMethod> {
    let declaration = interface
        .methods
        .iter()
        .find(|m| m.id == id && m.access == 0x401 && !m.direct)
        .ok_or(Bad)?;
    let member = owner
        .method(&declaration.name, &declaration.signature)
        .ok_or(Bad)?;
    if member.direct
        || !matches!(member.access, 1 | 0x11 | 0x1041 | 0x1051)
        || member.code_offset.is_none()
        || member.code_units == 0
    {
        return Err(Error::Framework);
    }
    Ok(member)
}

fn constructor(symbols: &mut Symbols<'_, '_>, class: &DexClass, id: u16) -> Result<(Method, u16)> {
    let d = symbols.d;
    let method = declared(class, id, &[0x10001])?;
    let at = method.code_offset.ok_or(Bad)?;
    if !method.direct
        || method.name != "<init>"
        || method.signature != "()V"
        || method.code_units != 4
        || d.word(at + 12)? != 4
        || d.u16(at)? != 1
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
    {
        return Err(Error::Framework);
    }
    isolated(class, method, at + 24)?;
    // No register is available for a local. The receiver must be v0.
    let mut cursor = Cursor {
        words: d.at(at + 16, 8)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 1,
        outs: 1,
        this: 0,
    };
    let base = cursor.public_call(symbols, 0x70, &[0], OBJECT, "<init>", "()V")?;
    if cursor.next()? != 0xe {
        return Err(Bad);
    }
    cursor.ops.push(Op::Return(None));
    Ok((cursor.finish(1)?, base))
}

fn result_type(signature: &str) -> Result<&str> {
    let result = signature
        .strip_prefix("(Landroid/content/Context;)")
        .ok_or(Bad)?;
    if result == OBJECT || !valid_class(result) {
        return Err(Error::Framework);
    }
    Ok(result)
}

// A synthetic bridge has no locals. The return register may overwrite a
// parameter only after the virtual call has consumed both arguments.
fn bridge(d: &File<'_>, owner: &DexClass, id: u16) -> Result<(Method, Bridge)> {
    let method = declared(owner, id, &[0x1041, 0x1051])?;
    let at = method.code_offset.ok_or(Bad)?;
    if method.direct
        || method.signature != "(Landroid/content/Context;)Ljava/lang/Object;"
        || method.code_units != 5
        || d.word(at + 12)? != 5
        || d.u16(at)? != 2
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != 2
        || d.u16(at + 6)? != 0
    {
        return Err(Error::Framework);
    }
    isolated(owner, method, at + 26)?;
    let mut cursor = Cursor {
        words: d.at(at + 16, 10)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 2,
        outs: 2,
        this: 0,
    };
    let target = cursor.invoke(0x6e, &[0, 1])?;
    let callee = declared(owner, target, &[1, 0x11])?;
    if callee.direct || callee.name != method.name {
        return Err(Error::Framework);
    }
    let result = result_type(&callee.signature)?.into();
    let dst = cursor.take(0x0c)?;
    if dst >= 2 || cursor.take(0x11)? != dst {
        return Err(Bad);
    }
    cursor.ops.extend([Op::Result(dst), Op::Return(Some(dst))]);
    Ok((
        cursor.finish(2)?,
        Bridge {
            target,
            result,
            deferred: None,
        },
    ))
}

fn literal(classes: &[candidates::Candidate], ty: usize) -> Result<usize> {
    let index = classes
        .iter()
        .position(|c| c.ty == ty && c.implements)
        .ok_or(Error::Framework)?;
    if index >= 16 {
        return Err(Error::Limit);
    }
    Ok(index)
}

fn dependencies(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    method: &DexMethod,
    classes: &[candidates::Candidate],
) -> Result<(Method, u16, Option<usize>)> {
    let singleton = match method.code_units {
        5 => false,
        7 => true,
        _ => return Err(Error::Framework),
    };
    let mut cursor = Cursor::straight(symbols.d, class, method, 1, usize::from(singleton), 7)?;
    let (collection, child) = if singleton {
        let register = cursor.local(0x1c)?;
        let index = literal(classes, usize::from(cursor.next()?))?;
        cursor
            .ops
            .push(Op::Class(register, ClassId::Defined(4 + index as u8)));
        (
            cursor.public_call(
                symbols,
                0x71,
                &[register],
                COLLECTIONS,
                "singletonList",
                "(Ljava/lang/Object;)Ljava/util/List;",
            )?,
            Some(index),
        )
    } else {
        (
            cursor.public_call(
                symbols,
                0x71,
                &[],
                COLLECTIONS,
                "emptyList",
                "()Ljava/util/List;",
            )?,
            None,
        )
    };
    let result = cursor.result()?;
    if cursor.take(0x11)? != result {
        return Err(Bad);
    }
    cursor.ops.push(Op::Return(Some(result)));
    Ok((cursor.finish(1)?, collection, child))
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        interface: &DexClass,
        classes: &[candidates::Candidate],
        definitions: &[DexClass],
        launch: &recursive::Launch,
        helper: &DexClass,
        layout: &fields::Layout,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        if classes.len() != definitions.len() || !(1..=16).contains(&classes.len()) {
            return Err(Bad);
        }
        let mut methods = Vec::with_capacity(2 * classes.len());
        let mut bindings = Vec::with_capacity(classes.len());
        for (class, owner) in classes.iter().zip(definitions) {
            if !class.implements
                || class.descriptor != owner.descriptor
                || owner.file != interface.file
            {
                return Err(Error::Framework);
            }
            let (init, base) = constructor(symbols, owner, class.constructor.ok_or(Bad)?)?;
            let get = implementation(interface, owner, launch.dependencies)?;
            let create = implementation(interface, owner, launch.create)?.id;
            let (list, collection, child) = dependencies(symbols, owner, get, classes)?;
            methods.extend([init, list]);
            bindings.push(Binding {
                base,
                dependencies: get.id,
                collection,
                child,
                create,
            });
        }
        let mut bridges = definitions
            .iter()
            .zip(&bindings)
            .map(|(owner, binding)| bridge(symbols.d, owner, binding.create))
            .collect::<Result<Vec<_>>>()
            .ok();
        let mut eager = Vec::new();
        if let Some(bridges) = &mut bridges {
            // Resolve concrete owners before dependants, regardless of class order.
            for (index, (owner, (_, target))) in definitions.iter().zip(bridges.iter()).enumerate()
            {
                if bindings[index].child.is_none()
                    && let Ok(draft) = eager::Draft::capture(
                        symbols, owner, index, target, helper, layout, launch, locate,
                    )
                {
                    eager.push(draft);
                }
            }
            for (index, (owner, (_, target))) in definitions.iter().zip(bridges).enumerate() {
                if let Some(child) = bindings[index].child {
                    target.deferred = eager::Deferred::capture(
                        symbols,
                        owner,
                        classes[index].ty,
                        target,
                        (child, classes.get(child).ok_or(Bad)?.ty),
                        &eager,
                        helper,
                        layout,
                        locate,
                    )
                    .ok();
                }
            }
        }
        Ok(Self {
            eager,
            bindings,
            methods,
            bridges,
        })
    }
    pub(super) fn finish(
        self,
        link: &mut Initialize,
        trace: &mut Trace,
        start: &mut ProviderStart,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if lookup(COLLECTIONS).is_some() {
            return;
        }
        for (i, method) in self.methods.iter().enumerate() {
            if trace.edges.trace(12 + i, &method.ops, None).is_err() {
                return;
            }
        }
        start.methods.extend(self.methods.into_iter().map(Some));
        let offset = 12 + 2 * self.bindings.len();
        link.delegates = Some(self.bindings);
        if let Some(bridges) = self.bridges {
            for (i, (method, _)) in bridges.iter().enumerate() {
                if trace.edges.trace(offset + i, &method.ops, None).is_err() {
                    return;
                }
            }
            let (methods, targets): (Vec<_>, Vec<_>) = bridges.into_iter().unzip();
            start.methods.extend(methods.into_iter().map(Some));
            let first = offset + targets.len();
            link.bridges = Some(targets);
            let base = start.methods.len();
            for draft in self.eager {
                let offset = first + (start.methods.len() - base);
                draft.finish(link, trace, start, offset, &lookup);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_bridge_keeps_the_context_and_a_narrower_reference_result() {
        for invalid in [
            "()Lapp/Result;",
            "(Landroid/content/Context;)V",
            "(Landroid/content/Context;)Ljava/lang/Object;",
            "(Landroid/content/Context;I)Lapp/Result;",
            "(Landroid/content/Context;)Lapp/Result;I",
        ] {
            assert!(result_type(invalid).is_err());
        }
        assert_eq!(
            result_type("(Landroid/content/Context;)Lapp/Result;"),
            Ok("Lapp/Result;")
        );
    }
    #[test]
    fn provider_initialization_list_literal_requires_a_linked_implementation() {
        let candidate = |ty, implements| candidates::Candidate {
            ty,
            implements,
            name: String::new(),
            descriptor: String::new(),
            constructor: Some(1),
            fields: BTreeMap::new(),
        };
        let classes = [
            candidate(4, false),
            candidate(51, true),
            candidate(72, true),
        ];
        assert_eq!(literal(&classes, 51), Ok(1));
        assert_eq!(literal(&classes, 72), Ok(2));
        assert!(literal(&classes, 4).is_err());
        assert!(literal(&classes, 1).is_err());
        assert!(literal(&classes, usize::MAX).is_err());
        let many = (0..17).map(|n| candidate(n, true)).collect::<Vec<_>>();
        assert_eq!(literal(&many, 16), Err(Error::Limit));
    }
}
