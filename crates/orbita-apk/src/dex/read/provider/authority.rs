//! A private provider may reject missing metadata or a placeholder authority.
//! The DEX contains the comparison, branches and both exception constructors.
//! Only the inherited attachInfo can connect a Context and enter onCreate.
use super::*;

#[cfg(test)]
mod tests;

const CHECK: &str = "(Ljava/lang/Object;Ljava/lang/String;)V";
const FAIL: &str = "(Ljava/lang/String;)V";

pub(in crate::dex::read) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    ((owner, name, ty) == ("Landroid/content/pm/ProviderInfo;", "authority", STRING))
        .then_some(Field::ProviderAuthority)
}

pub(super) fn attach(registers: usize, ops: &[Op]) -> Result<(usize, usize)> {
    let incoming = u8::try_from(registers.checked_sub(3).ok_or(Bad)?).map_err(|_| Bad)?;
    let [
        Op::Label(message, _),
        Op::Invoke {
            target: Call::Local(check),
            argc: 2,
            args: check_args,
        },
        Op::Label(label, _),
        Op::ProviderAuthority { dst, actor },
        Op::Invoke {
            target: Call::ContentEquals,
            argc: 2,
            args: compare,
        },
        Op::Result(result),
        Op::If {
            condition,
            left,
            right: None,
            target,
        },
        rest @ ..,
    ] = ops
    else {
        return Err(Error::Framework);
    };
    let (base, rejected) = match (*condition, *target) {
        (0, 10) if rest.len() == 5 => (&rest[3..], &rest[..3]),
        (1, 9) if rest.len() == 5 => (&rest[..2], &rest[2..]),
        _ => return Err(Bad),
    };
    let [
        Op::Invoke {
            target: Call::ProviderAttach,
            argc: 3,
            args,
        },
        Op::Return(None),
    ] = base
    else {
        return Err(Bad);
    };
    let [
        Op::Label(warning, _),
        Op::Invoke {
            target: Call::Local(fail),
            argc: 1,
            args: error,
        },
        Op::Return(None),
    ] = rejected
    else {
        return Err(Bad);
    };
    // None of the temporaries may overwrite the incoming receiver,
    // context or metadata on the successful path. Rejection is terminal.
    if [message, label, dst, result]
        .iter()
        .any(|r| **r >= incoming)
        || check_args[..2] != [incoming + 2, *message]
        || *actor != incoming + 2
        || dst == label
        || compare[..2] != [*label, *dst]
        || left != result
        || args[..3] != [incoming, incoming + 1, incoming + 2]
        || *warning != error[0]
        || check == fail
    {
        return Err(Bad);
    }
    Ok((*check, *fail))
}

fn missing(ops: &[Op]) -> Result<usize> {
    // D8 and R8 order the non-null return and the failure branch differently.
    let op = match ops {
        [
            Op::If {
                left: 0,
                right: None,
                condition: 1,
                target: 2,
            },
            call,
            Op::Return(None),
        ] => call,
        [
            Op::If {
                left: 0,
                right: None,
                condition: 0,
                target: 2,
            },
            Op::Return(None),
            call,
            Op::Return(None),
        ] => call,
        _ => return Err(Bad),
    };
    let Op::Invoke {
        target: Call::Local(id),
        argc: 1,
        args,
    } = op
    else {
        return Err(Bad);
    };
    if args[0] != 1 {
        return Err(Bad);
    }
    Ok(*id)
}

pub(super) fn failure(registers: usize, ops: &[Op]) -> Result<ProviderFailure> {
    let [
        Op::NewFailure(0, kind),
        Op::Invoke {
            target: Call::FailureInit(actual),
            argc: 2,
            args,
        },
        Op::ThrowFailure(0),
    ] = ops
    else {
        return Err(Bad);
    };
    if registers != 2 || kind != actual || args[..2] != [0, 1] {
        return Err(Bad);
    }
    Ok(*kind)
}

// Deferred until relocation so the IDs belong to the same namespace,
// even when methods in different DEX files share a local number.
pub(in crate::dex::read) fn verify(
    entry: Option<usize>,
    methods: &[Option<Method>],
    registry: &registry::Registry<'_>,
) -> Result<usize> {
    let method = |id: usize, params: u8| -> Result<&Method> {
        let m = methods.get(id).and_then(Option::as_ref).ok_or(Bad)?;
        if m.guard.is_some() || m.pairs != 0 || m.params != params {
            return Err(Bad);
        }
        Ok(m)
    };
    let mut steps = 0;
    let graph = if let Some(id) = entry {
        let body = method(id, 3)?;
        let (check, invalid) = attach(usize::from(body.registers), &body.ops)?;
        let guard = method(check, 2)?;
        if guard.registers != 2 || !registry.helper(check, CHECK) {
            return Err(Bad);
        }
        let null = missing(&guard.ops)?;
        steps = body.ops.len() + guard.ops.len();
        for (slot, kind) in [
            (null, ProviderFailure::Null),
            (invalid, ProviderFailure::State),
        ] {
            let m = method(slot, 1)?;
            if !registry.helper(slot, FAIL) || failure(usize::from(m.registers), &m.ops)? != kind {
                return Err(Bad);
            }
            steps += m.ops.len();
        }
        Some((id, check, invalid, null))
    } else {
        None
    };
    // Every failure body was already checked to begin with new-instance.
    // Reject stray bodies and edges from ordinary methods into these guards.
    for (id, m) in methods.iter().enumerate() {
        let Some(m) = m else {
            continue;
        };
        if matches!(m.ops.first(), Some(Op::NewFailure(..)))
            && !graph.is_some_and(|(_, _, invalid, null)| id == invalid || id == null)
        {
            return Err(Bad);
        }
        let Some((entry, check, invalid, null)) = graph else {
            continue;
        };
        for op in &m.ops {
            if let Op::Invoke {
                target: Call::Local(target),
                ..
            } = *op
                && ((target == check || target == invalid) && id != entry
                    || target == null && id != check)
            {
                return Err(Bad);
            }
        }
    }
    Ok(steps)
}
