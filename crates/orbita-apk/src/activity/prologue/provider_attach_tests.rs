use super::*;
const PARAMS: [Value; 3] = [Value::Provider, Value::Application, Value::ProviderInfo];

fn link() -> ProviderAttach {
    ProviderAttach {
        exported: 5,
        grants: 6,
        authority: 7,
        split: 8,
        remove: 9,
        strategy: 10,
        strategy_name: "resolve".into(),
        exception: 11,
        exception_init: 12,
    }
}

fn constructed(start: &ProviderStart) -> State {
    let mut state = State::default();
    state.fields(start, false).unwrap();
    state
        .invoke(start, false, Call::ProviderInit, &[Value::Provider])
        .unwrap();
    state.write(start, 4, false, Value::Int(11)).unwrap();
    state
}

fn callback(value: Value) -> Frame {
    use crate::dex::Method;
    let mut f = Frame::from_methods(
        &[Some(Method {
            registers: 2,
            params: 1,
            pairs: 0,
            guard: None,
            ops: vec![],
        })],
        0,
        &[Value::Provider],
    )
    .unwrap();
    f.put(0, value);
    f
}

#[test]
fn provider_attach_requires_the_superclass_call_and_preserves_both_boolean_returns() {
    let p = ProviderStart::test_bindings();
    let link = link();
    let ret = Op::Return(Some(0));
    for (exported, grants) in [(true, true), (false, false), (false, true)] {
        let mut state = constructed(&p);
        let info = ("app.example.provider", exported, grants);
        assert!(state.created(ret, &callback(Value::Int(1))).is_err());
        for i in 0..3 {
            let mut args = PARAMS;
            args[i] = Value::BaseContext;
            assert!(state.bind(&args, 27, info).is_err());
        }
        state.bind(&PARAMS, 27, info).unwrap();
        assert_eq!(state.attachment.as_ref().unwrap().uid, 27);
        assert!(state.bind(&PARAMS, 28, info).is_err());
        let strategy = [Value::Application, Value::ProviderAuthority, Value::Int(11)];
        assert!(state.local_call(&p, &link, 10, &strategy).is_err());
        for invalid in [Value::Application, Value::Int(-1), Value::Int(2)] {
            assert!(state.created(ret, &callback(invalid)).is_err());
        }
        assert!(
            state
                .created(Op::Return(None), &callback(Value::Int(1)))
                .is_err()
        );
        state
            .created(ret, &callback(Value::Int(i32::from(grants))))
            .unwrap();
        assert_eq!(state.attachment.as_ref().unwrap().created, Some(grants));
        assert!(state.created(ret, &callback(Value::Int(0))).is_err());
        for (id, v) in [
            (5, Value::Int(i32::from(exported))),
            (6, Value::Int(i32::from(grants))),
            (7, Value::ProviderAuthority),
        ] {
            assert_eq!(state.member(&p, &link, Value::ProviderInfo, id), Ok(v));
            assert!(state.member(&p, &link, Value::Provider, id).is_err());
        }
        assert_eq!(
            state.member(&p, &link, Value::Provider, 4),
            Ok(Value::Int(11))
        );
        assert!(state.member(&p, &link, Value::ProviderInfo, 4).is_err());
        if exported || !grants {
            assert!(state.local_call(&p, &link, 10, &strategy).is_err());
        }
        assert_eq!(state.attachment.as_ref().unwrap().waiting, None);
    }
}

#[test]
fn provider_attach_validates_native_control_flow_for_both_security_branches() {
    for (condition, value, taken) in [(0, 0, true), (0, 1, false), (1, 0, false), (1, 1, true)] {
        for site in 1..=8 {
            assert_eq!(
                valid_site(condition, Value::Int(value), 2, 7, site),
                site == if taken { 7 } else { 3 }
            );
        }
    }
    assert!(!valid_site(1, Value::Int(-1), 1, 4, 4));
    assert!(!valid_site(0, Value::Application, 1, 4, 2));
    assert!(!valid_site(2, Value::Int(1), 1, 4, 4));
}

#[test]
fn provider_attach_split_and_monitor_cannot_substitute_another_authority_or_map() {
    let mut p = ProviderStart::test_bindings();
    let sep = Value::String(p.test_separator());
    let link = link();
    let mut state = constructed(&p);
    let name = "app.example.provider";
    state.bind(&PARAMS, 42, (name, false, true)).unwrap();
    state
        .created(Op::Return(Some(0)), &callback(Value::Int(1)))
        .unwrap();
    let array = state
        .local_call(&p, &link, 8, &[Value::ProviderAuthority, sep])
        .unwrap()
        .unwrap();
    assert!(
        state
            .local_call(&p, &link, 8, &[Value::ProviderAuthority, Value::String(1)])
            .is_err()
    );
    assert!(
        state
            .local_call(&p, &link, 8, &[Value::String(1), sep])
            .is_err()
    );
    for bad in [Value::Int(-1), Value::Int(1), Value::Object(0)] {
        assert!(state.part(array, bad).is_err());
    }
    let key = state.part(array, Value::Int(0)).unwrap();
    assert_eq!(key, Value::ProviderAuthority);
    let map = state
        .allocate(Object::Map(BTreeMap::from([
            (name.into(), Value::Int(1)),
            ("other".into(), Value::Int(2)),
        ])))
        .unwrap();
    let other = state.allocate(Object::Map(BTreeMap::new())).unwrap();
    let strategy = [Value::Application, key, Value::Int(11)];
    assert!(state.local_call(&p, &link, 9, &[map, key]).is_err());
    assert!(state.monitor(array, true).is_err());
    assert!(state.monitor(map, false).is_err());
    state.monitor(map, true).unwrap();
    assert!(state.monitor(other, true).is_err());
    assert!(state.monitor(other, false).is_err());
    assert!(state.local_call(&p, &link, 9, &[other, key]).is_err());
    assert!(state.local_call(&p, &link, 10, &strategy).is_err());
    assert_eq!(state.local_call(&p, &link, 9, &[map, key]), Ok(None));
    let Value::Object(i) = map else { panic!() };
    assert!(
        matches!(&state.objects[i],Object::Map(m) if m.len()==1 && m.get("other")==Some(&Value::Int(2)))
    );
    state.monitor(map, false).unwrap();
    assert_eq!(state.local_call(&p, &link, 10, &strategy), Ok(None));
    assert_eq!(state.attachment.as_ref().unwrap().waiting, Some(10));
    assert!(state.local_call(&p, &link, 10, &strategy).is_err());
}
