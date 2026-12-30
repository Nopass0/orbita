//! Retain only tiny, complete code_items and the exact DEX references
//! needed by the ordinary instruction decoder. Never execute their bytes.
use super::*;

// Bound the sparse arrays used by Compiler independently of DEX limits.
const ROWS: usize = 16 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Reference {
    pub id: usize,
    pub class: usize,
    name: usize,
    proto: usize,
    pub target: Option<usize>,
}

impl Reference {
    fn read(d: &File<'_>, row: usize, id: usize, target: Option<usize>) -> Result<Self> {
        Ok(Self {
            id,
            class: d.u16(row)?,
            name: d.word(row + 4)?,
            proto: d.u16(row + 2)?,
            target,
        })
    }
}

// Reject aliases even when the duplicate type or method row is unused.
pub(super) fn references(
    symbols: &mut Symbols<'_, '_>,
    requests: &[Request],
    directory: &Directory,
    file: usize,
) -> Result<BTreeMap<usize, Reference>> {
    let owners: BTreeSet<_> = requests.iter().map(|r| r.owner.as_str()).collect();
    let mut types = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for id in 0..symbols.types.count {
        let name = symbols.ty(id)?;
        if !owners.contains(name.as_str()) {
            continue;
        }
        let class = directory.get(&name).ok_or(Bad)?;
        if (usize::from(class.file) == file && usize::from(class.ty) != id)
            || !seen.insert(name.clone())
        {
            return Err(Bad);
        }
        types.insert(id, name);
    }
    let mut methods = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for id in 0..symbols.methods.count {
        let row = symbols.methods.at(id)?;
        let Some(owner) = types.get(&symbols.d.u16(row)?) else {
            continue;
        };
        let (name, proto) = symbols.signature(row)?;
        let key = (owner.as_str(), name.as_str(), proto.descriptor.as_str());
        if let Some(n) = requests.iter().position(|r| r.key() == key) {
            if !keys.insert(n) {
                return Err(Bad);
            }
            methods.insert(id, Reference::read(symbols.d, row, id, Some(n))?);
        }
    }
    Ok(methods)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Predicate,
    Guard,
    Wrapper,
}

pub(super) struct Body {
    pub id: usize,
    pub access: usize,
    pub shape: Shape,
    pub calls: Vec<Reference>,
    words: Vec<u8>,
    registers: u8,
    literal: Option<(usize, String)>,
}

fn code_at(method: &DexMethod, spans: &mut Vec<(usize, usize)>) -> Result<usize> {
    // The bounds of every method were checked by DexIndex::class.
    let at = method.code_offset.ok_or(Error::Framework)?;
    let end = at + 16 + method.code_units * 2;
    if spans.iter().any(|&(a, b)| at < b && a < end) {
        return Err(Bad);
    }
    spans.push((at, end));
    Ok(at)
}

impl Body {
    pub(super) fn read(
        symbols: &mut Symbols<'_, '_>,
        class: &DexClass,
        method: &DexMethod,
        spans: &mut Vec<(usize, usize)>,
    ) -> Result<Self> {
        let d = symbols.d;
        let at = code_at(method, spans)?;
        let regs = d.u16(at)?;
        let ins = d.u16(at + 2)?;
        let outs = d.u16(at + 4)?;
        if !method.direct || !matches!(method.access, 8..=10 | 24..=26) || d.u16(at + 6)? != 0 {
            return Err(Error::Framework);
        }
        let mut literal = None;
        let mut calls = Vec::new();
        let shape = match (
            method.signature.as_str(),
            method.code_units,
            regs,
            ins,
            outs,
        ) {
            ("([B)Z" | "([I)Z", 7, 1..=2, 1, 0) => Shape::Predicate,
            ("([B)Z" | "([I)Z", 10, 2, 1, 2) => {
                let id = d.u16(at + 18)?;
                literal = Some((id, symbols.symbol(id)?));
                Shape::Wrapper
            }
            (GUARD, 6, 2, 2, 1) => {
                // A failure call must point to its actual private, local
                // declaration. It stays unavailable in the linked image.
                let id = d.u16(at + 22)?;
                let row = symbols.methods.at(id)?;
                let (name, proto) = symbols.signature(row)?;
                let failure = class.method(&name, FAILURE).ok_or(Error::Framework)?;
                if proto.descriptor != FAILURE
                    || usize::from(failure.id) != id
                    || failure.access != 10
                    || !failure.direct
                {
                    return Err(Error::Framework);
                }
                code_at(failure, spans)?;
                calls.push(Reference::read(d, row, id, None)?);
                Shape::Guard
            }
            _ => return Err(Error::Framework),
        };
        Ok(Self {
            id: usize::from(method.id),
            access: method.access,
            shape,
            calls,
            registers: regs as u8,
            words: d.at(at + 16, method.code_units * 2)?.to_vec(),
            literal,
        })
    }

    pub(super) fn bind(
        &mut self,
        rows: &BTreeMap<usize, Reference>,
        signature: &str,
        requests: &[Request],
    ) -> Result<()> {
        if self.shape == Shape::Wrapper {
            for (pc, expected) in [(2, GUARD), (5, signature)] {
                let id = File(&self.words).u16(2 * (pc + 1))?;
                let call = rows.get(&id).ok_or(Error::Framework)?;
                let target = requests.get(call.target.ok_or(Bad)?).ok_or(Bad)?;
                if target.signature != expected {
                    return Err(Error::Framework);
                }
                self.calls.push(*call);
            }
        }
        Ok(())
    }

    pub(super) fn lower(&self, owner: usize, unavailable: usize) -> Result<Method> {
        let count = self.calls.iter().map(|c| c.id + 1).max().unwrap_or(0);
        let protos = self.calls.iter().map(|c| c.proto + 1).max().unwrap_or(0);
        if count > ROWS || protos > ROWS || self.literal.as_ref().is_some_and(|(id, _)| *id >= ROWS)
        {
            return Err(Error::Limit);
        }
        let mut methods: Vec<_> = (0..count)
            .map(|_| Ref {
                class: usize::MAX,
                name: usize::MAX,
                signature: usize::MAX,
            })
            .collect();
        let mut targets = vec![
            Target {
                call: Call::Initializer,
                argc: 0,
                is_static: false,
                returns: false,
            };
            count
        ];
        for (i, call) in self.calls.iter().enumerate() {
            methods[call.id] = Ref {
                class: call.class,
                name: call.name,
                signature: call.proto,
            };
            targets[call.id] = Target {
                call: Call::Local(call.target.unwrap_or(unavailable)),
                argc: if self.shape == Shape::Wrapper && i == 0 {
                    2
                } else {
                    1
                },
                is_static: true,
                returns: self.shape == Shape::Wrapper && i == 1,
            };
        }
        let mut strings = Vec::new();
        if let Some((id, text)) = &self.literal {
            strings.resize(*id, String::new());
            strings.push(text.clone());
        }
        // All the exact prototypes above consist of single-word arguments.
        let widths = vec![Widths::default(); protos];
        let (ops, guard) = code::Compiler {
            owner,
            application: None,
            listeners: &Default::default(),
            instances: &Default::default(),
            method: self.id,
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &methods,
            field_owners: &[],
            inherited: None,
            words: &self.words,
            registers: self.registers,
            outs: match self.shape {
                Shape::Predicate => 0,
                Shape::Guard => 1,
                Shape::Wrapper => 2,
            },
            types: &[],
            targets: &targets,
            fields: &[],
            strings: &strings,
            returns: self.shape != Shape::Guard,
            wide_return: false,
            widths: &widths,
        }
        .compile(None)?;
        if guard.is_some() || !self.complete(&ops, unavailable) {
            return Err(Error::Framework);
        }
        Ok(Method {
            guard,
            registers: self.registers,
            params: if self.shape == Shape::Guard { 2 } else { 1 },
            pairs: 0,
            ops,
        })
    }

    // The original invoke arguments, result type, every branch destination,
    // null check, failure call and return must still be present after lowering.
    fn complete(&self, ops: &[Op], unavailable: usize) -> bool {
        let word = |pc: usize| File(&self.words).u16(pc * 2).ok();
        match self.shape {
            Shape::Predicate => {
                word(6) == Some(0x0f)
                    && matches!(ops, [
                Op::ArrayLength(0, src),
                Op::If { condition: 1, left: 0, right: None, target: 4 },
                Op::Const(0, 1), Op::Goto(5), Op::Const(0, 0), Op::Return(Some(0))
            ] if *src == self.registers - 1)
            }
            Shape::Guard => {
                word(2) == Some(0x1071)
                    && word(4) == Some(1)
                    && matches!(ops, [
                Op::If { condition: 1, left: 0, right: None, target: 2 },
                Op::Invoke { target: Call::Local(id), argc: 1, args: [1, ..] },
                Op::Return(None)
            ] if *id == unavailable)
            }
            Shape::Wrapper => {
                word(2) == Some(0x2071)
                    && word(4) == Some(1)
                    && word(5) == Some(0x1071)
                    && word(7) == Some(1)
                    && word(8) == Some(0xa)
                    && word(9) == Some(0xf)
                    && matches!(ops, [
                    Op::Label(0, index),
                    Op::Invoke { target: Call::Local(check), argc: 2, args: [1, 0, ..] },
                    Op::Invoke { target: Call::Local(test), argc: 1, args: [1, ..] },
                    Op::Result(0), Op::Return(Some(0))
                ] if self.literal.as_ref().is_some_and(|(id, _)| *id == usize::from(*index))
                    && self.calls[0].target == Some(*check) && self.calls[1].target == Some(*test))
            }
        }
    }
}

#[cfg(any(
    test,
    target_os = "uefi",
    all(target_os = "none", target_arch = "aarch64")
))]
pub(super) fn measure(methods: Vec<Option<Method>>) -> Result<usize> {
    let image = crate::native::Image::compile(&methods)?;
    let size = image.code().len();
    #[cfg(all(test, any(unix, windows)))]
    {
        extern crate std;
        assert_eq!(image.starts.load(core::sync::atomic::Ordering::Relaxed), 0);
        for (n, method) in methods.into_iter().enumerate() {
            let Some(method) = method else { continue };
            let expected = method
                .ops
                .iter()
                .map(|op| {
                    matches!(
                        op,
                        Op::Label(..)
                            | Op::Invoke { .. }
                            | Op::Result(_)
                            | Op::Return(_)
                            | Op::ArrayLength(..)
                    )
                })
                .collect();
            let sizes = crate::native::method_sizes(method, expected);
            std::println!("Linked array method {n} without entry x86_64/aarch64 {sizes:?}");
        }
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(id: usize, target: Option<usize>) -> Reference {
        Reference {
            id,
            class: 5,
            name: 7,
            proto: id,
            target,
        }
    }

    fn fixture(shape: Shape, words: &[u16], calls: Vec<Reference>) -> Body {
        Body {
            id: 2,
            access: 9,
            shape,
            calls,
            registers: 2,
            words: words.iter().flat_map(|v| v.to_le_bytes()).collect(),
            literal: (shape == Shape::Wrapper).then(|| (2, "items".into())),
        }
    }

    fn reject_words(body: &mut Body, invalid: &[(usize, u16)]) {
        for &(pc, word) in invalid {
            let range = 2 * pc..2 * pc + 2;
            let saved = body.words[range.clone()].to_vec();
            body.words[range.clone()].copy_from_slice(&word.to_le_bytes());
            assert!(body.lower(5, 3).is_err(), "pc {pc}, word {word:#x}");
            body.words[range].copy_from_slice(&saved);
        }
    }

    #[test]
    fn array_predicate_needs_a_complete_boolean_diamond_and_the_original_parameter() {
        let mut leaf = fixture(
            Shape::Predicate,
            &[0x1021, 0x39, 4, 0x1012, 0x228, 0x12, 0xf],
            vec![],
        );
        assert_eq!(leaf.lower(5, 3).unwrap().ops.len(), 6);
        reject_words(
            &mut leaf,
            &[
                (0, 0x21),
                (1, 0x38),
                (2, 1),
                (2, 5),
                (3, 0x2012),
                (4, 0x128),
                (5, 0x1012),
                (6, 0x11),
            ],
        );
    }

    #[test]
    fn array_guard_keeps_its_null_branch_and_does_not_select_a_return_in_its_place() {
        let mut guard = fixture(
            Shape::Guard,
            &[0x39, 5, 0x1071, 6, 1, 0xe],
            vec![reference(6, None)],
        );
        let method = guard.lower(5, 3).unwrap();
        assert!(matches!(
            method.ops[1],
            Op::Invoke {
                target: Call::Local(3),
                ..
            }
        ));
        reject_words(
            &mut guard,
            &[
                (0, 0x38),
                (0, 0x139),
                (1, 2),
                (2, 0x1070),
                (3, 5),
                (4, 0),
                (5, 0xf),
            ],
        );
        guard.calls[0].target = Some(0);
        assert!(guard.lower(5, 3).is_err());
    }

    #[test]
    fn wrappers_require_the_guard_and_exact_primitive_array_type() {
        let mut wrapper = fixture(
            Shape::Wrapper,
            &[0x1a, 2, 0x2071, 1, 1, 0x1071, 4, 1, 0xa, 0xf],
            vec![],
        );
        let rows = BTreeMap::from([(1, reference(1, Some(1))), (4, reference(4, Some(2)))]);
        let requests = ["([B)Z", GUARD, "([B)Z"].map(|signature| Request {
            owner: "Ltest/App;".into(),
            name: "example".into(),
            signature: signature.into(),
            body: None,
        });
        assert!(wrapper.bind(&BTreeMap::new(), "([B)Z", &requests).is_err());
        assert!(wrapper.bind(&rows, "([I)Z", &requests).is_err());
        wrapper.calls.clear();
        wrapper.bind(&rows, "([B)Z", &requests).unwrap();
        assert_eq!(wrapper.lower(5, 3).unwrap().ops.len(), 5);
        reject_words(
            &mut wrapper,
            &[
                (0, 0x11a),
                (1, 0),
                (2, 0x2070),
                (3, 4),
                (4, 0x10),
                (5, 0x1070),
                (6, 1),
                (7, 0),
                (8, 0xc),
                (9, 0x11),
            ],
        );
        wrapper.calls[1].id = ROWS;
        assert!(matches!(wrapper.lower(5, 3), Err(Error::Limit)));
    }
}
