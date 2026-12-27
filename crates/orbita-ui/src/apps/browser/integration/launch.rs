//! Exercise the real desktop launch dispatch even when the SDK package is
//! available. Installing a compatibility browser alone cannot change handlers.
use super::*;
use crate::{
    apps::{App, AppKind},
    shell::Desktop,
};

#[test]
fn no_saved_preference_or_address_transfers_browser_ownership_to_the_sdk() {
    for (engine, touch, installed, arg) in [
        (None, false, true, None),
        (None, false, true, Some("orbita:settings")),
        (None, false, true, Some(BASE)),
        (None, false, true, Some("servo:https://example.test/lesson")),
        (Some("servo"), false, true, Some(BASE)),
        (Some("servo-media"), false, true, None),
        (Some("native"), false, true, None),
        (Some("servo"), true, true, Some("servo:https://example.test/lesson")),
        (Some("servo"), false, false, None),
        (Some("servo"), false, true, Some("orbita:extensions")),
        (Some("servo"), false, true, Some("servo:bad")),
    ] {
        let mut desktop = Desktop::new(Box::new(NullSystem));
        desktop.ui.touch = touch;
        desktop.sys = Box::new(Broker {
            engine,
            installed,
            ..Default::default()
        });
        let id = desktop.open(AppKind::Browser, arg);
        assert_ne!(id, 0);
        let window = desktop.windows.iter().find(|w| w.id == id).unwrap();
        let App::Browser(browser) = &window.app else {
            panic!("wrong app");
        };
        assert!(!browser.is_workspace(), "{engine:?}, {arg:?}, touch={touch}");
        assert!(window.owner.is_none() && window.package.is_none());
        if arg == Some(BASE) {
            assert!(browser.transfer().is_some());
        } else if arg == Some("servo:https://example.test/lesson") {
            assert_eq!(browser.tabs[0].url(), "https://example.test/lesson");
            assert!(browser.transfer().is_some());
        } else if arg == Some("servo:bad") {
            assert!(browser.transfer().is_none());
        }
    }
}
