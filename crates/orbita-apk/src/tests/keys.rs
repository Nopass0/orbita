use super::*;
fn start() -> Activity {
    Package::inspect(include_bytes!("../../tests/pad/Pad.apk").to_vec())
        .unwrap()
        .with_language("en")
        .launch()
        .unwrap()
}

#[test]
fn hardware_key_press_autorepeat_and_release_run_exact_dex_callbacks() {
    let mut app = start();
    let right = KeyEvent {
        code: KeyCode::Right,
        down: true,
    };
    let release = KeyEvent {
        down: false,
        ..right
    };
    assert!(app.accepts_keys());
    assert!(!app.key_events(&[release]).unwrap());
    assert!(app.key_events(&[right]).unwrap());
    assert_eq!(app.views()[0].text, "Down 22 · repeat 0");
    assert!(app.key_events(&[right, right]).unwrap());
    assert_eq!(app.views()[0].text, "Down 22 · repeat 2");
    assert!(app.key_events(&[release]).unwrap());
    assert_eq!(app.views()[0].text, "Up 22 · taps 1");
    assert!(!app.key_events(&[release]).unwrap());
    assert!(app.key_events(&[right, release]).unwrap());
    assert_eq!(app.views()[0].text, "Up 22 · taps 2");
}

#[test]
fn keys_are_not_replayed_after_reset_or_overlong_batch() {
    let mut app = start();
    let button = KeyEvent {
        code: KeyCode::Enter,
        down: true,
    };
    let release = KeyEvent {
        down: false,
        ..button
    };
    assert!(app.key_events(&[button]).unwrap());
    app.reset_keys();
    assert!(!app.key_events(&[release]).unwrap());
    assert!(app.key_events(&[button]).unwrap());
    assert_eq!(
        app.key_events(&[button; MAX_KEY_EVENTS + 1]),
        Err(Error::Budget)
    );
    assert!(!app.key_events(&[release]).unwrap());
    assert_eq!(app.views()[0].text, "Down 66 · repeat 0");
    assert!(app.key_events(&[button, release]).unwrap());
    assert_eq!(app.views()[0].text, "Up 66 · taps 3");
}
