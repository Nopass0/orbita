//! Direct calls to private editor services. No host execution of DEX code.
use super::*;
use crate::dex::Access::*;
use Value::{Int, Platform as S, This};

fn session() -> (Program, State) {
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/tune/Tune.apk").to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let state =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    (p, state)
}

fn notified(p: &Program, state: &State, b: &mut Budget, store: Value, key: &str) {
    let frame = state.preference_frame(p, b).unwrap().unwrap();
    assert_eq!(state.screen.preference_change, Some(frame.method));
    let method = p.methods[frame.method].as_ref().unwrap();
    assert_eq!(method.params, 3);
    let first = method.registers - method.params;
    assert_eq!(frame.get(first).unwrap(), This);
    assert_eq!(frame.get(first + 1).unwrap(), store);
    assert_eq!(
        frame.get(first + 2).unwrap().string_ref(p, state).unwrap(),
        key
    );
    assert!(state.preference_frame(p, b).unwrap().is_none());
}

#[test]
fn tune_requires_the_attached_activity_and_an_existing_private_store() {
    let (p, mut state) = session();
    let mut b = Budget::new(&state).unwrap();
    let store = state
        .preference(&p, DefaultStore, &[This], &mut b)
        .unwrap()
        .unwrap();
    assert!(
        state
            .preference(&p, Register, &[store, This], &mut b)
            .is_err()
    );
    state.attached = true;
    for op in [Register, Unregister] {
        for args in [
            &[store][..],
            &[store, This, This],
            &[Value::Store(7), This],
            &[store, Value::Application],
            &[store, Value::BaseContext],
            &[store, Int(0)],
            &[store, S("observer")],
            &[This, This],
        ] {
            assert!(state.preference(&p, op, args, &mut b).is_err());
        }
    }
    for op in [Register, Register, Unregister, Unregister] {
        assert_eq!(state.preference(&p, op, &[store, This], &mut b), Ok(None));
        assert_eq!(state.preference_listeners[0], op == Register);
    }
    assert!(!state.preferences.dirty);
    state.screen.preference_change = None;
    assert!(
        state
            .preference(&p, Register, &[store, This], &mut b)
            .is_err()
    );
}

#[test]
fn tune_dispatches_only_changed_keys_after_apply_and_can_reenter_the_same_store() {
    let (p, mut state) = session();
    state.attached = true;
    let mut b = Budget::new(&state).unwrap();
    let store = state
        .preference(&p, DefaultStore, &[This], &mut b)
        .unwrap()
        .unwrap();
    let other = state
        .preference(&p, Open, &[This, S("other"), Int(0)], &mut b)
        .unwrap()
        .unwrap();
    let editor = state
        .preference(&p, Edit, &[store], &mut b)
        .unwrap()
        .unwrap();
    state
        .preference(&p, Register, &[store, This], &mut b)
        .unwrap();
    state
        .preference(&p, Register, &[store, This], &mut b)
        .unwrap();
    state
        .preference(&p, PutText, &[editor, S("theme"), S("dark")], &mut b)
        .unwrap();
    assert!(state.preference_frame(&p, &mut b).unwrap().is_none());
    state.preference(&p, Apply, &[editor], &mut b).unwrap();
    notified(&p, &state, &mut b, store, "theme");
    let value = state
        .preference(&p, Text, &[store, S("theme"), S("")], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(value.string_ref(&p, &state).unwrap(), "dark");
    state
        .preference(&p, PutFlag, &[editor, S("notified"), Int(1)], &mut b)
        .unwrap();
    state.preference(&p, Apply, &[editor], &mut b).unwrap();
    notified(&p, &state, &mut b, store, "notified");
    state.preferences.dirty = false;
    for (op, args) in [
        (PutText, &[editor, S("theme"), S("dark")][..]),
        (PutFlag, &[editor, S("notified"), Int(1)]),
        (Erase, &[editor, S("absent")]),
    ] {
        state.preference(&p, op, args, &mut b).unwrap();
        state.preference(&p, Apply, &[editor], &mut b).unwrap();
        assert!(state.preference_frame(&p, &mut b).unwrap().is_none());
        assert!(!state.preferences.dirty);
    }
    let edit_other = state
        .preference(&p, Edit, &[other], &mut b)
        .unwrap()
        .unwrap();
    state
        .preference(&p, PutText, &[edit_other, S("theme"), S("light")], &mut b)
        .unwrap();
    state.preference(&p, Apply, &[edit_other], &mut b).unwrap();
    assert!(state.preference_frame(&p, &mut b).unwrap().is_none());
    state
        .preference(&p, Erase, &[editor, S("theme")], &mut b)
        .unwrap();
    state.preference(&p, Apply, &[editor], &mut b).unwrap();
    notified(&p, &state, &mut b, store, "theme");
    let next = State::initial_state(
        &p,
        Intent::new(p.entry),
        state.preferences.clone(),
        None,
        None,
    )
    .unwrap();
    assert!(!next.preference_listeners.contains(&true));
    state
        .preference(&p, Unregister, &[store, This], &mut b)
        .unwrap();
    state
        .preference(&p, PutText, &[editor, S("theme"), S("light")], &mut b)
        .unwrap();
    state.preference(&p, Apply, &[editor], &mut b).unwrap();
    assert!(state.preference_frame(&p, &mut b).unwrap().is_none());
}

#[test]
fn tune_rejects_unknown_notification_order_clear_and_exhausted_event_drafts() {
    let (p, mut state) = session();
    state.attached = true;
    let mut b = Budget::new(&state).unwrap();
    let store = state
        .preference(&p, DefaultStore, &[This], &mut b)
        .unwrap()
        .unwrap();
    state
        .preference(&p, Register, &[store, This], &mut b)
        .unwrap();
    for mode in [0, 1, 2] {
        let mut draft = state.clone();
        let mut b = Budget::new(&draft).unwrap();
        let editor = draft
            .preference(&p, Edit, &[store], &mut b)
            .unwrap()
            .unwrap();
        draft
            .preference(&p, PutText, &[editor, S("theme"), S("dark")], &mut b)
            .unwrap();
        match mode {
            0 => {
                draft.preference(&p, Clear, &[editor], &mut b).unwrap();
            }
            1 => {
                draft
                    .preference(&p, PutFlag, &[editor, S("flag"), Int(1)], &mut b)
                    .unwrap();
            }
            _ => b.text_bytes = 2,
        }
        let error = draft.preference(&p, Apply, &[editor], &mut b).unwrap_err();
        assert_eq!(
            error,
            if mode == 2 {
                Error::Budget
            } else {
                Error::Framework
            }
        );
        assert!(draft.preference_frame(&p, &mut b).unwrap().is_none());
        drop(draft);
        assert!(state.preferences.data.is_empty());
        assert!(!state.preferences.dirty);
    }
}
