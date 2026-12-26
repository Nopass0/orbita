use super::*;

const APK: &[u8] = include_bytes!("../../tests/application/Application.apk");

#[test]
fn application_starts_before_the_launcher_and_only_once_for_nested_intents() {
    let package = Package::inspect(APK.to_vec()).unwrap();
    assert!(package.info().custom_application);
    assert!(matches!(package.signature(), Signature::V2(_)));
    package.installable().unwrap();
    assert!(package.uses_preferences());
    let mut activity = package.launch().unwrap();
    for (screen, button) in [
        ("Application launches", "Next screen"),
        ("Second screen", "Back"),
        ("Application launches", "Next screen"),
    ] {
        let views = activity.views();
        assert_eq!(views[0].text, screen);
        assert_eq!(views[1].text, "dev.orbita.application");
        assert_eq!(views[2].text, "1");
        assert_eq!(views[3].text, button);
        activity.click(3).unwrap();
    }
    #[cfg(feature = "storage")]
    {
        assert!(activity.needs_save());
        let settings = activity.private_values().clone();
        let restarted = Package::inspect(APK.to_vec())
            .unwrap()
            .launch_with(settings)
            .unwrap();
        assert_eq!(restarted.views()[2].text, "2");
    }
    let shortcut = Shortcut::inspect(APK, "dev.orbita.application", "en").unwrap();
    assert_eq!(shortcut.label, "Launch journal");
}

#[test]
fn application_manifest_must_match_the_checked_dex_subclass() {
    let zip = Archive::open(APK).unwrap();
    let (mut info, _) = Info::read(&zip).unwrap();
    assert!(info.load(&zip).is_ok());
    info.components.retain(|(kind, _)| *kind != "Application");
    assert!(matches!(info.load(&zip), Err(Error::Framework)));
    info.components
        .push(("Application", "dev.orbita.application.StartActivity".into()));
    assert!(matches!(info.load(&zip), Err(Error::Framework)));
}
