//! Deliberately narrow exception support for the platform's read-only
//! content stream. No general throw, rethrow, nested try or catch-all.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::dex) struct Pending {
    first: usize,
    limit: usize,
    pub(in crate::dex) handler: usize,
    kind: IoKind,
}

pub(super) fn parse(d: &File<'_>, code: usize, words: usize, types: &[&str]) -> Result<Pending> {
    let mut at = code
        .checked_add(words.checked_mul(2).ok_or(Bad)?)
        .ok_or(Bad)?;
    if words % 2 != 0 {
        if d.u16(at)? != 0 {
            return Err(Bad);
        }
        at += 2;
    }
    // One try_item, followed by canonical uleb128(1), sleb128(1) and one
    // type/address pair. A negative signed count includes a catch-all.
    d.at(at, 10)?;
    let first = d.word(at)?;
    let limit = first.checked_add(d.u16(at + 4)?).ok_or(Bad)?;
    if first >= limit || limit >= words || d.u16(at + 6)? != 1 {
        return Err(Bad);
    }
    if d.at(at + 8, 2)? != [1, 1] {
        return Err(Error::Version);
    }
    at += 10;
    let leb = |p: &mut usize| -> Result<usize> {
        let start = *p;
        let value = d.leb(p)?;
        if *p - start > 1 && d.0[*p - 1] == 0 {
            return Err(Bad);
        }
        Ok(value)
    };
    let kind = match *types.get(leb(&mut at)?).ok_or(Bad)? {
        "Ljava/io/IOException;" => IoKind::Io,
        "Ljava/io/FileNotFoundException;" => IoKind::Missing,
        _ => return Err(Error::Version),
    };
    let handler = leb(&mut at)?;
    if handler < limit || handler >= words {
        return Err(Bad);
    }
    Ok(Pending {
        first,
        limit,
        handler,
        kind,
    })
}

impl Pending {
    pub(in crate::dex) fn resolve(self, starts: &[u16], ops: &[Op]) -> Result<IoGuard> {
        let start = |index: usize| {
            starts
                .get(index)
                .copied()
                .filter(|&v| v != u16::MAX)
                .ok_or(Bad)
        };
        let first = start(self.first)?;
        let limit = start(self.limit)?;
        let handler = start(self.handler)?;
        let id = usize::from(handler);
        if first >= limit
            || limit > handler
            || id == 0
            || !matches!(ops.get(id - 1), Some(Op::Return(_) | Op::Goto(_)))
        {
            return Err(Bad);
        }
        let Some(Op::DiscardException(dst)) = ops.get(id) else {
            return Err(Bad);
        };
        let width = match (ops.get(id + 1), ops.get(id + 2)) {
            // D8 often keeps false in an existing register. It is checked
            // for the exact integer value before returning at runtime.
            // A void Activity result callback may discard the exception
            // and return immediately, with no additional side effects.
            (Some(Op::Return(None)), _)
                if !ops.iter().any(|op| matches!(op, Op::Return(Some(_)))) =>
            {
                2
            }
            (Some(Op::Return(Some(reg))), _) if reg != dst => 2,
            (Some(Op::Const(reg, 0)), Some(Op::Return(Some(value)))) if reg == value => 3,
            _ => return Err(Error::Version),
        };
        for op in ops {
            if let Op::Goto(to) | Op::If { target: to, .. } = op
                && (id..id + width).contains(&usize::from(*to))
            {
                return Err(Bad);
            }
        }
        let protected = ops.get(usize::from(first)..usize::from(limit)).ok_or(Bad)?;
        if !protected.iter().any(|op| {
            matches!(
                op,
                Op::Invoke {
                    target: Call::Drop(
                        DropOp::Open | DropOp::Read | DropOp::Available | DropOp::Close
                    ),
                    ..
                }
            )
        }) {
            return Err(Error::Version);
        }
        Ok(IoGuard {
            first,
            limit,
            handler,
            kind: self.kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const IO: &str = "Ljava/io/IOException;";
    const MISSING: &str = "Ljava/io/FileNotFoundException;";

    fn table() -> [u8; 20] {
        // 4 code units followed by one [0,1) try and a handler at code unit 2.
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 2]
    }

    #[test]
    fn only_a_single_canonical_typed_forward_handler_is_accepted() {
        let raw = table();
        let io = parse(&File(&raw), 0, 4, &[IO]).unwrap();
        assert!(io.kind == IoKind::Io);
        assert!(parse(&File(&raw), 0, 4, &[MISSING]).unwrap().kind == IoKind::Missing);
        for ty in [
            "Ljava/lang/Exception;",
            "Ljava/lang/Throwable;",
            "Llocal/IOException;",
            "I",
            "",
        ] {
            assert!(parse(&File(&raw), 0, 4, &[ty]).is_err());
        }
        for end in 0..raw.len() {
            assert!(parse(&File(&raw[..end]), 0, 4, &[IO]).is_err());
        }
        for (offset, value) in [
            (8, 2),
            (8, 4),
            (12, 0),
            (12, 4),
            (14, 0),
            (14, 2),
            (16, 2),
            (16, 0),
            (17, 0),
            (17, 2),
            (17, 127),
            (18, 1),
            (19, 0),
            (19, 4),
        ] {
            let mut bytes = table();
            bytes[offset] = value;
            assert!(
                parse(&File(&bytes), 0, 4, &[IO]).is_err(),
                "{offset} {value}"
            );
        }
        let mut overlong = raw.to_vec();
        overlong.splice(18..19, [128, 0]);
        assert!(parse(&File(&overlong), 0, 4, &[IO]).is_err());
        let mut odd = raw.to_vec();
        odd.splice(8..8, [0, 0, 1, 0]);
        assert!(parse(&File(&odd), 0, 5, &[IO]).is_err());
    }

    fn invoke() -> Op {
        Op::Invoke {
            target: Call::Drop(DropOp::Read),
            argc: 1,
            args: [0; 5],
        }
    }
    #[test]
    fn normal_control_flow_cannot_enter_or_fall_through_a_failure_handler() {
        let pending = parse(&File(&table()), 0, 4, &[IO]).unwrap();
        let starts = [0, 1, 2, 3];
        let valid = [
            invoke(),
            Op::Return(Some(0)),
            Op::DiscardException(1),
            Op::Return(Some(0)),
        ];
        let mut void_callback = valid;
        void_callback[1] = Op::Return(None);
        void_callback[3] = Op::Return(None);
        assert!(pending.resolve(&starts, &void_callback).is_ok());
        let guard = pending.resolve(&starts, &valid).unwrap();
        assert!(guard.catches(0, IoKind::Io));
        assert!(guard.catches(0, IoKind::Missing));
        assert!(!guard.catches(1, IoKind::Io));
        assert!(!guard.catches(2, IoKind::Missing));
        for (index, op) in [
            (0, Op::Nop),
            (1, Op::Nop),
            (1, Op::Goto(2)),
            (1, Op::Goto(3)),
            (2, Op::Const(0, 0)),
            (2, Op::DiscardException(0)),
            (3, Op::Return(None)),
            (3, Op::Goto(1)),
            (3, Op::Const(0, 1)),
        ] {
            let mut code = valid;
            code[index] = op;
            assert!(pending.resolve(&starts, &code).is_err());
        }
        for word in 0..3 {
            let mut bad = starts;
            bad[word] = u16::MAX;
            assert!(pending.resolve(&bad, &valid).is_err());
        }
    }
}
