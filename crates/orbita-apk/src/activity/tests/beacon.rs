//! Signed D8 release fixture. Each XML button calls a different DEX method.
use crate::{
    Package, Preferences, Widget,
    activity::{listeners::Click, preferences::Scalar},
    dex::{Op, Unary},
};

fn beacon() -> Package {
    let apk = include_bytes!("../../../tests/beacon/Beacon.apk");
    let package = Package::inspect(apk.to_vec()).unwrap();
    assert_eq!(package.info().id, "dev.orbita.beacon");
    package.installable().unwrap();
    package
}

#[test]
fn each_button_runs_its_own_in_place_unary_operation_and_saves_the_result() {
    let mut app = beacon().launch().unwrap();
    assert_eq!(app.views()[0].text, "Choose a reading");
    assert!(!app.needs_save());
    let last = ("readings".into(), "last".into());
    for (index, operation, label) in [
        (1, Unary::NotInt, "Battery 87%"),
        (2, Unary::NegFloat, "Air -12 °C"),
        (3, Unary::IntToChar, "Station 65511"),
        (4, Unary::IntToShort, "Altitude -25 m"),
    ] {
        let button = &app.views()[index];
        assert_eq!(button.kind, Widget::Button);
        let Some(Click::Activity(id)) = app.state.objects[button.identity()].listener else {
            panic!("missing XML callback for {}", button.text);
        };
        let method = app.program.methods[id].as_ref().unwrap();
        assert!(method.ops.iter().any(|op| {
            matches!(op, Op::Unary(kind, dst, src) if *kind == operation && dst == src)
        }));
        app.click(index).unwrap();
        assert_eq!(app.views()[0].text, label);
        assert!(app.needs_save());
        assert_eq!(
            app.state.preferences.data[&last],
            Scalar::Text(label.into())
        );
    }
    let restored = beacon().launch_with(app.state.preferences).unwrap();
    assert_eq!(restored.views()[0].text, "Altitude -25 m");
}

#[test]
fn saved_sensor_words_override_defaults_and_keep_the_two_sign_rules_distinct() {
    let mut prefs = Preferences::default();
    for (name, value) in [
        ("battery", !42),
        ("frost", -25),
        ("station", 0xabcd_8000u32 as i32),
        ("altitude", 0x5678_8000),
    ] {
        prefs
            .data
            .insert(("readings".into(), name.into()), Scalar::Integer(value));
    }
    let mut app = beacon().launch_with(prefs).unwrap();
    // Both words end in 0x8000. Only altitude sign-extends the low half.
    // Java rounds +12.5 up to 13 and -12.5 up to -12.
    for (index, label) in [
        (4, "Altitude -32768 m"),
        (3, "Station 32768"),
        (2, "Air 13 °C"),
        (1, "Battery 42%"),
    ] {
        app.click(index).unwrap();
        assert_eq!(app.views()[0].text, label);
    }
}
