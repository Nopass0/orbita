//! The platform inflates this Fragment from one settings XML resource.
//! A public Preference handle designates a row of this creation only.
use super::*;
use FragmentOp::*;

impl Definition {
    pub(in crate::dex::read) fn permits(&self, owner: &str, op: FragmentOp) -> bool {
        match op {
            BaseInit | Create | Created | Resume => {
                owner == if self.settings { SETTINGS } else { CLASS }
            }
            HostActivity | HostResources => owner == CLASS || self.settings && owner == SETTINGS,
            AddPreferences | FindPreference | RemovePreference | SetSummary
            | SetPreferenceClick | OpenLink => self.settings,
            Manager | Begin | Replace | Commit => true,
            _ => !self.settings,
        }
    }
}

impl Fragment {
    // Recover the single literal before addPreferencesFromResource from
    // the verified method. No class lookup, ZIP re-open or DEX decode.
    pub(crate) fn settings_xml(&self, p: &Program) -> Result<Option<u32>> {
        if self.view.is_some() {
            return Ok(None);
        }
        Ok(Some(self.settings_prefix(p)?.1))
    }

    pub(crate) fn preference_base(&self, p: &Program) -> Result<usize> {
        Ok(self.settings_prefix(p)?.0 - 2)
    }

    fn settings_prefix(&self, p: &Program) -> Result<(usize, u32)> {
        let method = p
            .methods
            .get(self.create.ok_or(Bad)?)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        prefix(
            &method.ops,
            usize::from(method.registers),
            usize::from(method.params),
        )
    }
}

// Only the verified super call precedes this body. Preserve the Fragment
// and its detached root. A null check may end the callback, never jump over
// a constructor or transfer control to a different block. The service also
// verifies the receiver, phase and ownership on each call.
pub(in crate::dex::read) fn prepare(
    kind: FragmentOp,
    body: &[Op],
    receiver: usize,
    params: usize,
    guarded: bool,
) -> Result<()> {
    let view = kind == Created;
    if guarded || body.len() > 32 || params != if view { 3 } else { 1 } {
        return Err(Unsupported);
    }
    let local = |r: u8| usize::from(r) != receiver && (!view || usize::from(r) != receiver + 1);
    let mut pc = 0;
    while let Some(op) = body.get(pc) {
        pc += 1;
        match op {
            Op::NewTyped(r) if view && local(*r) => {
                if !matches!(body.get(pc), Some(Op::Invoke { target: Call::TypedInit, argc: 1, args }) if args[0] == *r)
                {
                    return Err(Unsupported);
                }
                pc += 1;
            }
            Op::Const(r, _) | Op::Result(r) | Op::Label(r, _) if local(*r) => {}
            Op::If {
                condition: 0 | 1,
                right: None,
                target,
                ..
            } if usize::from(*target) == body.len() + 1 => {}
            Op::Invoke {
                target: Call::Fragment(HostActivity | HostResources),
                args,
                argc: 1,
            } if usize::from(args[0]) == receiver => {}
            Op::Invoke {
                target:
                    Call::Display(
                        DisplayOp::Theme
                        | DisplayOp::ResolveAttribute
                        | DisplayOp::PixelSize
                        | DisplayOp::PixelOffset,
                    ),
                ..
            } if view => {}
            Op::DisplayRead {
                dst,
                member: Attribute::ResourceId,
                ..
            } if view && local(*dst) => {}
            Op::Invoke {
                target: Call::SetPadding,
                args,
                argc: 5,
            } if view && usize::from(args[0]) == receiver + 1 => {}
            Op::Invoke {
                target: Call::SetTitle,
                argc: 2,
                ..
            } if kind == Resume => {}
            _ => return Err(Unsupported),
        }
    }
    Ok(())
}

fn prefix(ops: &[Op], registers: usize, params: usize) -> Result<(usize, u32)> {
    let receiver = registers.checked_sub(params).ok_or(Bad)?;
    // R8 may initialize primitive locals before invoke-super. No receiver
    // or Bundle register can change and no service may run before it.
    let n = ops
        .iter()
        .take_while(|op| {
            matches!(
                op, Op::Const(dst, 0 | 1) if usize::from(*dst) < receiver
            )
        })
        .count();
    let [
        Op::Invoke {
            target: Call::Fragment(Create),
            argc: 2,
            args: base,
        },
        Op::Const(id, xml),
        Op::Invoke {
            target: Call::Fragment(AddPreferences),
            argc: 2,
            args: add,
        },
        ..,
    ] = &ops[n..]
    else {
        return Err(Unsupported);
    };
    if n > 2
        || params != 2
        || usize::from(base[0]) != receiver
        || usize::from(base[1]) != receiver + 1
        || base[0] == *id
        || add[..2] != [base[0], *id]
        || *xml as u32 >> 24 != 0x7f
    {
        return Err(Unsupported);
    }
    Ok((n + 3, *xml as u32))
}

pub(super) fn creation(ops: &[Op], registers: usize, params: usize, guarded: bool) -> Result<()> {
    if guarded || ops.len() > 96 || !matches!(ops.last(), Some(Op::Return(None))) {
        return Err(Unsupported);
    }
    setup(&ops[..ops.len() - 1], registers, params)
}

pub(in crate::dex::read) fn setup(ops: &[Op], registers: usize, params: usize) -> Result<()> {
    let (start, _) = prefix(ops, registers, params)?;
    let receiver = registers - params;
    let mut next = start;
    for (pc, op) in ops.iter().enumerate().skip(start) {
        if pc < next {
            continue;
        }
        match op {
            Op::Const(r, _) | Op::Label(r, _) | Op::Result(r) | Op::CategoryCast(r)
                if usize::from(*r) != receiver =>
            {
                ()
            }
            Op::If { target, .. }
                if (pc + 1..=ops.len()).contains(&usize::from(*target))
                    && !matches!(
                        ops.get(usize::from(*target)),
                        Some(
                            Op::Result(_)
                                | Op::Invoke {
                                    target: Call::ListenerInit(_)
                                        | Call::Fragment(SetPreferenceClick),
                                    ..
                                }
                        )
                    ) =>
            {
                ()
            }
            Op::NewListener(slot, init) => {
                // The whole bind is straight-line. No branch may land in
                // the constructor or attach an uninitialized listener.
                let [
                    Op::Invoke {
                        target: Call::ListenerInit(id),
                        argc: 2,
                        args,
                    },
                    Op::Invoke {
                        target: Call::Fragment(SetPreferenceClick),
                        argc: 2,
                        args: bind,
                    },
                    ..,
                ] = &ops[pc + 1..]
                else {
                    return Err(Unsupported);
                };
                if id != init
                    || usize::from(*slot) == receiver
                    || args[0] != *slot
                    || usize::from(args[1]) != receiver
                    || bind[0] == *slot
                    || usize::from(bind[0]) == receiver
                    || bind[1] != *slot
                {
                    return Err(Unsupported);
                }
                next = pc + 3;
            }
            Op::Invoke {
                target: Call::Fragment(FindPreference),
                argc: 2,
                args,
            } if usize::from(args[0]) == receiver => (),
            Op::Invoke {
                target: Call::Fragment(RemovePreference | SetSummary),
                argc: 2,
                args,
            } if usize::from(args[0]) != receiver && usize::from(args[1]) != receiver => (),
            _ => return Err(Unsupported),
        }
    }
    Ok(())
}
