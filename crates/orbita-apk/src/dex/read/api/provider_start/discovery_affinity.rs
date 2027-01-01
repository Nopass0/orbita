//! Resolve a virtual executor predicate through its concrete delegate. The
//! comparison, constants and both exits remain signed native instructions.
use super::*;

pub(super) const LOOPER: &str = "Landroid/os/Looper;";
const GET_THREAD: &str = "()Ljava/lang/Thread;";

pub(crate) struct Binding {
    pub slot: usize,
    pub field: u16,
    pub delegate: u16,
    pub declaration: u16,
    pub implementation: u16,
    pub looper: u16,
    pub owner: u16,
    pub current: u16,
}

fn compare(c: &mut Cursor<'_>, main: u8, current: u8) -> Result<()> {
    iteration::spare(current, &[main])?;
    let pc = c.pc;
    let pair = c.take(0x33)?;
    if pair & 15 != main || pair >> 4 != current {
        return Err(Bad);
    }
    let offset = c.next()? as i16;
    if offset <= 0 {
        return Err(Bad);
    }
    let unequal = (c.ops.len(), pc + offset as usize);
    c.ops.push(Op::If {
        condition: 1,
        left: main,
        right: Some(current),
        target: 0,
    });
    let one = c.take(0x12)?;
    let dst = one & 15;
    if one >> 4 != 1 || dst >= c.this {
        return Err(Bad);
    }
    c.ops.push(Op::Const(dst, 1));
    let done = c.short_jump()?;
    c.target(unequal)?;
    if c.take(0x12)? != dst {
        return Err(Bad);
    }
    c.ops.push(Op::Const(dst, 0));
    c.target(done)?;
    if c.take(0xf)? != dst {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(dst)));
    Ok(())
}

pub(super) fn capture(
    s: &mut Symbols<'_, '_>,
    draft: &Draft,
    class: &Class,
    predicate: &DexMethod,
) -> Result<(Binding, [Method; 2])> {
    let parent = class.class.parent.as_deref().ok_or(Bad)?;
    let base = draft
        .classes
        .iter()
        .find(|k| k.class.descriptor == parent)
        .ok_or(Bad)?;
    let abstract_method = base.class.method(&predicate.name, "()Z").ok_or(Bad)?;
    let mut c = Cursor::straight(s.d, &class.class, predicate, 1, 1, 7)?;
    let (receiver, field) = c.member(0x54, c.this)?;
    let member = class.field(field)?;
    let declaration = c.invoke(0x6e, &[receiver])?;
    let result = c.int_result()?;
    if abstract_method.id != declaration
        || abstract_method.direct
        || abstract_method.access != 0x401
        || abstract_method.code_offset.is_some()
        || member.ty != base.ty
        || member.access != 2
        || c.take(0x0f)? != result
        || !draft.methods.first().is_some_and(|ctor| {
            ctor.ops
                .iter()
                .any(|op| matches!(op,Op::Field{store:true,field:id,..} if *id == field))
        })
    {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(result)));
    let forward = c.finish(1)?;
    // Only a single statically proven concrete class may supply this method.
    // The field value and its exact runtime type are checked on every read.
    let mut candidates = draft
        .classes
        .iter()
        .filter(|k| k.ty != class.ty && k.class.parent.as_deref() == Some(parent));
    let delegate = candidates.next().ok_or(Bad)?;
    let check = delegate.class.method(&predicate.name, "()Z").ok_or(Bad)?;
    if candidates.next().is_some()
        || !matches!(delegate.class.access, 1 | 0x11)
        || !matches!(check.access, 1 | 0x11)
        || check.direct
    {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, &delegate.class, check, 1, 1, 18)?;
    let looper = c.public_call(
        s,
        0x71,
        &[],
        LOOPER,
        "getMainLooper",
        "()Landroid/os/Looper;",
    )?;
    let queue = c.result()?;
    let owner = c.public_call(s, 0x6e, &[queue], LOOPER, "getThread", GET_THREAD)?;
    let main = c.result()?;
    let current = c.public_call(s, 0x71, &[], THREAD, "currentThread", GET_THREAD)?;
    let thread = c.result()?;
    compare(&mut c, main, thread)?;
    Ok((
        Binding {
            slot: 0,
            field,
            delegate: delegate.ty,
            declaration,
            implementation: check.id,
            looper,
            owner,
            current,
        },
        [forward, c.finish(1)?],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_executor_compares_two_distinct_registers_and_preserves_both_exits() {
        let words = [0x1033, 4, 0x1012, 0x0228, 0x0012, 0x000f];
        let checked = |words: [u16; 6], current| {
            let bytes = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &bytes,
                pc: 0,
                ops: Vec::new(),
                registers: 3,
                outs: 1,
                this: 2,
            };
            compare(&mut c, 0, current)?;
            Ok::<_, Error>(c.ops)
        };
        let ops = checked(words, 1).unwrap();
        assert!(matches!(
            ops.as_slice(),
            [
                Op::If {
                    condition: 1,
                    left: 0,
                    right: Some(1),
                    target: 3
                },
                Op::Const(0, 1),
                Op::Goto(4),
                Op::Const(0, 0),
                Op::Return(Some(0))
            ]
        ));
        assert!(checked([0x33, 4, 0x1012, 0x228, 0x12, 0xf], 0).is_err());
        for (index, word) in [
            (0, 0x1032),
            (0, 0x33),
            (1, 5),
            (1, 0xfffc),
            (2, 0x12),
            (2, 0x1212),
            (3, 0x128),
            (4, 0x1012),
            (4, 0x112),
            (5, 0x10f),
        ] {
            let mut bad = words;
            bad[index] = word;
            assert!(checked(bad, 1).is_err());
        }
    }
}
