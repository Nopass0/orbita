//! A D8 synchronized block in a void Activity view callback.
//!
//! Only the canonical pair of catch-all ranges is admitted. The handler
//! releases exactly the same monitor and immediately rethrows. Folding that
//! cleanup into the event-scoped native lock is sound because no application
//! catch, callback or branch can run inside the block.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(in crate::dex) struct Pending {
    enter: usize,
    exit: usize,
    pub(in crate::dex) handler: usize,
    lock: u8,
}

pub(super) fn parse(d: &File<'_>, start: usize, count: usize, registers: usize) -> Result<Pending> {
    let raw = |pc: usize| -> Result<usize> {
        if pc >= count {
            return Err(Bad);
        }
        d.u16(
            start
                .checked_add(pc.checked_mul(2).ok_or(Bad)?)
                .ok_or(Bad)?,
        )
    };
    let mut at = start
        .checked_add(count.checked_mul(2).ok_or(Bad)?)
        .ok_or(Bad)?;
    if count % 2 != 0 {
        if d.u16(at)? != 0 {
            return Err(Bad);
        }
        at += 2;
    }
    // One catch-all. Both protected ranges use its canonical offset 1.
    d.at(at, 18)?;
    let first = d.word(at)?;
    let enter = first.checked_sub(1).ok_or(Bad)?;
    let limit = first.checked_add(d.u16(at + 4)?).ok_or(Bad)?;
    let exit = limit.checked_sub(1).ok_or(Bad)?;
    let second = d.word(at + 8)?;
    if first >= exit
        || d.u16(at + 6)? != 1
        || d.u16(at + 12)? != 1
        || d.u16(at + 14)? != 1
        || d.at(at + 16, 2)? != [1, 0]
    {
        return Err(Bad);
    }
    at += 18;
    let begin = at;
    let handler = d.leb(&mut at)?;
    if (at > begin + 1 && d.0[at - 1] == 0)
        || handler.checked_add(3) != Some(count)
        || handler <= limit
        || second != handler + 1
    {
        return Err(Bad);
    }
    let acquire = raw(enter)?;
    let release = raw(exit)?;
    let caught = raw(handler)?;
    if acquire & 255 != 0x1d
        || acquire >> 8 >= registers
        || release != acquire + 1
        || raw(handler + 1)? != release
        || caught & 255 != 0x0d
        || caught >> 8 >= registers
        || caught >> 8 == acquire >> 8
        || raw(handler + 2)? != ((caught & 0xff00) | 0x27)
        || raw(handler - 1)? != 0x0e
    {
        return Err(Bad);
    }
    Ok(Pending {
        enter,
        exit,
        handler,
        lock: (acquire >> 8) as u8,
    })
}

impl Pending {
    pub(in crate::dex) fn resolve(
        self,
        starts: &[u16],
        ops: &[Op],
        fields: &[Field],
        registers: u8,
        words: &[u8],
    ) -> Result<()> {
        let index = |pc| -> Result<usize> {
            let id = *starts.get(pc).ok_or(Bad)?;
            if id == u16::MAX {
                return Err(Bad);
            }
            Ok(usize::from(id))
        };
        let enter = index(self.enter)?;
        let exit = index(self.exit)?;
        let source = self.enter.checked_sub(2).ok_or(Bad)?;
        let lock = self.lock;
        // A live Activity field supplies the receiver. No cast, interface
        // declaration or integer value can manufacture a set handle.
        let Some(&Op::Field {
            store: false,
            register,
            actor,
            field,
        }) = ops.get(index(source)?)
        else {
            return Err(Bad);
        };
        if words.get(source * 2) != Some(&0x54)
            || register != lock
            || actor.checked_add(2) != Some(registers)
            || fields.get(usize::from(field)) != Some(&Field::Group(GroupKind::HashSet))
            || !matches!(ops.last(), Some(Op::Return(None)))
        {
            return Err(Bad);
        }
        // The verifier and both native emitters see the normal path,
        // including the two monitor service sites. The terminal handler was
        // verified above and is unreachable from normal control flow.
        for (ip, op) in ops.iter().enumerate() {
            if let Some(target) = op.branch_target()
                && (ip <= exit || usize::from(target) <= exit)
            {
                return Err(Bad);
            }
            match *op {
                Op::Monitor {
                    enter: take,
                    register: reg,
                } if reg == lock && ip == if take { enter } else { exit } => {}
                Op::Monitor { .. } => return Err(Bad),
                _ if ip == enter || ip == exit => return Err(Bad),
                _ => {}
            }
        }
        let body = ops.get(enter + 1..exit).ok_or(Bad)?;
        let mut invoked = false;
        for &op in body {
            match op {
                Op::Label(dst, _) | Op::Result(dst) | Op::Const(dst, 0) if dst != lock => {}
                Op::Invoke {
                    target: Call::Group(GroupOp::SetInterface(_) | GroupOp::SetVirtual(_)),
                    args,
                    ..
                } if args[0] == lock => invoked = true,
                _ => return Err(Error::Framework),
            }
        }
        if !invoked {
            return Err(Bad);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APK: &[u8] = include_bytes!("../../../tests/members/Members.apk");

    #[test]
    fn signed_members_monitor_requires_both_protected_ranges_and_exact_rethrow() {
        let bytes = crate::Archive::open(APK)
            .unwrap()
            .extract("classes.dex", 65536)
            .unwrap()
            .unwrap();
        // This private copy is only for the structural reader. The package
        // is verified separately and never runs in the host test.
        for code in [0x248, 0x2a0] {
            let body = &bytes[code + 16..code + 16 + 71];
            let read = |bytes: &[u8]| parse(&File(bytes), 0, 26, 3);
            let m = read(body).unwrap();
            assert_eq!((m.enter, m.exit, m.handler, m.lock), (2, 9, 23, 2));
            for (offset, replacement) in [
                (4, 0x1c),
                (19, 1),
                (44, 0),
                (46, 0),
                (47, 2),
                (48, 0x1d),
                (49, 1),
                (50, 0),
                (51, 1),
                (52, 2),
                (56, 6),
                (58, 2),
                (60, 23),
                (64, 2),
                (66, 0),
                (68, 2),
                (69, 1),
                (70, 22),
            ] {
                let mut bad = body.to_vec();
                bad[offset] = replacement;
                assert!(read(&bad).is_err(), "offset {offset}");
            }
            for len in 0..body.len() {
                assert!(read(&body[..len]).is_err());
            }
            let mut bad = body.to_vec();
            bad[70] |= 0x80;
            bad.push(0);
            assert!(read(&bad).is_err());
        }
    }

    #[test]
    fn signed_members_monitor_rejects_unrelated_receivers_calls_branches_and_writes() {
        let package = crate::Package::inspect(APK.to_vec()).unwrap();
        package.installable().unwrap();
        let p = package.program.as_ref().unwrap();
        let id = p.xml_clicks[&p.screens[&p.entry].init]["add"];
        let ops = &p.methods[id].as_ref().unwrap().ops;
        let dex = crate::Archive::open(APK)
            .unwrap()
            .extract("classes.dex", 65536)
            .unwrap()
            .unwrap();
        let start = 0x248 + 16;
        let region = parse(&File(&dex), start, 26, 3).unwrap();
        let mut starts = [u16::MAX; 23];
        for (i, pc) in [0, 2, 3, 5, 8, 9, 10, 12, 14, 16, 17, 19, 22]
            .into_iter()
            .enumerate()
        {
            starts[pc] = i as u16;
        }
        let check =
            |ops: &[Op]| region.resolve(&starts, ops, &p.fields, 3, &dex[start..start + 46]);
        assert!(check(ops).is_ok());
        let Op::Invoke {
            target,
            argc,
            mut args,
        } = ops[3]
        else {
            panic!()
        };
        args[0] = 0;
        for (i, bad) in [
            (
                1,
                Op::Monitor {
                    enter: false,
                    register: 2,
                },
            ),
            (2, Op::Label(2, 1)),
            (3, Op::Invoke { target, argc, args }),
            (
                3,
                Op::Invoke {
                    target: Call::GetClassLoader,
                    argc: 1,
                    args,
                },
            ),
            (
                3,
                Op::Monitor {
                    enter: true,
                    register: 2,
                },
            ),
            (4, Op::Result(2)),
            (
                5,
                Op::Monitor {
                    enter: false,
                    register: 1,
                },
            ),
            (
                6,
                Op::Monitor {
                    enter: false,
                    register: 2,
                },
            ),
            (8, Op::Goto(1)),
            (8, Op::Goto(3)),
            (8, Op::Goto(5)),
        ] {
            let mut wrong = ops.clone();
            wrong[i] = bad;
            assert!(check(&wrong).is_err(), "{i} {bad:?}");
        }
    }
}
