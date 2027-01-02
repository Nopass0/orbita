use super::*;

fn launch(direct: bool) -> Activity {
    let bytes = include_bytes!("../../../tests/pulse/Pulse.apk");
    let mut apk = crate::Package::inspect(bytes.to_vec()).unwrap();
    let p = apk.program.as_mut().unwrap();
    for binding in p.listeners.values_mut() {
        assert!(binding.direct.is_some());
        if !direct {
            binding.direct = None;
        }
    }
    apk.launch().unwrap()
}

#[test]
fn the_d8_bridge_and_direct_path_keep_identical_state_while_counting_and_holding() {
    let mut fast = launch(true);
    let mut full = launch(false);
    for n in 1..=64 {
        for (button, toggle) in [(2, "Hold"), (1, "Resume"), (2, "Resume"), (1, "Hold")] {
            for activity in [&mut fast, &mut full] {
                activity.click(button).unwrap();
                assert_eq!(activity.views()[0].text, alloc::format!("Ticks {n}"));
                assert_eq!(activity.views()[1].text, toggle);
            }
        }
    }
}

#[test]
fn direct_clicks_use_no_listener_slot_and_reject_foreign_or_stale_owners() {
    let app = launch(true);
    let other = launch(true);
    let state = &app.state;
    let view = app.views()[1].object;
    let callback = state
        .object(view)
        .unwrap()
        .listener
        .as_ref()
        .unwrap()
        .clone();
    let Click::Bound(bound) = &callback else {
        panic!()
    };
    let direct = app.program.listeners[&bound.init].direct.unwrap();
    let mut b = Budget::new(state).unwrap();
    let frame = callback.frame(&app.program, state, view, &mut b).unwrap();
    assert_eq!(frame.method, direct);
    assert!(b.handlers.is_empty());
    let body = app.program.methods[direct].as_ref().unwrap();
    assert_eq!(frame.get(body.registers - 2), Ok(Value::This));
    assert_eq!(frame.get(body.registers - 1), Ok(Value::Object(view)));
    assert!(
        callback
            .frame(&app.program, state, usize::MAX, &mut b)
            .is_err()
    );
    let mut other_budget = Budget::new(&other.state).unwrap();
    assert!(
        callback
            .frame(&other.program, &other.state, view, &mut other_budget)
            .is_err()
    );
    assert!(other_budget.handlers.is_empty());
    drop(app);
    assert!(bound.owner.upgrade().is_none());
    assert!(
        callback
            .frame(&other.program, &other.state, view, &mut other_budget)
            .is_err()
    );
}
