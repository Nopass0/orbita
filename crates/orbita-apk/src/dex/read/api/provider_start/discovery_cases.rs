//! The signed packed-switch selects among actual static fields in another
//! DEX. Decode only a complete, aligned payload with valid instruction targets.
use super::*;

fn failure(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>) -> Result<()> {
    let error = allocate(s, c, BAD_ARGUMENT)?;
    let builder = allocate(s, c, BUILDER)?;
    iteration::spare(builder, &[error])?;
    c.public_call(s, 0x70, &[builder], BUILDER, "<init>", "()V")?;
    c.public_call(
        s,
        0x6e,
        &[builder, c.this],
        BUILDER,
        "append",
        "(Ljava/lang/Object;)Ljava/lang/StringBuilder;",
    )?;
    let suffix = literal(s, c, &[error, builder])?;
    c.public_call(s, 0x6e, &[builder, suffix], BUILDER, "append", APPEND)?;
    c.public_call(
        s,
        0x6e,
        &[builder],
        BUILDER,
        "toString",
        "()Ljava/lang/String;",
    )?;
    let text = c.result()?;
    iteration::spare(text, &[error])?;
    c.public_call(
        s,
        0x70,
        &[error, text],
        BAD_ARGUMENT,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    c.throw(error)
}

fn offset(c: &mut Cursor<'_>, pc: usize) -> Result<usize> {
    let low = c.next()? as usize;
    let high = c.next()?;
    if high != 0 || low == 0 {
        return Err(Bad);
    }
    pc.checked_add(low).ok_or(Bad)
}

pub(in crate::dex::read::api::directory::bootstrap) fn payload(
    c: &mut Cursor<'_>,
    pc: usize,
    first: usize,
    labels: &[(usize, u16)],
) -> Result<()> {
    if !c.pc.is_multiple_of(2) || c.next()? != 0x0100 {
        return Err(Bad);
    }
    let count = c.next()? as usize;
    if !(1..=7).contains(&count)
        || c.next()? != 1
        || c.next()? != 0
        || labels.is_empty()
        || labels.len() > count
    {
        return Err(Bad);
    }
    let mut reached = 0u8;
    for i in 0..count {
        let target = offset(c, pc)?;
        let at = labels.iter().position(|&(p, _)| p == target).ok_or(Bad)?;
        reached |= 1 << at;
        let Some(Op::Case { target, .. }) = c.ops.get_mut(first + i) else {
            return Err(Bad);
        };
        *target = labels[at].1;
    }
    if reached != (1 << labels.len()) - 1 || c.pc != c.words.len() {
        return Err(Bad);
    }
    Ok(())
}

pub(in crate::dex::read::api::directory::bootstrap) fn begin(
    c: &mut Cursor<'_>,
    key: u8,
) -> Result<(usize, usize, usize, usize)> {
    let switch = c.pc;
    if c.take(0x2b)? != key {
        return Err(Bad);
    }
    let end = offset(c, switch)?;
    let count = u16::from_le_bytes(*c.words.get(end + 1).ok_or(Bad)?) as usize;
    if !(1..=7).contains(&count) {
        return Err(Bad);
    }
    let first = c.ops.len();
    for i in 0..count {
        c.ops.push(Op::Case {
            register: key,
            key: i as i32 + 1,
            target: 0,
        });
    }
    Ok((switch, end, first, count))
}

pub(super) fn compile(
    s: &mut Symbols<'_, '_>,
    event: &Class,
    m: &DexMethod,
    b: &mut Binding,
) -> Result<Method> {
    let mut c = Cursor::straight(s.d, &event.class, m, 1, 2, 96)?;
    let map = c.local(0x62)?;
    let selector = c.next()?;
    if alias(s, selector, &b.owner.owner, "[I")? != b.map_name {
        return Err(Bad);
    }
    b.selector = selector;
    c.ops.push(Op::Startup(StartupOp::ReadStatic {
        dst: map,
        field: selector,
        opcode: 0x62,
    }));
    b.ordinal = c.public_call(
        s,
        0x6e,
        &[c.this],
        &event.class.descriptor,
        "ordinal",
        "()I",
    )?;
    let index = c.int_result()?;
    iteration::spare(index, &[map])?;
    let key = c.local(0x44)?;
    if c.next()? != u16::from_le_bytes([map, index]) {
        return Err(Bad);
    }
    c.ops.push(Op::GetInt(key, map, index));
    let (switch, end, first, count) = begin(&mut c, key)?;
    failure(s, &mut c)?;
    let mut labels = Vec::new();
    while c.pc < end {
        labels.push((c.pc, u16::try_from(c.ops.len()).map_err(|_| Bad)?));
        let dst = c.local(0x62)?;
        let reference = c.next()?;
        let name = alias(s, reference, &b.state_name, &b.state_name)?;
        let field = b
            .state_fields
            .iter()
            .find(|(n, _)| n == &name)
            .ok_or(Bad)?
            .1;
        if c.take(0x11)? != dst
            || b.results
                .iter()
                .any(|r| r.field == field || r.reference == reference)
        {
            return Err(Bad);
        }
        b.results.push(Alias {
            reference,
            field,
            name,
        });
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst,
            field: reference,
            opcode: 0x62,
        }));
        c.ops.push(Op::Return(Some(dst)));
    }
    if c.pc != end {
        return Err(Bad);
    }
    payload(&mut c, switch, first, &labels)?;
    for op in &c.ops[first..first + count] {
        let Op::Case { target, .. } = op else {
            return Err(Bad);
        };
        let Some(Op::Startup(StartupOp::ReadStatic { field, .. })) = c.ops.get(*target as usize)
        else {
            return Err(Bad);
        };
        b.cases.push(*field);
    }
    c.finish(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_initialization_packed_switch_requires_complete_aligned_targets() {
        let words = [0x100, 3, 1, 0, 20, 0, 17, 0, 20, 0];
        let checked = |words: [u16; 10]| {
            let data = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &data,
                pc: 0,
                ops: vec![
                    Op::Case {
                        register: 0,
                        key: 1,
                        target: 0
                    };
                    3
                ],
                registers: 4,
                outs: 2,
                this: 3,
            };
            payload(&mut c, 8, 0, &[(25, 13), (28, 15)])?;
            Ok::<_, Error>(c.ops)
        };
        assert!(matches!(
            checked(words).unwrap().as_slice(),
            [
                Op::Case { target: 15, .. },
                Op::Case { target: 13, .. },
                Op::Case { target: 15, .. }
            ]
        ));
        for (at, value) in [
            (0, 0x200),
            (1, 2),
            (1, 4),
            (2, 0),
            (3, 1),
            (4, 19),
            (5, 1),
            (6, 20),
            (8, 18),
            (9, 0xffff),
        ] {
            let mut bad = words;
            bad[at] = value;
            assert!(checked(bad).is_err());
        }
    }
}
