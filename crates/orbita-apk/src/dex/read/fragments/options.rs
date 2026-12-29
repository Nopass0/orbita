//! Declaration, inflation and user selection have different authority.
//! A mounted page with a result handler may also ask for a text document.
//! Only the trusted picker can confirm that request.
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
    has_result: bool,
) -> Result<()> {
    let receiver = registers.checked_sub(params).ok_or(Bad)?;
    if params != 2 || !matches!(ops.last(), Some(Op::Return(Some(_)))) {
        return Err(Unsupported);
    }
    let mut request = false;
    let mut intent = false;
    for (pc, op) in ops.iter().enumerate() {
        match op {
            Op::Invoke {
                target: Call::Fragment(StartForResult),
                args,
                argc: 3,
            } if has_result && !request && usize::from(args[0]) == receiver => request = true,
            Op::NewIntent(_)
            | Op::Invoke {
                target:
                    Call::Navigate(
                        Navigation::InitAction | Navigation::AddCategory | Navigation::SetType,
                    ),
                ..
            } if has_result => intent = true,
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
    if request != intent {
        return Err(Unsupported);
    }
    Ok(())
}

/// A result may read a granted stream, assemble a string and update a
/// view of that same fragment. Only one helper is provisionally linked.
/// Its full body and symbol must pass query::verify in this same DEX.
pub(super) fn document(
    fields: &BTreeMap<u16, FragmentField>,
    ops: &[Op],
    registers: usize,
    params: usize,
) -> Result<Option<usize>> {
    let receiver = registers.checked_sub(params).ok_or(Bad)?;
    if params != 4 || !matches!(ops.last(), Some(Op::Return(None))) {
        return Err(Unsupported);
    }
    let mut helper = None;
    for op in ops {
        match op {
            Op::Invoke {
                target: Call::Local(method),
                argc: 2,
                args,
            } if helper.is_none() && args[0] != args[1] => helper = Some(*method),
            Op::Invoke {
                target: Call::Fragment(HostActivity),
                argc: 1,
                args,
            } if usize::from(args[0]) == receiver => (),
            Op::Invoke {
                target:
                    Call::Resolver
                    | Call::Navigate(Navigation::ReadData)
                    | Call::Drop(
                        DropOp::Open
                        | DropOp::Available
                        | DropOp::Read
                        | DropOp::ReadBlock
                        | DropOp::Close,
                    )
                    | Call::Bytes(
                        ByteOp::BufferInit
                        | ByteOp::BufferWrite
                        | ByteOp::BufferWriteByte
                        | ByteOp::BufferArray
                        | ByteOp::BufferClose
                        | ByteOp::Decode(_),
                    )
                    | Call::SetText,
                ..
            }
            | Op::Const(..)
            | Op::Result(_)
            | Op::Move(..)
            | Op::Label(..)
            | Op::If { .. }
            | Op::Goto(_)
            | Op::Return(None)
            | Op::DiscardException(_)
            | Op::NewBytes(..)
            | Op::NewBuffer(_)
            | Op::NewString(_)
            | Op::Utf8(_) => (),
            Op::Field {
                store: false,
                actor,
                field,
                ..
            } if usize::from(*actor) == receiver
                && matches!(
                    fields.get(field),
                    Some(FragmentField::View(Some(Node::Text | Node::Button)))
                ) =>
            {
                ()
            }
            _ => return Err(Unsupported),
        }
    }
    Ok(helper)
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
        assert!(selection(&fields, &[forbidden, ret], 2, 2, false).is_err());
    }
    assert!(selection(&fields, &[Op::Goto(1), ret], 2, 2, false).is_ok());
    assert!(selection(&fields, &[Op::Return(None)], 2, 2, false).is_err());
}

#[test]
fn folio_screen_rejects_forged_recipients_or_side_effects() {
    let fields = BTreeMap::new();
    let request = |receiver| Op::Invoke {
        target: Call::Fragment(StartForResult),
        argc: 3,
        args: [receiver, 1, 2, 0, 0],
    };
    assert!(StartForResult.accepts(0x6e) && StartForResult.accepts(0x74));
    for opcode in [0x6f, 0x70, 0x71, 0x72, 0x75] {
        assert!(!StartForResult.accepts(opcode));
    }
    let ret = Op::Return(Some(2));
    let create = Op::NewIntent(1);
    let send = [create, request(0), ret];
    assert!(selection(&fields, &send, 2, 2, false).is_err());
    assert!(selection(&fields, &send, 3, 2, true).is_err());
    assert!(selection(&fields, &[create, request(0), request(0), ret], 2, 2, true).is_err());
    assert!(selection(&fields, &[create, ret], 2, 2, true).is_err());
    assert!(selection(&fields, &[request(0), ret], 2, 2, true).is_err());
    let exit = Op::Return(None);
    for target in [
        Call::Fragment(StartForResult),
        Call::Navigate(Navigation::Start),
        Call::Preferences(Access::Edit),
        Call::CopyText,
        Call::SetClip,
        Call::Local(1),
        Call::Fragment(HostResources),
    ] {
        let op = Op::Invoke {
            target,
            argc: 1,
            args: [0; 5],
        };
        assert!(document(&fields, &[op, exit], 4, 4).is_err());
    }
    let activity = Op::Invoke {
        target: Call::Fragment(HostActivity),
        argc: 1,
        args: [0; 5],
    };
    assert!(document(&fields, &[activity, exit], 4, 4).is_ok());
    assert!(document(&fields, &[activity, exit], 5, 4).is_err());
    assert!(document(&fields, &[exit], 3, 3).is_err());
    assert!(document(&fields, &[ret], 4, 4).is_err());
}
