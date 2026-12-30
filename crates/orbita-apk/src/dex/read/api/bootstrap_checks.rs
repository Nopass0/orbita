//! Validate complete methods after resolving branch targets and registers.
use super::*;

pub(super) fn wrapper(
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    registers: usize,
    words: &[u8],
    ops: &[Op],
) -> Result<Interface> {
    use StartupOp::*;
    let [
        Op::Startup(Implements {
            dst,
            object,
            interface,
        }),
        Op::If {
            condition: 0,
            left: test,
            right: None,
            target: 8,
        },
        Op::Move(tmp, input),
        Op::Startup(Cast {
            object: cast,
            interface: checked,
        }),
        Op::Startup(Getter {
            object: receiver,
            method,
        }),
        Op::Result(result),
        Op::If {
            condition: 0,
            left: check,
            right: None,
            target: 8,
        },
        Op::Return(Some(wrapped)),
        Op::Return(Some(original)),
    ] = ops
    else {
        return Err(Error::Framework);
    };
    // The original value must survive the interface test and both arms.
    // Check object move/result/return opcodes erased by the common IR.
    if words.len() != 30
        || words[8] != 0x07
        || words[20] != 0x0c
        || words[26] != 0x11
        || words[28] != 0x11
        || usize::from(*object) + 1 != registers
        || test != dst
        || dst == object
        || input != object
        || tmp == object
        || tmp != cast
        || cast != receiver
        || interface != checked
        || result == object
        || result != check
        || check != wrapped
        || original != object
    {
        return Err(Error::Framework);
    }
    let descriptor = unit.class(usize::from(*interface))?;
    if !inheritance::valid_base(descriptor) {
        return Err(Error::Framework);
    }
    let class = index.class(descriptor)?.ok_or(Error::Framework)?;
    let [declared] = class.methods.as_slice() else {
        return Err(Error::Framework);
    };
    let d = &unit.d;
    let def = index.find(descriptor).ok_or(Bad)?.offset(d)?;
    let mut data = d.data(d.word(def + 24)?, 1)?;
    if class.access != 0x601
        || class.parent.as_deref() != Some("Ljava/lang/Object;")
        || !class.interfaces.is_empty()
        || class.static_fields != 0
        || class.instance_fields != 0
        || d.word(def + 28)? != 0
        || declared.direct
        || declared.access != 0x401
        || declared.code_offset.is_some()
        || !callback_name(&declared.name)
        || declared.signature != "()Ljava/lang/Object;"
        || [
            d.leb(&mut data)?,
            d.leb(&mut data)?,
            d.leb(&mut data)?,
            d.leb(&mut data)?,
        ] != [0, 0, 0, 1]
        || d.leb(&mut data)? != usize::from(*method)
        || unit.methods.get(usize::from(*method)).ok_or(Bad)?.class != usize::from(*interface)
    {
        return Err(Error::Framework);
    }
    Ok(Interface {
        id: *interface,
        descriptor: class.descriptor,
        method: *method,
    })
}

pub(super) fn initializer(fields: &[Slot], owner: usize, ops: &[Op]) -> Result<()> {
    application::numbers::validate_stores(ops, |op| {
        let Op::Startup(StartupOp::Store { src, field, opcode }) = op else {
            return Err(Error::Framework);
        };
        let slot = fields
            .iter()
            .find(|s| s.field == field && s.owner == owner)
            .ok_or(Bad)?;
        let kind = match (opcode, slot.value) {
            (0x67, StaticValue::Int(_)) => ApplicationNumber::Int,
            (0x6a, StaticValue::Boolean(_)) => ApplicationNumber::Boolean,
            (0x68, StaticValue::Long(_)) => ApplicationNumber::Long,
            _ => return Err(Bad),
        };
        Ok((src, kind))
    })
}
