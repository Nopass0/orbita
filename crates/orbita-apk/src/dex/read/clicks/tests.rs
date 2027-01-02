use super::*;
use alloc::vec;

#[test]
fn the_projection_must_preserve_the_exact_receiver_view_and_local_target() {
    let read = Op::ReadListener {
        dst: 0,
        actor: 1,
        field: 11,
        init: 4,
    };
    let invoke = |a, b| Op::Invoke {
        target: Call::Local(12),
        argc: 2,
        args: [a, b, 0, 0, 0],
    };
    let end = Op::Return(None);
    let mut body = Method {
        params: 2,
        pairs: 0,
        registers: 3,
        guard: None,
        ops: vec![read, invoke(0, 2), end],
    };
    let capture = Some((11, 4));
    assert_eq!(forward(&body, capture), Some(12));
    assert_eq!(forward(&body, None), None);
    assert_eq!(forward(&body, Some((12, 4))), None);
    assert_eq!(forward(&body, Some((11, 3))), None);
    for ops in [
        vec![read, invoke(2, 0), end],
        vec![read, invoke(0, 1), end],
        vec![read, invoke(0, 0), end],
        vec![read, invoke(0, 2), Op::Return(Some(0))],
        vec![read, invoke(0, 2), Op::Nop, end],
        vec![
            read,
            Op::Invoke {
                target: Call::SetText,
                argc: 2,
                args: [0, 2, 0, 0, 0],
            },
            end,
        ],
        vec![
            Op::ReadListener {
                dst: 2,
                actor: 1,
                field: 11,
                init: 4,
            },
            invoke(2, 2),
            end,
        ],
        vec![
            Op::ReadListener {
                dst: 0,
                actor: 2,
                field: 11,
                init: 4,
            },
            invoke(0, 2),
            end,
        ],
    ] {
        body.ops = ops;
        assert_eq!(forward(&body, capture), None);
    }
    body.ops = vec![invoke(1, 2), end];
    assert_eq!(forward(&body, None), Some(12));
    body.guard = Some(Guard {
        first: 0,
        limit: 1,
        handler: 1,
        kind: Fault::Io,
    });
    assert_eq!(forward(&body, None), None);
    body.guard = None;
    body.pairs = 1;
    assert_eq!(forward(&body, None), None);
    body.pairs = 0;
    body.registers = 1;
    assert_eq!(forward(&body, None), None);
}

#[test]
fn a_second_dex_can_bind_two_distinct_private_click_bodies_in_their_own_activity() {
    let bytes = include_bytes!("../../../../tests/pulse/Pulse.apk");
    let apk = crate::Package::inspect(bytes.to_vec()).unwrap();
    apk.installable().unwrap();
    let p = apk.program.as_ref().unwrap();
    assert_eq!(p.listeners.len(), 2);
    let mut seen = BTreeSet::new();
    for (&init, spec) in &p.listeners {
        let &[(field, 1)] = spec.captures.as_slice() else {
            panic!()
        };
        assert_eq!(p.fields[usize::from(field)], Field::ListenerOwner);
        let wrapper = p.methods[spec.click].as_ref().unwrap();
        let bridge = forward(wrapper, Some((field, init))).unwrap();
        let private = forward(p.methods[bridge].as_ref().unwrap(), None).unwrap();
        assert!(seen.insert(private));
        assert_eq!(spec.direct, Some(private));
        assert_eq!(p.methods[private].as_ref().unwrap().params, 2);
    }
    assert!(p.xml_clicks.values().all(|table| table.is_empty()));
}

#[test]
fn the_virtual_d8_callback_needs_one_projection_and_no_static_bridge() {
    let bytes = include_bytes!("../../../../tests/viewport/Viewport.apk");
    let apk = crate::Package::inspect(bytes.to_vec()).unwrap();
    let p = apk.program.as_ref().unwrap();
    let (&init, spec) = p.listeners.iter().next().unwrap();
    let &[(field, 1)] = spec.captures.as_slice() else {
        panic!()
    };
    let wrapper = p.methods[spec.click].as_ref().unwrap();
    assert_eq!(
        spec.direct.unwrap(),
        forward(wrapper, Some((field, init))).unwrap()
    );
}
