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

#[test]
fn missing_or_foreign_factory_and_unavailable_providers_fail_before_launch() {
    let zip = Archive::open(APK).unwrap();
    let (info, _) = Info::read(&zip).unwrap();
    assert!(
        info.components
            .iter()
            .any(|(kind, name)| *kind == "AppComponentFactory"
                && name == "dev.orbita.application.JournalFactory")
    );
    let mut bare = info.clone();
    bare.components.retain(|(k, _)| *k != "AppComponentFactory");
    assert!(bare.load(&zip).is_err());
    for owner in [
        "dev.orbita.application.StartActivity",
        "dev.orbita.application.Missing",
        "dev.orbita.application.JournalApplication",
        "android.app.AppComponentFactory",
    ] {
        let mut wrong = bare.clone();
        wrong.components.push(("AppComponentFactory", owner.into()));
        assert!(wrong.load(&zip).is_err());
    }
    let (owner, authority) = info.private_provider.as_ref().unwrap();
    assert_eq!(owner, "dev.orbita.application.JournalProvider");
    assert_eq!(authority, "dev.orbita.application.journal");
    let mut missing = info.clone();
    missing.private_provider = None;
    assert!(matches!(missing.load(&zip), Err(Error::Framework)));
    missing.components.retain(|(kind, _)| *kind != "Provider");
    assert!(missing.load(&zip).is_err());
    for wrong in [
        "dev.orbita.application.JournalApplication",
        "dev.orbita.application.JournalFactory",
        "dev.orbita.application.StartActivity",
        "dev.orbita.application.Foreign",
        "android.content.ContentProvider",
    ] {
        let mut other = missing.clone();
        other.private_provider = Some((wrong.into(), authority.clone()));
        other.components.push(("Provider", wrong.into()));
        assert!(other.load(&zip).is_err());
    }
    let mut provider = info;
    provider
        .components
        .push(("Provider", "dev.orbita.application.Bootstrap".into()));
    assert!(matches!(provider.load(&zip), Err(Error::Framework)));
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

#[test]
fn static_application_context_follows_navigation_without_escaping_the_launch() {
    const APK: &[u8] = include_bytes!("../../tests/sessionowner/SessionOwner.apk");
    const OWNER: &str = "dev.orbita.sessionowner";
    let start = || {
        let package = Package::inspect(APK.to_vec()).unwrap();
        assert!(matches!(package.signature(), Signature::V2(_)));
        assert_eq!(package.info().dex_files, 2);
        assert!(package.info().custom_application);
        assert!(!package.uses_preferences());
        package.installable().unwrap();
        package.launch().unwrap()
    };
    let mut primary = start();
    let mut other = start();
    for back in [false, true] {
        assert_eq!(primary.views()[0].text, OWNER);
        primary.click(1).unwrap();
        assert_eq!(primary.depth(), 2);
        assert_eq!(primary.views()[0].text, "Same application");
        if back {
            primary.click(1).unwrap();
            assert_eq!(primary.views()[0].text, "Session closed");
            assert!(primary.back().unwrap());
        } else {
            primary.click(2).unwrap();
        }
        assert_eq!(primary.depth(), 1);
        primary.click(2).unwrap();
        assert_eq!(primary.views()[0].text, "No session");
        primary.click(1).unwrap();
        assert_eq!(primary.views()[0].text, "No session");
        assert!(primary.back().unwrap());
        other.click(2).unwrap();
        assert_eq!(other.views()[0].text, OWNER);
        assert_eq!(start().views()[0].text, OWNER);
        primary.click(3).unwrap();
        primary.click(3).unwrap();
        assert_eq!(primary.views()[0].text, OWNER);
        assert!(!primary.needs_save());
    }
}

#[test]
fn runtime_class_names_bind_the_actual_activity_and_secondary_application() {
    let bytes = include_bytes!("../../tests/typenames/TypeNames.apk");
    let package = Package::inspect(bytes.to_vec()).unwrap();
    assert!(matches!(package.signature(), Signature::V2(_)));
    assert_eq!(package.info().dex_files, 2);
    package.installable().unwrap();
    let mut activity = package.launch().unwrap();
    let activity_name = "dev.orbita.typenames.NameActivity";
    assert_eq!(activity.views()[0].text, activity_name);
    for (index, name) in [
        (1, "dev.orbita.typenames.NameApplication"),
        (3, "java.lang.String"),
        (2, activity_name),
    ] {
        activity.click(index).unwrap();
        assert_eq!(activity.views()[0].text, name);
    }
}
