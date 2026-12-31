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

#[test]
fn provider_cache_private_parse_is_only_reachable_after_a_real_miss_under_the_same_lock() {
    let mut p = ProviderStart::test_bindings();
    p.test_cache();
    let key = Value::ProviderAuthority;
    let name = "app.private.provider";
    let parse = [Value::Application, key, Value::Int(11)];
    for hit in [false, true] {
        let mut state = constructed(&p);
        state.fields(&p, true).unwrap();
        state.bind(&PARAMS, 42, (name, false, true)).unwrap();
        state
            .created(Op::Return(Some(0)), &callback(Value::Int(1)))
            .unwrap();
        let other = state.allocate(Object::Map(BTreeMap::new())).unwrap();
        let mut entries = BTreeMap::new();
        if hit {
            entries.insert(name.into(), other);
        }
        let target = state.allocate(Object::Map(entries)).unwrap();
        state.write(&p, 1, true, target).unwrap();
        assert!(state.lookup(&p, 13, &[target, key]).is_err());
        state.monitor(other, true).unwrap();
        assert!(state.lookup(&p, 13, &[other, key]).is_err());
        state.monitor(other, false).unwrap();
        state.monitor(target, true).unwrap();
        assert!(state.lookup(&p, 14, &parse).is_err());
        assert!(state.lookup(&p, 13, &[target, Value::String(1)]).is_err());
        assert!(state.lookup(&p, 13, &[other, key]).is_err());
        assert_eq!(
            state.lookup(&p, 13, &[target, key]),
            Ok(Some(if hit { other } else { Value::Int(0) }))
        );
        if hit {
            assert!(state.lookup(&p, 14, &parse).is_err());
        } else {
            state.monitor(target, false).unwrap();
            state.monitor(target, true).unwrap();
            assert!(state.lookup(&p, 14, &parse).is_err());
            assert_eq!(
                state.lookup(&p, 13, &[target, key]),
                Ok(Some(Value::Int(0)))
            );
            assert_eq!(state.lookup(&p, 14, &parse), Ok(None));
            let a = state.attachment.as_ref().unwrap();
            assert_eq!(a.waiting, Some(14));
            assert_eq!(a.miss, a.monitor);
            assert!(state.lookup(&p, 14, &parse).is_err());
        }
        let mut fresh = constructed(&p);
        fresh.fields(&p, true).unwrap();
        assert!(fresh.attachment.is_none());
        assert!(fresh.objects.is_empty());
    }
}

#[test]
fn provider_parser_constructor_requires_a_new_map_and_the_existing_authority() {
    let mut p = ProviderStart::test_bindings();
    p.test_parser(link());
    let mut state = constructed(&p);
    let name = "dev.example.share";
    state.bind(&PARAMS, 1000, (name, false, true)).unwrap();
    state.fields(&p, true).unwrap();
    let shared = state.allocate(Object::Map(BTreeMap::new())).unwrap();
    state.write(&p, 1, true, shared).unwrap();
    let actor = state
        .allocate(Object::Strategy(Default::default()))
        .unwrap();
    let mut frame =
        Frame::from_methods(p.process_methods(), 5, &[actor, Value::ProviderAuthority]).unwrap();
    let call = |id, r| Op::Invoke {
        target: Call::Local(id),
        argc: 1,
        args: [r, 0, 0, 0, 0],
    };
    let store = |field, register| Op::ProviderField {
        register,
        field,
        store: true,
    };
    let apply =
        |op, frame: &mut Frame, state: &mut State| state.strategy_constructor(&p, op, frame);
    let ret = Op::Return(None);
    let allocate = Op::Startup(StartupOp::Allocate { dst: 0, kind: 30 });
    assert!(apply(allocate, &mut frame, &mut state).is_err());
    assert!(apply(ret, &mut frame, &mut state).is_err());
    assert!(apply(call(29, 0), &mut frame, &mut state).is_err());
    assert_eq!(apply(call(29, 1), &mut frame, &mut state), Ok(false));
    assert!(apply(call(29, 1), &mut frame, &mut state).is_err());
    frame.put(0, shared);
    assert!(apply(store(27, 0), &mut frame, &mut state).is_err());
    assert_eq!(apply(allocate, &mut frame, &mut state), Ok(false));
    assert!(apply(store(27, 0), &mut frame, &mut state).is_err());
    assert_eq!(apply(call(11, 0), &mut frame, &mut state), Ok(false));
    assert!(apply(store(28, 2), &mut frame, &mut state).is_err());
    assert_eq!(apply(store(27, 0), &mut frame, &mut state), Ok(false));
    assert!(apply(store(27, 0), &mut frame, &mut state).is_err());
    assert!(apply(ret, &mut frame, &mut state).is_err());
    assert!(apply(store(28, 0), &mut frame, &mut state).is_err());
    assert_eq!(apply(store(28, 2), &mut frame, &mut state), Ok(false));
    assert_eq!(apply(ret, &mut frame, &mut state), Ok(true));
    frame.put(2, Value::Application);
    assert!(apply(ret, &mut frame, &mut state).is_err());
    assert!(state.resolved().is_err());
    state.allocate(Object::ResolvedInfo(7)).unwrap();
    assert_eq!(state.resolved(), Ok(7));
    state.allocate(Object::ResolvedInfo(7)).unwrap();
    assert!(state.resolved().is_err());
}

#[test]
fn provider_cache_install_requires_the_returned_strategy_its_exact_map_and_released_monitor() {
    let mut start = ProviderStart::test_bindings();
    start.test_parser(link());
    start.test_strategy_slot();
    let mut state = constructed(&start);
    state.fields(&start, true).unwrap();
    state
        .bind(&PARAMS, 42, ("app.test.share", false, true))
        .unwrap();
    state
        .created(Op::Return(Some(0)), &callback(Value::Int(1)))
        .unwrap();
    let cache = state.allocate(Object::Map(BTreeMap::new())).unwrap();
    state.write(&start, 1, true, cache).unwrap();
    let file = state.allocate(Object::File("/data/app".into())).unwrap();
    let entries = state
        .allocate(Object::Map(BTreeMap::from([("name".into(), file)])))
        .unwrap();
    let actor = state
        .allocate(Object::Strategy(parser::Strategy::fixture(
            entries.object().unwrap(),
        )))
        .unwrap();
    let key = Value::ProviderAuthority;
    state.inserted = 1;
    let put = [cache, key, actor];
    assert!(state.lookup(&start, 15, &put).is_err());
    state.monitor(cache, true).unwrap();
    assert_eq!(
        state.lookup(&start, 13, &[cache, key]),
        Ok(Some(Value::Int(0)))
    );
    assert!(state.lookup(&start, 15, &put).is_err());
    state.parsed = Some(actor);
    for args in [
        [entries, key, actor],
        [cache, Value::Application, actor],
        [cache, key, file],
    ] {
        assert!(state.lookup(&start, 15, &args).is_err());
    }
    assert_eq!(state.lookup(&start, 15, &put), Ok(None));
    assert!(state.lookup(&start, 15, &put).is_err());
    assert!(state.checked_cache(&start, actor).is_err());
    assert!(state.install_strategy(&start, 6, actor).is_err());
    state.monitor(cache, false).unwrap();
    state.checked_cache(&start, actor).unwrap();
    assert!(state.install_strategy(&start, 4, actor).is_err());
    assert!(state.install_strategy(&start, 6, file).is_err());
    state.install_strategy(&start, 6, actor).unwrap();
    assert!(state.install_strategy(&start, 6, actor).is_err());
    state.checked_attach(&start).unwrap();
    assert!(state.initialized());
    let fresh = constructed(&start);
    assert_eq!(fresh.fields.get(&6), Some(&Value::Int(0)));
    assert!(!fresh.initialized());
    assert!(fresh.checked_attach(&start).is_err());
    state.fields.insert(6, file);
    assert!(state.checked_attach(&start).is_err());
}
