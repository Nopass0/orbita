use super::*;
use alloc::vec;

fn app() -> Package {
    Package::inspect(include_bytes!("../../tests/catalog/Catalog.apk").to_vec())
        .unwrap()
        .with_language("en")
}

fn other() -> VisiblePackage {
    VisiblePackage::from_info(&Info {
        id: "dev.orbita.other".into(),
        label: "Other".into(),
        version: "2.4".into(),
        version_code: 35,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn package_manager_only_enumerates_the_owner_until_the_shell_adds_metadata() {
    let package = app();
    assert!(package.requests_installed_packages());
    let mut a = package.launch().unwrap();
    assert_eq!(a.views()[0].text, "Application 1 of 1");
    assert_eq!(a.views()[1].text, "Installed apps");
    assert_eq!(a.views()[2].text, "dev.orbita.catalog");
    a.click(4).unwrap();
    assert_eq!(a.views()[0].text, "Application 1 of 1");

    let mut a = app()
        .launch_with_catalog(Preferences::default(), vec![other()])
        .unwrap();
    assert_eq!(a.views()[0].text, "Application 1 of 2");
    a.click(4).unwrap();
    assert_eq!(a.views()[0].text, "Application 2 of 2");
    assert_eq!(a.views()[1].text, "Other");
    assert_eq!(a.views()[2].text, "dev.orbita.other");
    assert_eq!(a.views()[3].text, "Version 2.4 · Build 35");
    a.click(4).unwrap();
    assert_eq!(a.views()[0].text, "Application 1 of 2");
}

#[test]
fn package_manager_rejects_duplicate_packages_unrequested_grants_and_overflow() {
    assert!(matches!(
        app().launch_with_catalog(Preferences::default(), vec![other(), other()]),
        Err(Error::Changed)
    ));
    let user =
        Package::inspect(include_bytes!("../../tests/counter/Counter.apk").to_vec()).unwrap();
    assert!(!user.requests_installed_packages());
    assert!(matches!(
        user.launch_with_catalog(Preferences::default(), vec![other()]),
        Err(Error::Framework)
    ));
    assert!(matches!(
        app().launch_with_catalog(
            Preferences::default(),
            (0..MAX_INSTALLED).map(|_| other()).collect()
        ),
        Err(Error::Limit)
    ));
    assert!(
        VisiblePackage::from_info(&Info {
            id: "../outside".into(),
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        VisiblePackage::from_info(&Info {
            id: "dev.orbita.name".into(),
            label: "line\nbreak".into(),
            ..Default::default()
        })
        .is_err()
    );
}

fn versions() -> Package {
    Package::inspect(include_bytes!("../../tests/versions/Versions.apk").to_vec())
        .unwrap()
        .with_language("en")
}

fn sample() -> VisiblePackage {
    VisiblePackage::from_info(&Info {
        id: "com.appliberated.helloworldselfaware".into(),
        label: "Example".into(),
        version: "1.1.0".into(),
        version_code: 3,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn named_package_queries_have_the_same_visibility_as_enumeration() {
    let package = versions();
    package.installable().unwrap();
    assert!(package.requests_installed_packages());
    for others in [vec![], vec![other()]] {
        let mut a = versions()
            .launch_with_catalog(Preferences::default(), others)
            .unwrap();
        assert_eq!(a.views()[1].text, "Versions");
        assert_eq!(a.views()[2].text, "dev.orbita.versions");
        assert_eq!(a.views()[3].text, "Version 1.2 · Build 7");
        a.click(4).unwrap();
        assert_eq!(a.views()[1].text, "Unavailable");
        assert_eq!(a.views()[3].text, "Package not visible");
        a.click(4).unwrap();
        assert_eq!(a.views()[1].text, "Versions");
    }
    let mut a = package
        .launch_with_catalog(Preferences::default(), vec![sample()])
        .unwrap();
    a.click(4).unwrap();
    assert_eq!(a.views()[1].text, "Example");
    assert_eq!(a.views()[2].text, "com.appliberated.helloworldselfaware");
    assert_eq!(a.views()[3].text, "Version 1.1.0 · Build 3");
    let mut local = versions().with_language("ru").launch().unwrap();
    assert_eq!(local.views()[1].text, "Версии");
    local.click(4).unwrap();
    assert_eq!(local.views()[3].text, "Пакет не виден");
}
