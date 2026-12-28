//! The signed D8 fixture reads the live display scale on each button press.
use orbita_apk::{Package, Viewport, Widget};

const APK: &[u8] = include_bytes!("density/Density.apk");

#[test]
fn density_compares_the_current_scale_with_three_android_presets() {
    let package = Package::inspect(APK.to_vec()).unwrap();
    assert_eq!(package.info().id, "dev.orbita.density");
    package.installable().unwrap();
    let mut activity = package.launch().unwrap();
    assert_eq!(activity.views()[0].kind, Widget::Button);
    assert_eq!(activity.views()[0].text, "Compare screen density");

    // A missing viewport cannot consume a preset or save a stale result.
    assert!(activity.click(0).is_err());
    assert!(!activity.needs_save());
    activity.set_viewport(Viewport::from_window(480., 800., 1., false));
    for label in ["Matches 160 dpi", "Below 240 dpi", "Above 120 dpi"] {
        activity.click(0).unwrap();
        assert_eq!(activity.views()[0].text, label);
        assert!(activity.needs_save());
    }

    // These adjacent floats would all round to the same integer dpi.
    let presets = [1.0, 1.5, 0.75];
    for (scales, relation) in [
        (presets.map(f32::next_down), "Below"),
        (presets.map(f32::next_up), "Above"),
        (presets, "Matches"),
    ] {
        for (scale, dpi) in scales.into_iter().zip([160, 240, 120]) {
            activity.set_viewport(Viewport::from_window(480., 800., scale, false));
            activity.click(0).unwrap();
            assert_eq!(activity.views()[0].text, format!("{relation} {dpi} dpi"));
        }
    }
}
