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

const LAUNCH_BASE: &[u8] = include_bytes!("../../tests/launchbase/LaunchBase.apk");

#[test]
fn inherited_application_attaches_and_runs_once_before_the_first_screen() {
    let package = Package::inspect(LAUNCH_BASE.to_vec()).unwrap();
    assert!(matches!(package.signature(), Signature::V2(_)));
    package.installable().unwrap();
    assert!(package.info().custom_application);
    assert_eq!(package.info().dex_files, 2);
    assert!(package.uses_preferences());
    let mut activity = package.launch().unwrap();
    for pages in ["0", "1", "2"] {
        if pages != "0" {
            activity.click(2).unwrap();
        }
        assert_eq!(activity.title(), "dev.orbita.launchbase");
        assert_eq!(activity.depth(), 1);
        assert_eq!(activity.views()[0].text, "Pages read today");
        assert_eq!(activity.views()[1].text, pages);
        assert_eq!(activity.views()[2].text, "Finished a page");
    }
    assert!(activity.needs_save());
}

#[test]
fn inherited_application_aborts_before_activity_on_failed_attach_or_create() {
    use crate::activity::preferences::{ENTRIES, Scalar};

    let mut settings = Preferences::default();
    // The first apply during attach would exceed the private store budget.
    for i in 0..ENTRIES {
        settings
            .data
            .insert(("ledger".into(), format!("{i}")), Scalar::Flag(true));
    }
    assert!(matches!(
        Package::inspect(LAUNCH_BASE.to_vec())
            .unwrap()
            .launch_with(settings),
        Err(Error::Budget)
    ));
    // A wrong type can only fail in the inherited onCreate, after attach's
    // local changes. No Activity or persistable settings escape on failure.
    let mut settings = Preferences::default();
    settings
        .data
        .insert(("ledger".into(), "launches".into()), Scalar::Flag(true));
    assert!(matches!(
        Package::inspect(LAUNCH_BASE.to_vec())
            .unwrap()
            .launch_with(settings),
        Err(Error::State)
    ));
}

#[test]
fn launch_count_reads_the_result_of_both_context_helpers_before_showing_the_ui() {
    const SOURCE: &[u8] = include_bytes!("../../tests/launchcount/LaunchCount.apk");
    let package = || Package::inspect(SOURCE.to_vec()).unwrap();
    let first = package();
    assert!(matches!(first.signature(), Signature::V2(_)));
    assert!(first.info().custom_application);
    assert_eq!(first.info().dex_files, 2);
    first.installable().unwrap();
    let mut activity = first.launch().unwrap();
    assert_eq!(activity.title(), "dev.orbita.launchcount");
    assert_eq!(activity.views()[1].text, "1");
    assert!(activity.needs_save());
    #[cfg(feature = "storage")]
    {
        activity = package()
            .launch_with(activity.private_values().clone())
            .unwrap();
        assert_eq!(activity.views()[1].text, "2");
    }
    activity.click(2).unwrap();
    assert_eq!(activity.views()[1].text, "0");
    #[cfg(feature = "storage")]
    {
        activity = package()
            .launch_with(activity.private_values().clone())
            .unwrap();
        assert_eq!(activity.views()[1].text, "1");
    }
    let mut wrong = Preferences::default();
    wrong.data.insert(
        ("log".into(), "count".into()),
        crate::activity::preferences::Scalar::Flag(true),
    );
    assert!(matches!(package().launch_with(wrong), Err(Error::State)));
}
