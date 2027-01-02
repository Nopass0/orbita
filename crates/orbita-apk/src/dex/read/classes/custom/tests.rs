use super::*;

fn class() -> Definition {
    Definition {
        owner: 2,
        init: 1,
        draw: 2,
        size: Some(6),
        touch: Some(7),
        fields: alloc::vec![0, 3],
        finals: alloc::vec![3],
        edits: alloc::vec![5],
    }
}

fn invoke(call: Call) -> Op {
    Op::Invoke {
        target: call,
        argc: 2,
        args: [3, 4, 0, 0, 0],
    }
}

#[test]
fn only_framework_can_enter_draw_and_only_the_owner_can_call_super() {
    use ViewCall::*;
    let class = class();
    let check = |id, owner, ops: &[Op]| class.validate(id, owner, 5, 2, ops, false);
    let init = invoke(Call::CustomView(ParentInit));
    let draw = invoke(Call::CustomView(ParentDraw));
    let end = Op::Return(None);
    assert!(check(1, 2, &[init, end]).is_ok());
    assert!(check(2, 2, &[draw, end]).is_ok());
    assert!(check(2, 2, &[end]).is_ok());
    assert!(check(1, 2, &[end]).is_err());
    for body in [[init, init], [draw, end], [Op::Nop, init]] {
        assert!(check(1, 2, &body).is_err());
    }
    for illegal in [init, draw, invoke(Call::CustomView(Draw))] {
        assert!(check(3, 14, &[illegal, end]).is_err());
    }
    let mut wrong_actor = draw;
    if let Op::Invoke { args, .. } = &mut wrong_actor {
        args[0] = 2;
    }
    assert!(check(2, 2, &[wrong_actor, end]).is_err());
    for opcode in [0x6e, 0x6f, 0x70, 0x71, 0x72, 0x74, 0x75, 0x76, 0x77, 0x78] {
        assert!(!Draw.accepts(opcode));
        assert_eq!(ParentDraw.accepts(opcode), matches!(opcode, 0x6f | 0x75));
        assert_eq!(ParentInit.accepts(opcode), matches!(opcode, 0x70 | 0x76));
        assert_eq!(Invalidate.accepts(opcode), matches!(opcode, 0x6e | 0x74));
    }
}

#[test]
fn draw_has_no_external_callbacks_recursive_invalidations_or_foreign_state() {
    let class = class();
    let check = |id, op| class.validate(id, 2, 5, 2, &[op, Op::Return(None)], false);
    let field = |index, store| Op::Field {
        store,
        register: 0,
        actor: 3,
        field: index,
    };
    for op in [
        invoke(Call::Local(9)),
        invoke(Call::CustomView(ViewCall::Edit(5))),
        invoke(Call::CustomView(ViewCall::Invalidate)),
        invoke(Call::SetContent),
        invoke(Call::SetTitle),
        Op::NewCustomView(0),
        field(0, true),
        field(1, false),
    ] {
        assert!(check(2, op).is_err());
    }
    assert!(check(2, field(3, false)).is_ok());
    assert!(check(5, field(3, true)).is_err());
    assert!(check(5, field(0, true)).is_ok());
    assert!(check(5, invoke(Call::CustomView(ViewCall::Invalidate))).is_ok());
    let mounted = class.bind(20, 7).unwrap();
    assert!(mounted.owns(7) && mounted.owns(10));
    assert!(!mounted.owns(0) && !mounted.owns(11));
    assert_eq!((mounted.init, mounted.draw), (21, 22));
    assert_eq!(mounted.edits, [25]);
    assert!(class.bind(0, usize::from(u16::MAX)).is_err());
}

#[test]
fn motion_and_size_callbacks_are_owned_and_never_direct_call_targets() {
    use ViewCall::*;
    let cls = class();
    let check = |id, owner, params, ops: &[Op]| cls.validate(id, owner, 7, params, ops, false);
    let parent = |args| Op::Invoke {
        target: Call::CustomView(ParentSize),
        argc: 5,
        args,
    };
    let start = parent([2, 3, 4, 5, 6]);
    let end = Op::Return(None);
    let result = Op::Return(Some(0));
    assert!(check(6, 2, 5, &[start, end]).is_ok());
    assert!(check(6, 2, 5, &[Op::Nop, start, end]).is_err());
    assert!(check(6, 2, 5, &[parent([2, 3, 4, 6, 5]), end]).is_err());
    assert!(check(6, 2, 5, &[start, result]).is_err());
    assert!(check(7, 2, 2, &[end]).is_err());
    let delegate = invoke(Call::CustomView(ParentTouch));
    let read = invoke(Call::CustomView(Motion(MotionRead::IndexedX)));
    assert!(check(7, 2, 2, &[read, delegate, result]).is_ok());
    assert!(check(7, 2, 2, &[start, result]).is_err());
    for op in [
        start,
        delegate,
        read,
        invoke(Call::CustomView(Touch)),
        invoke(Call::CustomView(Size)),
    ] {
        assert!(check(5, 2, 2, &[op, end]).is_err());
        assert!(check(2, 2, 2, &[op, end]).is_err());
        assert!(check(7, 15, 2, &[op, result]).is_err());
    }
    assert!(check(2, 2, 2, &[invoke(Call::CustomView(Post)), end]).is_ok());
    for code in 0x6e..=0x78 {
        assert!(!Touch.accepts(code) && !Size.accepts(code));
        assert_eq!(ParentTouch.accepts(code), matches!(code, 0x6f | 0x75));
        assert_eq!(ParentSize.accepts(code), matches!(code, 0x6f | 0x75));
    }
}
