//! Verify a bounded, forward-only construction path in Activity.onCreate.
//! The compiler already resolved every NewFragment and directed constructor
//! to the same public, final class in this DEX. Prove the corresponding
//! receiver survives to replace, including both forms emitted by D8.
use super::*;

const LIMIT: usize = 24;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Empty,
    New(u8),
    Ready(u8),
    Begun(u8),
    Replaced,
    Committed,
}

fn reach(entries: &mut [Option<State>], pc: usize, state: State) -> Result<()> {
    let entry = entries.get_mut(pc).ok_or(Unsupported)?;
    if entry.is_some_and(|old| old != state) {
        return Err(Unsupported);
    }
    *entry = Some(state);
    Ok(())
}

pub(super) fn check(ops: &[Op], guarded: bool) -> Result<()> {
    use FragmentOp::*;
    use State::*;
    let start = ops
        .iter()
        .position(|op| matches!(op, Op::NewFragment(_)))
        .ok_or(Unsupported)?;
    let path = &ops[start..];
    if guarded || path.len() > LIMIT || !matches!(path.last(), Some(Op::Return(None))) {
        return Err(Unsupported);
    }
    let mut entries = [None; LIMIT];
    let entries = &mut entries[..path.len()];
    reach(entries, 0, Empty)?;
    for op in &ops[..start] {
        if matches!(op, Op::Invoke { target: Call::Fragment(kind), .. } if *kind != Manager) {
            return Err(Unsupported);
        }
        if let Some(target) = op.branch_target().map(usize::from)
            && target >= start
        {
            // The null saved-state check may bypass the entire transaction.
            // On a fresh launch the scheduler still requires a real commit.
            if !matches!(op, Op::If { .. }) {
                return Err(Unsupported);
            }
            if target == ops.len() - 1 {
                continue;
            }
            if !matches!(ops.get(target), Some(Op::NewFragment(_))) {
                return Err(Unsupported);
            }
            reach(entries, target - start, Empty)?;
        }
    }
    for (pc, &op) in path.iter().enumerate() {
        let state = entries[pc].ok_or(Unsupported)?;
        if let Some(target) = op.branch_target().map(usize::from) {
            if target <= start + pc {
                return Err(Unsupported);
            }
            match (state, op) {
                (New(r), Op::If { left, right, .. }) if left != r && right != Some(r) => {
                    reach(entries, target - start, state)?;
                }
                (Ready(_), Op::Goto(_)) => {
                    reach(entries, target - start, state)?;
                    continue;
                }
                _ => return Err(Unsupported),
            }
        }
        let next = match (state, op) {
            (Empty, Op::NewFragment(r)) => New(r),
            (New(_), Op::If { .. }) => state,
            (
                New(r),
                Op::Invoke {
                    target: Call::Fragment(Init),
                    argc: 1,
                    args,
                },
            ) if args[0] == r => Ready(r),
            (
                Ready(r),
                Op::Invoke {
                    target: Call::Fragment(SetArguments),
                    argc: 2,
                    args,
                },
            ) if args[0] == r && args[1] != r => state,
            (
                Ready(r),
                Op::Invoke {
                    target: Call::Fragment(Begin),
                    argc: 1,
                    args,
                },
            ) if args[0] != r => Begun(r),
            (Begun(r), Op::Result(dst) | Op::Const(dst, _) | Op::Label(dst, _)) if dst != r => {
                state
            }
            (
                Begun(r),
                Op::Invoke {
                    target: Call::Fragment(Replace),
                    argc: 4,
                    args,
                },
            ) if args[2] == r && ![args[0], args[1], args[3]].contains(&r) => Replaced,
            (Replaced, Op::Result(_)) => state,
            (
                Replaced,
                Op::Invoke {
                    target: Call::Fragment(Commit),
                    argc: 1,
                    ..
                },
            ) => Committed,
            (Committed, Op::Return(None)) if pc + 1 == path.len() => return Ok(()),
            _ => return Err(Unsupported),
        };
        reach(entries, pc + 1, next)?;
    }
    Err(Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use FragmentOp::*;

    #[test]
    fn choice_screen_binds_either_constructor_to_one_unchanged_replace_receiver() {
        let call = |op, args: &[u8]| {
            let mut regs = [0; 5];
            regs[..args.len()].copy_from_slice(args);
            Op::Invoke {
                target: Call::Fragment(op),
                argc: args.len() as u8,
                args: regs,
            }
        };
        let branch = |target| Op::If {
            left: 0,
            right: None,
            condition: 0,
            target,
        };
        // Unit operations matching the two-site form. In the SDK sample,
        // D8 hoists one shared allocation before the conditional instead.
        let valid = [
            branch(5),
            Op::NewFragment(1),
            call(Init, &[1]),
            call(SetArguments, &[1, 0]),
            Op::Goto(7),
            Op::NewFragment(1),
            call(Init, &[1]),
            call(Begin, &[4]),
            Op::Result(4),
            Op::Const(0, 42),
            Op::Label(2, 0),
            call(Replace, &[4, 0, 1, 2]),
            Op::Result(4),
            call(Commit, &[4]),
            Op::Return(None),
        ];
        assert!(check(&valid, false).is_ok());
        assert!(check(&valid, true).is_err());
        for (at, op) in [
            (0, branch(6)),        // skip the allocation
            (0, branch(7)),        // skip the constructor
            (0, branch(12)),       // enter inside the transaction
            (2, call(Init, &[4])), // wrong receiver
            (3, call(SetArguments, &[4, 0])),
            (4, Op::Goto(1)), // cycle
            (4, Op::Goto(5)), // repeated allocation
            (4, Op::Goto(6)), // repeated initialization
            (5, Op::NewFragment(3)),
            (6, call(Init, &[3])),
            (8, Op::Result(1)), // clobber the page
            (9, Op::Const(1, 42)),
            (10, Op::Label(1, 0)),
            (11, call(Replace, &[4, 0, 3, 2])),
            (13, call(Begin, &[4])),
        ] {
            let mut damaged = valid;
            damaged[at] = op;
            assert!(check(&damaged, false).is_err());
        }
    }
}
