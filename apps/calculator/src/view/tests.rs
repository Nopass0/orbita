use super::*;
use crate::controls::{Effect, Input, InputError, route};
use alloc::collections::BTreeSet;

/// Both breakpoint sides and extrema have stable IDs with disjoint hitboxes.
#[test]
fn responsive_plan_is_bounded_and_registry_matches() {
    for (w, h) in [(116, 232), (176, 240), (279, 256), (280, 156), (480, 256), (1024, 1024)] {
        let session = Session::default();
        let view = View::new(&session, w, h).unwrap();
        let items: alloc::vec::Vec<_> = view.buttons().collect();
        let ids: BTreeSet<_> = items.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), 24);
        let first_row = items.iter().filter(|b| b.bounds.y == KEYPAD_Y).count();
        assert_eq!(first_row, if w < 280 { 4 } else { 8 });
        for (i, b) in items.iter().enumerate() {
            let r = b.bounds;
            assert!(r.width >= MIN_CELL && r.height >= MIN_CELL);
            assert!(r.x + r.width <= w && r.y + r.height <= h);
            assert!(r.y >= view.result().0.y + view.result().0.height);
            assert!(!r.contains(r.x + r.width, r.y));
            assert!(!r.contains(r.x, r.y + r.height));
            for peer in &items[..i] {
                let q = peer.bounds;
                assert!(r.x + r.width <= q.x || q.x + q.width <= r.x
                    || r.y + r.height <= q.y || q.y + q.height <= r.y);
            }
            assert_eq!(view.hit(r.x, r.y), b.enabled.then_some(b.id));
            assert_ne!(route(&mut Session::default(), Input::Control(b.id)), Err(InputError::UnknownControl));
        }
        assert_eq!(view.hit(0, 0), None);
        assert_eq!(view.hit(u16::MAX, u16::MAX), None);
    }
}

/// Small or oversized inputs have no geometry; history enablement follows the model.
#[test]
fn view_rejects_bad_bounds_and_preserves_wide_results_on_reflow() {
    let mut state = Session::default();
    for (w,h) in [(0,0), (100,232), (279,231), (280,153), (1025,1024), (1024,1025)] {
        assert!(View::new(&state,w,h).is_none());
    }
    route(&mut state, Input::Text(b"0,1+0.123456789012345678901234")).unwrap();
    route(&mut state, Input::Control("calculator.submit")).unwrap();
    let by_id = |id, state: &Session| View::new(state,176,240).unwrap()
        .buttons().find(|b| b.id==id).unwrap();
    assert!(by_id("calculator.history.older", &state).enabled);
    assert!(!by_id("calculator.history.newer", &state).enabled);
    let expected = "0.223456789012345678901234";
    for w in [176, 336] {
        let frame = View::new(&state,w,246).unwrap();
        assert_eq!(frame.expression().1,"0,1+0.123456789012345678901234");
        assert_eq!(frame.result().1,Display::Value(expected));
    }
    let Ok(Effect::Copy(text)) = route(&mut state, Input::Control("calculator.copy")) else { panic!() };
    assert_eq!(text.as_bytes(), expected.as_bytes());
    route(&mut state, Input::Control("calculator.history.older")).unwrap();
    assert!(by_id("calculator.history.newer", &state).enabled);
    route(&mut state, Input::Control("calculator.history.newer")).unwrap();
    assert!(!by_id("calculator.history.newer", &state).enabled);
}
