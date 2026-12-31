//! Bounded control flow inside the XML-reading loop. Incoming branches
//! cannot skip the constructor, provider lookup or parser acquisition.
//! A verified call reference does not authorize the corresponding service.
use super::*;

fn registers(word: u16, packed: u16, count: usize, outs: usize, regs: usize) -> Result<[u8; 5]> {
    // invoke-static with no arguments still carries both 35c operand
    // words. No high register or unused argument nibble may be set.
    if count == 0 {
        return (word == 0x0071 && packed == 0).then_some([0; 5]).ok_or(Bad);
    }
    lower::arguments(word, packed, count, outs, regs)
}

fn call(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    concrete: &DexClass,
    c: &mut Cursor<'_>,
    instance: u8,
    xml: u8,
    bindings: &mut BTreeMap<usize, XmlApi>,
) -> Result<Option<u8>> {
    let word = c.next()?;
    let id = c.next()?;
    let packed = c.next()?;
    let opcode = word as u8;
    let row = symbols.methods.at(id as usize)?;
    let owner = symbols.ty(symbols.d.u16(row)?)?;
    let (name, proto) = symbols.signature(row)?;
    let count = usize::from(proto.count) + usize::from(opcode != 0x71);
    let args = registers(word, packed, count, c.outs, c.registers)?;
    let sig = proto.descriptor.as_str();
    let mut bind = |api: XmlApi, kind: u8| -> Result<Option<u8>> {
        if let Some(prior) = bindings.get(&usize::from(id)) {
            if *prior != api {
                return Err(Bad);
            }
        } else {
            bindings.insert(usize::from(id), api);
        }
        Ok(Some(kind))
    };
    let result = match (opcode, owner.as_str(), name.as_str(), sig) {
        (0x72, XML_PARSER, "next", "()I") if args[0] == xml => bind(XmlApi::Next, 0x0a)?,
        (0x72, XML_PARSER, "getName", "()Ljava/lang/String;") if args[0] == xml => {
            bind(XmlApi::Name, 0x0c)?
        }
        (
            0x72,
            XML_PARSER,
            "getAttributeValue",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        ) if args[0] == xml => bind(XmlApi::Attribute, 0x0c)?,
        (0x6e, STRING, "equals", "(Ljava/lang/Object;)Z") => bind(XmlApi::Equals, 0x0a)?,
        (0x6e, CONTEXT, "getFilesDir" | "getCacheDir", "()Ljava/io/File;") if args[0] == c.this => {
            bind(XmlApi::Directory(name == "getCacheDir"), 0x0c)?
        }
        (0x71, ENV, "getExternalStorageDirectory", "()Ljava/io/File;") => {
            bind(XmlApi::ExternalStorage, 0x0c)?
        }
        // These APK helpers are not framework services. Reaching one
        // requires its own binding, never a fabricated File[] result.
        (
            0x71,
            _,
            _,
            "(Landroid/content/Context;Ljava/lang/String;)[Ljava/io/File;"
            | "(Landroid/content/Context;)[Ljava/io/File;",
        ) if valid_class(&owner) && args[0] == c.this => Some(0x0c),
        (0x71, _, _, "(Ljava/io/File;[Ljava/lang/String;)Ljava/io/File;")
            if owner == class.descriptor =>
        {
            let m = class.method(&name, sig).ok_or(Bad)?;
            if m.id != id || !m.direct || !matches!(m.access, 0x0a | 0x8a) || m.code_units == 0 {
                return Err(Bad);
            }
            bind(XmlApi::BuildPath(name.clone()), 0x0c)?
        }
        (0x6e, _, _, "(Ljava/lang/String;Ljava/io/File;)V")
            if owner == concrete.descriptor && args[0] == instance =>
        {
            let m = concrete.method(&name, sig).ok_or(Bad)?;
            if m.id != id
                || m.direct
                || !matches!(m.access, 0 | 1 | 0x10 | 0x11)
                || m.code_units == 0
            {
                return Err(Bad);
            }
            bind(XmlApi::AddRoot(name.clone()), 0)?;
            None
        }
        _ => return Err(Error::Framework),
    };
    c.ops.push(Op::Invoke {
        target: Call::Local(id as usize),
        argc: count as u8,
        args,
    });
    Ok(result)
}

fn resolve(
    ops: &mut [Op],
    labels: &BTreeMap<usize, u16>,
    branches: &[(usize, usize)],
) -> Result<()> {
    for &(ip, pc) in branches {
        let destination = *labels.get(&pc).ok_or(Bad)?;
        if destination as usize >= ops.len() {
            return Err(Bad);
        }
        match ops.get_mut(ip) {
            Some(Op::If { target, .. } | Op::Goto(target)) => *target = destination,
            _ => return Err(Bad),
        }
    }
    Ok(())
}

pub(super) fn lower(
    symbols: &mut Symbols<'_, '_>,
    scope: &mut Scope,
    class: &DexClass,
    concrete: &DexClass,
    c: &mut Cursor<'_>,
    instance: u8,
    xml: u8,
) -> Result<BTreeMap<usize, XmlApi>> {
    let mut bindings = BTreeMap::new();
    let mut labels = BTreeMap::new();
    let mut branches = Vec::new();
    let bound = c.this;
    let dst = |r: u8| {
        (r < bound && r != instance && r != xml)
            .then_some(r)
            .ok_or(Bad)
    };
    let src = |r: u8| (r < bound + 3).then_some(r).ok_or(Bad);
    let mut result = None;
    while c.pc < c.words.len() {
        let pc = c.pc;
        let ip = c.ops.len();
        if let Some(opcode) = result.take() {
            let r = dst(c.take(opcode)?)?;
            c.ops.push(Op::Result(r));
            continue;
        }
        labels.insert(pc, u16::try_from(ip).map_err(|_| Bad)?);
        let [op, reg] = c.words[pc];
        let lo = reg & 15;
        let hi = reg >> 4;
        match op {
            0x01 => {
                c.next()?;
                c.ops.push(Op::Move(dst(lo)?, src(hi)?));
            }
            0x12 => {
                c.next()?;
                c.ops.push(Op::Const(dst(lo)?, i32::from((reg as i8) >> 4)));
            }
            0x13 => {
                c.next()?;
                let n = c.next()? as i16;
                c.ops.push(Op::Const(dst(reg)?, i32::from(n)));
            }
            0x1a | 0x1b => {
                dst(reg)?;
                c.string(symbols, scope)?;
            }
            0x21 => {
                c.next()?;
                c.ops.push(Op::ArrayLength(dst(lo)?, src(hi)?));
            }
            0x23 => {
                c.next()?;
                if symbols.ty(c.next()? as usize)? != STRINGS {
                    return Err(Bad);
                }
                c.ops.push(Op::NewArray(dst(lo)?, src(hi)?));
            }
            0x28 | 0x29 | 0x32..=0x3d => {
                c.next()?;
                let delta = if op == 0x28 {
                    reg as i8 as isize
                } else {
                    c.next()? as i16 as isize
                };
                if delta == 0 || (op == 0x29 && reg != 0) {
                    return Err(Bad);
                }
                branches.push((ip, pc.checked_add_signed(delta).ok_or(Bad)?));
                c.ops.push(match op {
                    0x28 | 0x29 => Op::Goto(0),
                    0x32..=0x37 => Op::If {
                        condition: op - 0x32,
                        left: src(lo)?,
                        right: Some(src(hi)?),
                        target: 0,
                    },
                    _ => Op::If {
                        condition: op - 0x38,
                        left: src(reg)?,
                        right: None,
                        target: 0,
                    },
                });
            }
            0x46 | 0x4d => {
                c.next()?;
                let [array, index] = c.next()?.to_le_bytes();
                c.ops.push(if op == 0x46 {
                    Op::GetObject(dst(reg)?, src(array)?, src(index)?)
                } else {
                    Op::PutObject(src(reg)?, src(array)?, src(index)?)
                });
            }
            0x60 | 0x62 => {
                c.next()?;
                let field = c.next()?;
                if op == 0x62 {
                    if !scope
                        .fields
                        .get(&field)
                        .is_some_and(|f| f.kind == PATH && f.shared)
                    {
                        return Err(Bad);
                    }
                } else {
                    let d = symbols.d;
                    let row = Table::read(d, 80, 8)?.at(field as usize)?;
                    if symbols.ty(d.u16(row)?)? != VERSION
                        || symbols.ty(d.u16(row + 2)?)? != "I"
                        || symbols.symbol(d.word(row + 4)?)? != "SDK_INT"
                    {
                        return Err(Bad);
                    }
                }
                c.ops.push(Op::Startup(StartupOp::ReadStatic {
                    dst: dst(reg)?,
                    field,
                    opcode: op,
                }));
            }
            0x6e | 0x71 | 0x72 => {
                result = call(symbols, class, concrete, c, instance, xml, &mut bindings)?
            }
            0x11 if reg == instance && pc + 1 == c.words.len() => {
                c.next()?;
                c.ops.push(Op::Return(Some(instance)));
            }
            _ => return Err(Error::Opcode),
        }
    }
    if result.is_some() || !matches!(c.ops.last(),Some(Op::Return(Some(r))) if *r==instance) {
        return Err(Bad);
    }
    resolve(&mut c.ops, &labels, &branches)?;
    Ok(bindings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_parser_rejects_hidden_arguments_on_a_zero_word_static_invoke() {
        assert_eq!(registers(0x0071, 0, 0, 4, 15), Ok([0; 5]));
        for (word, packed) in [
            (0x0171, 0),
            (0x1071, 0),
            (0x0071, 1),
            (0x0071, 0x1000),
            (0x006e, 0),
        ] {
            assert!(registers(word, packed, 0, 4, 15).is_err());
        }
    }

    #[test]
    fn provider_parser_never_branches_into_the_lookup_or_a_move_result() {
        let labels = BTreeMap::from([(18, 0), (22, 1)]);
        let mut ops = [
            Op::If {
                condition: 1,
                left: 2,
                right: None,
                target: 0,
            },
            Op::Goto(0),
            Op::Result(3),
        ];
        assert!(resolve(&mut ops, &labels, &[(0, 22), (1, 18)]).is_ok());
        assert!(matches!(ops[0], Op::If { target: 1, .. }));
        assert!(matches!(ops[1], Op::Goto(0)));
        for target in [0, 17, 19, 20, 21, 23, usize::MAX] {
            assert!(resolve(&mut ops, &labels, &[(0, target)]).is_err());
        }
        assert!(resolve(&mut ops, &labels, &[(2, 18)]).is_err());
    }
}
