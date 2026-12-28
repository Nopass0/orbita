//! Exercise the same checked-in programs through both production tab paths.
//! The V8 variant uses a developer-supplied local worker in the host suite.
use super::*;

fn check(program: &str) {
    let _slot = JS_SLOT.lock().unwrap();
    let mut system = Broker::default();
    let mut ui = Ui::new();
    let html = alloc::format!("<body><p>Probe</p><script>document.title={program};</script></body>");
    let mut tab = start(&html);
    frame(&mut tab, &mut system, &mut ui, 960, None, false);
    drain(&mut tab, &mut system);
    frame(&mut tab, &mut system, &mut ui, 960, None, false);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "ok");
    assert!(system.requests.is_empty());
}

#[test]
fn character_data_uses_utf16_and_notifies_observers() {
    check(include_str!("../script/tests/character_data.js"));
}

#[test]
fn legacy_event_factories_require_correct_initialization() {
    check(include_str!("../script/tests/legacy_events.js"));
}

#[test]
fn retained_canvas_paths_copy_transform_and_fill() {
    check(include_str!("../script/tests/path2d.js"));
}

#[test]
fn retained_path_limits_are_atomic() {
    check(include_str!("../script/tests/path2d_quota.js"));
}
