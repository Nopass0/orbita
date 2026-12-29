//! A direct, public static helper may read the confirmed basename. Its
//! projection, cursor control flow, return and close are checked in full.
use super::*;
use crate::dex::CursorOp::{Close, First, Text};

pub(in crate::dex::read) const SIGNATURE: &str =
    "(Landroid/net/Uri;Landroid/content/ContentResolver;)Ljava/lang/String;";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Unset,
    Uri,
    Resolver,
    One,
    Zero,
    Name,
    Array,
    Ready,
    Cursor,
}

pub(in crate::dex::read) struct Projection {
    values: [Tag; MAX_REGISTERS],
    cursor: u8,
}

pub(in crate::dex::read) fn projection(
    ops: &[Op],
    registers: usize,
    params: usize,
    strings: &[String],
) -> Result<Projection> {
    use Tag::*;
    if params != 2 || !(2..=MAX_REGISTERS).contains(&registers) || ops.len() > 24 {
        return Err(Unsupported);
    }
    let [setup @ .., Op::Query(first), Op::Result(cursor)] = ops else {
        return Err(Unsupported);
    };
    let reg = |r: u8| {
        let index = usize::from(r);
        (index < registers).then_some(index).ok_or(Unsupported)
    };
    let mut values = [Unset; MAX_REGISTERS];
    values[registers - 2] = Uri;
    values[registers - 1] = Resolver;
    let mut allocated = false;
    for op in setup {
        let (dst, tag) = match *op {
            Op::Const(r, 0) => (r, Zero),
            Op::Const(r, 1) => (r, One),
            Op::Move(r, src) if matches!(values[reg(src)?], Uri | Resolver) => {
                (r, values[reg(src)?])
            }
            Op::Label(r, i)
                if strings
                    .get(i as usize)
                    .is_some_and(|s| s == "_display_name") =>
            {
                (r, Name)
            }
            Op::NewProjection(dst, len) if !allocated && values[reg(len)?] == One => {
                allocated = true;
                (dst, Array)
            }
            Op::PutObject(src, array, index)
                if values[reg(src)?] == Name
                    && values[reg(array)?] == Array
                    && values[reg(index)?] == Zero =>
            {
                (array, Ready)
            }
            _ => return Err(Unsupported),
        };
        values[reg(dst)?] = tag;
    }
    let start = usize::from(*first);
    if values[..registers].get(start..start + 6)
        != Some(&[Resolver, Uri, Ready, Zero, Zero, Zero][..])
    {
        return Err(Unsupported);
    }
    values[reg(*cursor)?] = Cursor;
    Ok(Projection {
        values,
        cursor: *cursor,
    })
}

pub(in crate::dex::read) fn verify(
    ops: &[Op],
    registers: usize,
    params: usize,
    strings: &[String],
) -> Result<()> {
    let end = ops
        .iter()
        .position(|op| matches!(op, Op::Query(_)))
        .ok_or(Unsupported)?
        + 2;
    let Projection { values, cursor } = projection(
        ops.get(..end).ok_or(Unsupported)?,
        registers,
        params,
        strings,
    )?;
    let [
        Op::Const(empty, 0),
        Op::If {
            condition: 1,
            left: found,
            right: None,
            target: present,
        },
        Op::Return(Some(missing)),
        Op::Invoke {
            target: Call::Drop(DropOp::Cursor(First)),
            argc: 1,
            args: first,
        },
        Op::Result(valid),
        Op::If {
            condition: 0,
            left: check,
            right: None,
            target: close,
        },
        Op::Invoke {
            target: Call::Drop(DropOp::Cursor(Text)),
            argc: 2,
            args: text,
        },
        Op::Result(name),
        Op::Invoke {
            target: Call::Drop(DropOp::Cursor(Close)),
            argc: 1,
            args: release,
        },
        Op::Return(Some(result)),
    ] = &ops[end..]
    else {
        return Err(Unsupported);
    };
    if *found != cursor
        || *empty == cursor
        || missing != empty
        || usize::from(*present) != end + 3
        || first[0] != cursor
        || *valid == cursor
        || valid == empty
        || check != valid
        || usize::from(*close) != end + 8
        || text[0] != cursor
        || text[1] == *valid
        || (text[1] != *empty && values.get(usize::from(text[1])) != Some(&Tag::Zero))
        || name != empty
        || release[0] != cursor
        || result != name
    {
        return Err(Unsupported);
    }
    Ok(())
}

#[test]
fn byline_screen_helper_requires_the_full_granted_read_and_exact_cleanup() {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../../tests/byline/Byline.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let id = p.fragment.unwrap().document_name.unwrap();
    let method = p.methods[id].as_ref().unwrap();
    let check = |ops: &[Op]| {
        verify(
            ops,
            method.registers.into(),
            method.params.into(),
            &p.strings,
        )
    };
    check(&method.ops).unwrap();
    let call = method
        .ops
        .iter()
        .position(|op| matches!(op, Op::Query(_)))
        .unwrap();
    let n = method.ops.len();
    for (pc, op) in [
        (0, Op::Const(0, 2)),
        (call - 1, Op::Move(2, 9)),
        (call - 1, Op::Move(2, 255)),
        (call, Op::Query(2)),
        (call + 1, Op::Result(255)),
        (n - 2, Op::Nop),
        (n - 1, Op::Return(Some(8))),
    ] {
        let mut ops = method.ops.clone();
        ops[pc] = op;
        assert!(check(&ops).is_err());
    }
    for target in [Call::CopyText, Call::Local(id), Call::Drop(DropOp::Open)] {
        let mut ops = method.ops.clone();
        ops[n - 2] = Op::Invoke {
            target,
            argc: 1,
            args: [8, 0, 0, 0, 0],
        };
        assert!(check(&ops).is_err());
    }
    assert!(check(&method.ops[..n - 1]).is_err());
}
