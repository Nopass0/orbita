//! An incomplete Application is never used as a parent, even if the
//! uninterrupted static frames already returned before the failure.
use super::*;
use crate::{Package, dex::Component};

#[test]
fn notebook_timeout_before_or_during_construction_cannot_start_a_child() {
    let bytes = include_bytes!("../../../tests/notebook/Notebook.apk");
    let package = Package::inspect(bytes.to_vec()).unwrap();
    let p = package.program.as_ref().unwrap();
    let total = p.application.as_ref().unwrap().steps;
    assert_eq!(total, 12);
    let child = *p.screens.keys().find(|&&id| id != p.entry).unwrap();
    for steps in [2, 5, 7, 8, total - 1] {
        let mut state =
            State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None)
                .unwrap();
        let mut budget = Budget::new(&state).unwrap();
        budget.steps = steps;
        assert_eq!(
            state.instantiate(p, Component::Application, &mut budget),
            Err(Error::Budget)
        );
        assert_eq!(budget.steps, 0);
        assert!(!state.initialized && !state.created && !state.attached);
        assert!(
            State::initial_state(
                p,
                Intent::new(child),
                Preferences::default(),
                None,
                Some((state.contexts, state.numbers.clone()))
            )
            .is_err()
        );
        assert!(
            state
                .instantiate(p, Component::Application, &mut Budget::new(&state).unwrap())
                .is_err()
        );
    }
    let state = State::begin(p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    assert_eq!(state.visible(p).unwrap().0[0].text, "Private notebook");
}
