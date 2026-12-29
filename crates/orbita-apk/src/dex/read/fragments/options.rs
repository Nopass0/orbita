//! Declaration, inflation and user selection have different authority.
//! The latter can only update this page's labels and item visibility.
use super::*;
use FragmentOp::*;

pub(super) fn enable(receiver: usize, ops: &[Op], has_menu: bool) -> Result<()> {
    match ops {
        [] if !has_menu => Ok(()),
        [
            Op::Const(reg, 1),
            Op::Invoke {
                target: Call::Fragment(HasOptions),
                argc: 2,
                args,
                ..
            },
        ] if has_menu && usize::from(args[0]) == receiver && args[0] != *reg && args[1] == *reg => {
            Ok(())
        }
        _ => Err(Unsupported),
    }
}

pub(super) fn inflate(
    fields: &BTreeMap<u16, FragmentField>,
    receiver: usize,
    ops: &[Op],
) -> Result<()> {
    let mut inflated = false;
    for op in ops {
        match op {
            Op::Invoke {
                target: Call::Fragment(InflateMenu),
                ..
            } if !inflated => inflated = true,
            Op::Field { actor, field, .. }
                if inflated
                    && usize::from(*actor) == receiver
                    && fields.get(field) == Some(&FragmentField::MenuItem) =>
            {
                ()
            }
            Op::Invoke {
                target: Call::Fragment(FindItem | ShowItem),
                ..
            } if inflated => (),
            Op::Const(..) | Op::Result(_) | Op::Move(..) => (),
            _ => return Err(Unsupported),
        }
    }
    if !inflated {
        return Err(Unsupported);
    }
    Ok(())
}

pub(super) fn selection(
    fields: &BTreeMap<u16, FragmentField>,
    ops: &[Op],
    registers: usize,
    params: usize,
) -> Result<()> {
    let receiver = registers.checked_sub(params).ok_or(Bad)?;
    if params != 2 || !matches!(ops.last(), Some(Op::Return(Some(_)))) {
        return Err(Unsupported);
    }
    for (pc, op) in ops.iter().enumerate() {
        match op {
            Op::Invoke {
                target: Call::Fragment(ItemId | ShowItem) | Call::SetText,
                ..
            }
            | Op::Const(..)
            | Op::Result(_)
            | Op::Move(..)
            | Op::Label(..)
            | Op::Return(Some(_)) => (),
            Op::Field {
                store: false,
                actor,
                field,
                ..
            } if usize::from(*actor) == receiver && fields.contains_key(field) => (),
            Op::If { target, .. } | Op::Case { target, .. } | Op::Goto(target)
                if (pc + 1..ops.len()).contains(&usize::from(*target)) =>
            {
                ()
            }
            _ => return Err(Unsupported),
        }
    }
    Ok(())
}

#[test]
fn toolbar_screen_enforces_method_shape_and_user_event_scope() {
    let invoke = |kind, reg| Op::Invoke {
        target: Call::Fragment(kind),
        argc: 2,
        args: [0, reg, 0, 0, 0],
    };
    let request = [Op::Const(1, 1), invoke(HasOptions, 1)];
    assert!(enable(0, &request, true).is_ok());
    assert!(enable(0, &request, false).is_err());
    assert!(enable(0, &[], true).is_err());
    assert!(enable(0, &[Op::Const(1, 1), invoke(HasOptions, 2)], true).is_err());
    assert!(enable(0, &[Op::Const(0, 1), invoke(HasOptions, 0)], true).is_err());
    assert!(!CreateMenu.accepts(0x6e));
    assert!(!HasOptions.accepts(0x6f));
    assert!(!InflateMenu.accepts(0x72));
    for api in [FindItem, ShowItem, ItemId] {
        assert!(api.accepts(0x72) && api.accepts(0x78));
        assert!(!api.accepts(0x6e) && !api.accepts(0x71));
    }

    let fields = BTreeMap::new();
    let inflate_menu = Op::Invoke {
        target: Call::Fragment(InflateMenu),
        argc: 3,
        args: [2, 3, 1, 0, 0],
    };
    assert!(inflate(&fields, 0, &[inflate_menu]).is_ok());
    assert!(inflate(&fields, 0, &[inflate_menu, inflate_menu]).is_err());
    assert!(inflate(&fields, 0, &[invoke(FindItem, 2), inflate_menu]).is_err());
    let ret = Op::Return(Some(1));
    for forbidden in [
        Op::Goto(0),
        Op::Goto(2),
        Op::NewFragment(0),
        invoke(FindItem, 1),
        invoke(HasOptions, 1),
        Op::Invoke {
            target: Call::Preferences(Access::Edit),
            argc: 1,
            args: [1, 0, 0, 0, 0],
        },
    ] {
        assert!(selection(&fields, &[forbidden, ret], 2, 2).is_err());
    }
    assert!(selection(&fields, &[Op::Goto(1), ret], 2, 2).is_ok());
    assert!(selection(&fields, &[Op::Return(None)], 2, 2).is_err());
}
