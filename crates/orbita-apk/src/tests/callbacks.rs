//! Real AAPT2 layouts and D8 handlers selected only by Android XML.
use super::*;

const FARES: &[u8] = include_bytes!("../../tests/fares/Fares.apk");

#[test]
fn android_xml_callbacks_keep_identical_method_names_local_to_each_activity() {
    let package = Package::inspect(FARES.to_vec()).unwrap();
    assert_eq!(package.compatible(), Ok(()));
    let mut a = package.launch().unwrap();
    assert_eq!(a.depth(), 1);
    assert_eq!(a.views()[1].text, "1");
    assert_eq!(a.click(0), Err(Error::State));
    a.click(2).unwrap();
    assert_eq!(a.views()[1].text, "1");
    for expected in ["2", "3", "4"] {
        a.click(3).unwrap();
        assert_eq!(a.views()[1].text, expected);
    }
    a.click(5).unwrap();
    assert_eq!(a.depth(), 2);
    assert_eq!(a.views()[1].text, "720");
    a.click(2).unwrap();
    assert_eq!(a.depth(), 1);
    assert_eq!(a.views()[1].text, "4");
    a.click(2).unwrap();
    a.click(5).unwrap();
    assert_eq!(a.views()[1].text, "600");
    assert!(a.back().unwrap());
    assert_eq!(a.views()[1].text, "3");
}

#[test]
fn unresolved_xml_callback_cannot_fall_back_to_a_method_from_another_screen() {
    let mut package = Package::inspect(FARES.to_vec()).unwrap();
    let p = package.program.as_mut().unwrap();
    let owner = p.screens[&p.entry].init;
    let local = p.xml_clicks.get_mut(&owner).unwrap();
    assert!(!local.contains_key("update"));
    assert!(!local.contains_key("onCreate"));
    assert!(local.remove("show").is_some());
    assert!(p.xml_clicks.values().any(|map| map.contains_key("show")));
    assert!(matches!(package.launch(), Err(Error::Resources)));
}

#[test]
fn xml_names_never_resolve_classes_or_framework_members() {
    for name in [
        "",
        "0click",
        "<init>",
        "onClick(View)",
        "v.run",
        "app/method",
        "a\nb",
        "foo:bar",
    ] {
        assert!(!dex::callback_name(name));
    }
    assert!(!dex::callback_name(&"A".repeat(97)));
    for name in ["$change", "showOther", "count_2", "_update"] {
        assert!(dex::callback_name(name));
    }
}
