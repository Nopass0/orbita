//! Decode and resolve the complete try table before considering any
//! instruction. The only typed pair selected here is IOException followed
//! by cleanup. Orbita errors and unlinked calls never enter a Java handler.
use super::super::super::installation::{IO, MAX_TRIES};
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Handlers {
    pub io: Option<usize>,
    pub any: usize,
}

pub(super) fn read(
    unit: &Tables<'_>,
    code: usize,
    positions: &[usize],
    ops: &[Op],
    units: usize,
) -> Result<(Vec<Option<Handlers>>, usize)> {
    let d = &unit.d;
    let count = d.u16(code + 6)?;
    if !(1..=MAX_TRIES).contains(&count)
        || positions.len() != ops.len()
        || d.word(code + 12)? != units
    {
        return Err(Bad);
    }
    let mut table = code + 16 + units * 2;
    if units % 2 != 0 {
        if d.u16(table)? != 0 {
            return Err(Bad);
        }
        table += 2;
    }
    let start = table + count * 8;
    let mut at = start;
    let leb = |cursor: &mut usize| -> Result<usize> {
        let begin = *cursor;
        let n = d.leb(cursor)?;
        if *cursor > begin + 1 && d.0[*cursor - 1] == 0 {
            return Err(Bad);
        }
        Ok(n)
    };
    let position = |pc: usize| positions.binary_search(&pc).map_err(|_| Bad);
    let target = |cursor: &mut usize| -> Result<usize> {
        let ip = position(leb(cursor)?)?;
        if !matches!(ops.get(ip), Some(Op::Startup(StartupOp::Catch(_))))
            || !matches!(
                ops.get(ip.checked_sub(1).ok_or(Bad)?),
                Some(Op::Return(_) | Op::Goto(_) | Op::Startup(StartupOp::Throw(..)))
            )
        {
            return Err(Bad);
        }
        Ok(ip)
    };
    let size = leb(&mut at)?;
    if !(1..=count).contains(&size) {
        return Err(Bad);
    }
    let mut handlers = BTreeMap::new();
    for _ in 0..size {
        let offset = at - start;
        // Canonical signed LEB128 sizes of 0 and -1.
        let arity = d.at(at, 1)?[0];
        at += 1;
        let io = match arity {
            0 => None,
            0x7f if unit.class(leb(&mut at)?)? == IO => Some(target(&mut at)?),
            _ => return Err(Error::Framework),
        };
        let any = target(&mut at)?;
        if io == Some(any) {
            return Err(Bad);
        }
        handlers.insert(offset, (Handlers { io, any }, false));
    }
    let mut previous = 0;
    let mut ranges = vec![None; ops.len()];
    for row in 0..count {
        let base = table + 8 * row;
        let pc = d.word(base)?;
        let first = position(pc)?;
        let end = pc.checked_add(d.u16(base + 4)?).ok_or(Bad)?;
        let limit = position(end)?;
        if first < previous || first >= limit || first < 2 {
            return Err(Bad);
        }
        previous = limit;
        let (entry, used) = handlers.get_mut(&d.u16(base + 6)?).ok_or(Bad)?;
        *used = true;
        // Only D8's final move-exception, monitor-exit, throw cleanup
        // can protect its own release. No native failure is retried here.
        if entry.io.is_some_and(|io| io < limit)
            || (entry.any < limit
                && !(entry.any + 3 == ops.len() && limit == entry.any + 2 && entry.io.is_none()))
        {
            return Err(Bad);
        }
        ranges[first..limit].fill(Some(*entry));
    }
    if handlers.values().any(|(_, used)| !used) {
        return Err(Bad);
    }
    Ok((ranges, at))
}

#[cfg(test)]
mod tests {
    use super::super::super::super::File;
    use super::*;

    // Every offset here belongs to a small standalone try-table fixture.
    // No Android package or signed fixture is edited.
    #[test]
    fn protected_boundaries_and_typed_cleanup_are_canonical() {
        let mut ops = [Op::Nop; 12];
        ops[5] = Op::Return(None);
        ops[6] = Op::Startup(StartupOp::Catch(1));
        ops[8] = Op::Startup(StartupOp::Throw(1, 8));
        ops[9] = Op::Startup(StartupOp::Catch(2));
        ops[10] = Op::Monitor {
            enter: false,
            register: 0,
        };
        ops[11] = Op::Startup(StartupOp::Throw(2, 11));
        let positions: Vec<_> = (0..12).collect();
        let mut bytes = vec![0; 40];
        bytes[6] = 2;
        bytes[12] = 12;
        bytes.extend_from_slice(&[2, 0, 0, 0, 3, 0, 1, 0, 7, 0, 0, 0, 4, 0, 5, 0]);
        bytes.extend_from_slice(&[2, 0x7f, 0, 6, 9, 0, 9]);
        let parse = |src: &[u8], ty: &str| {
            let unit = Tables {
                d: File(src),
                strings: vec![ty.into()],
                types: vec![0],
                protos: vec![],
                widths: vec![],
                methods: vec![],
            };
            read(&unit, 0, &positions, &ops, 12)
        };
        let (real, end) = parse(&bytes, IO).unwrap();
        assert_eq!(end, bytes.len());
        assert_eq!(
            real[2],
            Some(Handlers {
                io: Some(6),
                any: 9
            })
        );
        assert_eq!(real[4], real[2]);
        assert_eq!(real[5], None);
        assert_eq!(real[10], Some(Handlers { io: None, any: 9 }));
        assert_eq!(real[11], None);
        assert!(parse(&bytes, "Ljava/lang/Exception;").is_err());
        for n in 0..bytes.len() {
            assert!(parse(&bytes[..n], IO).is_err());
        }
        for (offset, replacement) in [
            (6, 0),
            (6, 17),
            (12, 11),
            (40, 1),
            (44, 0),
            (44, 5),
            (46, 2),
            (48, 4),
            (52, 3),
            (54, 1),
            (56, 0),
            (56, 3),
            (57, 1),
            (58, 1),
            (59, 7),
            (59, 9),
            (60, 8),
            (61, 0x7f),
            (62, 6),
        ] {
            let mut bad = bytes.clone();
            bad[offset] = replacement;
            assert!(parse(&bad, IO).is_err(), "offset {offset}");
        }
        let mut extended = bytes;
        extended.splice(56..57, [0x82, 0]);
        assert!(parse(&extended, IO).is_err());
    }
}
